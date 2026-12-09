use std::{
	sync::{
		Arc,
		atomic::{AtomicBool, AtomicUsize, Ordering},
	},
	time::Duration,
};

use rx_core::prelude::*;
use rx_core_common::Teardown;
use rx_core_scheduler_ticking::{Tick, TickingScheduler};
use rx_core_testing::prelude::*;

type BoxedWork =
	Box<dyn ScheduledWork<Tick = Tick, WorkContextProvider = MockContextProvider> + Send + Sync>;

#[derive(Default)]
struct ManualNoHookScheduler {
	cancellation_ids: WorkCancellationIdGenerator,
	invoke_ids: WorkInvokeIdGenerator,
	pending: Vec<(WorkCancellationId, BoxedWork)>,
	now: Duration,
}

impl WithWorkInputOutput for ManualNoHookScheduler {
	type Tick = Tick;
}

impl WithWorkContextProvider for ManualNoHookScheduler {
	type WorkContextProvider = MockContextProvider;
}

impl Scheduler for ManualNoHookScheduler {
	type DelayedWorkFactory =
		<TickingScheduler<MockContextProvider> as Scheduler>::DelayedWorkFactory;
	type RepeatedWorkFactory =
		<TickingScheduler<MockContextProvider> as Scheduler>::RepeatedWorkFactory;
	type ContinuousWorkFactory =
		<TickingScheduler<MockContextProvider> as Scheduler>::ContinuousWorkFactory;
	type ImmediateWorkFactory =
		<TickingScheduler<MockContextProvider> as Scheduler>::ImmediateWorkFactory;
	type InvokedWorkFactory =
		<TickingScheduler<MockContextProvider> as Scheduler>::InvokedWorkFactory;

	fn schedule_work<W>(&mut self, work: W, cancellation_id: WorkCancellationId)
	where
		W: 'static
			+ ScheduledWork<Tick = Self::Tick, WorkContextProvider = Self::WorkContextProvider>
			+ Send
			+ Sync,
	{
		self.pending.push((cancellation_id, Box::new(work)));
	}

	fn schedule_invoked_work<W>(&mut self, _work: W, _invoke_id: WorkInvokeId)
	where
		W: 'static
			+ ScheduledWork<Tick = Self::Tick, WorkContextProvider = Self::WorkContextProvider>
			+ Send
			+ Sync,
	{
	}

	fn cancel(&mut self, _cancellation_id: WorkCancellationId) {}

	fn invoke(&mut self, _invoke_id: WorkInvokeId) {}

	fn cancel_invoked(&mut self, _invoke_id: WorkInvokeId) {}

	fn generate_cancellation_id(&mut self) -> WorkCancellationId {
		self.cancellation_ids.get_next()
	}

	fn generate_invoke_id(&mut self) -> WorkInvokeId {
		self.invoke_ids.get_next()
	}
}

fn tick_no_hook_scheduler(scheduler: &SchedulerHandle<ManualNoHookScheduler>, delta: Duration) {
	let (now, items) = {
		let mut guard = scheduler.lock();
		guard.now = guard.now.saturating_add(delta);
		(guard.now, std::mem::take(&mut guard.pending))
	};

	let mut remaining = Vec::new();
	let mut context = MockContext;
	for (id, mut work) in items {
		if matches!(work.tick(Tick::new(now), &mut context), WorkResult::Pending) {
			remaining.push((id, work));
		}
	}

	scheduler.lock().pending.extend(remaining);
}

struct CountingScheduler {
	cancellation_ids: WorkCancellationIdGenerator,
	invoke_ids: WorkInvokeIdGenerator,
	close_on_schedule: Option<Arc<AtomicBool>>,
	schedule_calls: Arc<AtomicUsize>,
	cancel_calls: Arc<AtomicUsize>,
}

impl WithWorkInputOutput for CountingScheduler {
	type Tick = Tick;
}

impl WithWorkContextProvider for CountingScheduler {
	type WorkContextProvider = MockContextProvider;
}

impl Scheduler for CountingScheduler {
	type DelayedWorkFactory =
		<TickingScheduler<MockContextProvider> as Scheduler>::DelayedWorkFactory;
	type RepeatedWorkFactory =
		<TickingScheduler<MockContextProvider> as Scheduler>::RepeatedWorkFactory;
	type ContinuousWorkFactory =
		<TickingScheduler<MockContextProvider> as Scheduler>::ContinuousWorkFactory;
	type ImmediateWorkFactory =
		<TickingScheduler<MockContextProvider> as Scheduler>::ImmediateWorkFactory;
	type InvokedWorkFactory =
		<TickingScheduler<MockContextProvider> as Scheduler>::InvokedWorkFactory;

	fn schedule_work<W>(&mut self, _work: W, _cancellation_id: WorkCancellationId)
	where
		W: 'static
			+ ScheduledWork<Tick = Self::Tick, WorkContextProvider = Self::WorkContextProvider>
			+ Send
			+ Sync,
	{
		self.schedule_calls.fetch_add(1, Ordering::Relaxed);
		if let Some(destination_closed) = &self.close_on_schedule {
			destination_closed.store(true, Ordering::Release);
		}
	}

	fn schedule_invoked_work<W>(&mut self, _work: W, _invoke_id: WorkInvokeId)
	where
		W: 'static
			+ ScheduledWork<Tick = Self::Tick, WorkContextProvider = Self::WorkContextProvider>
			+ Send
			+ Sync,
	{
	}

	fn cancel(&mut self, _cancellation_id: WorkCancellationId) {
		self.cancel_calls.fetch_add(1, Ordering::Relaxed);
	}

	fn invoke(&mut self, _invoke_id: WorkInvokeId) {}

	fn cancel_invoked(&mut self, _invoke_id: WorkInvokeId) {}

	fn generate_cancellation_id(&mut self) -> WorkCancellationId {
		self.cancellation_ids.get_next()
	}

	fn generate_invoke_id(&mut self) -> WorkInvokeId {
		self.invoke_ids.get_next()
	}
}

struct CloseFlagSubscriber {
	closed: Arc<AtomicBool>,
	next_calls: Arc<AtomicUsize>,
	close_on_next: bool,
	teardowns: SubscriptionData,
}

impl WithPrimaryCategory for CloseFlagSubscriber {
	type PrimaryCategory = PrimaryCategorySubscriber;
}

impl ObserverInput for CloseFlagSubscriber {
	type In = usize;
	type InError = &'static str;
}

impl RxObserver for CloseFlagSubscriber {
	fn next(&mut self, _next: Self::In) {
		self.next_calls.fetch_add(1, Ordering::Relaxed);
		if self.close_on_next {
			self.closed.store(true, Ordering::Release);
		}
	}

	fn error(&mut self, _error: Self::InError) {
		self.unsubscribe();
	}

	fn complete(&mut self) {
		self.unsubscribe();
	}
}

impl SubscriptionLike for CloseFlagSubscriber {
	fn is_closed(&self) -> bool {
		self.closed.load(Ordering::Acquire) || self.teardowns.is_closed()
	}

	fn unsubscribe(&mut self) {
		self.closed.store(true, Ordering::Release);
		self.teardowns.unsubscribe();
	}
}

impl TeardownCollection for CloseFlagSubscriber {
	fn add_teardown(&mut self, teardown: Teardown) {
		self.teardowns.add_teardown(teardown);
	}
}

impl ObserverUpgradesToSelf for CloseFlagSubscriber {}

#[test]
fn should_cancel_scheduled_work_when_leading_emission_closes_downstream() {
	let destination_closed = Arc::new(AtomicBool::new(false));
	let next_calls = Arc::new(AtomicUsize::new(0));
	let schedule_calls = Arc::new(AtomicUsize::new(0));
	let cancel_calls = Arc::new(AtomicUsize::new(0));
	let scheduler = SchedulerHandle::new(CountingScheduler {
		cancellation_ids: WorkCancellationIdGenerator::default(),
		invoke_ids: WorkInvokeIdGenerator::default(),
		close_on_schedule: None,
		schedule_calls: schedule_calls.clone(),
		cancel_calls: cancel_calls.clone(),
	});

	let destination = CloseFlagSubscriber {
		closed: destination_closed,
		next_calls: next_calls.clone(),
		close_on_next: true,
		teardowns: SubscriptionData::default(),
	};

	let mut subscriber = ThrottleTimeOperator::new_with_options(
		ThrottleTimeOptions::new(Duration::from_millis(100))
			.with_output(ThrottleOutputBehavior::LeadingAndTrailing),
		scheduler,
	)
	.operator_subscribe(destination);

	subscriber.next(1);

	assert!(subscriber.is_closed());
	assert_eq!(next_calls.load(Ordering::Relaxed), 1);
	assert_eq!(schedule_calls.load(Ordering::Relaxed), 1);
	assert_eq!(cancel_calls.load(Ordering::Relaxed), 1);
}

#[test]
fn should_anchor_deadline_on_first_tick_without_on_scheduled_hook_and_stop_when_idle() {
	let scheduler = SchedulerHandle::new(ManualNoHookScheduler::default());
	let mut source = PublishSubject::<usize, &'static str>::default();
	let destination = MockObserver::<usize, &'static str>::default();
	let notifications = destination.get_notification_collector();

	let mut subscription = source
		.clone()
		.throttle_time(
			ThrottleTimeOptions::new(Duration::from_millis(100))
				.with_output(ThrottleOutputBehavior::TrailingOnly),
			scheduler.clone(),
		)
		.subscribe(destination);

	source.next(1);
	tick_no_hook_scheduler(&scheduler, Duration::from_millis(50));
	notifications
		.lock()
		.assert_is_empty("first tick anchors deadline to 150ms");

	tick_no_hook_scheduler(&scheduler, Duration::from_millis(50));
	notifications
		.lock()
		.assert_is_empty("100ms is still before 150ms deadline");

	tick_no_hook_scheduler(&scheduler, Duration::from_millis(50));
	notifications.lock().assert_notifications(
		"throttle_time anchored without hook",
		0,
		[SubscriberNotification::Next(1)],
		true,
	);

	subscription.unsubscribe();
	assert!(subscription.is_closed());

	let idle_scheduler = SchedulerHandle::new(ManualNoHookScheduler::default());
	let idle_dest = MockObserver::<usize, &'static str>::default();
	let idle_notifications = idle_dest.get_notification_collector();
	let mut idle_source = PublishSubject::<usize, &'static str>::default();
	let _idle_sub = idle_source
		.clone()
		.throttle_time(
			ThrottleTimeOptions::new(Duration::from_millis(100))
				.with_output(ThrottleOutputBehavior::LeadingOnly),
			idle_scheduler.clone(),
		)
		.subscribe(idle_dest);

	idle_source.next(7);
	idle_source.complete();
	tick_no_hook_scheduler(&idle_scheduler, Duration::from_millis(10));
	assert!(idle_scheduler.lock().pending.is_empty());
	idle_notifications.lock().assert_notifications(
		"throttle_time idle tick cleanup",
		0,
		[
			SubscriberNotification::Next(7),
			SubscriberNotification::Complete,
		],
		true,
	);
}

#[test]
fn should_cancel_scheduled_work_when_destination_closes_during_schedule_work() {
	let destination_closed = Arc::new(AtomicBool::new(false));
	let next_calls = Arc::new(AtomicUsize::new(0));
	let schedule_calls = Arc::new(AtomicUsize::new(0));
	let cancel_calls = Arc::new(AtomicUsize::new(0));
	let scheduler = SchedulerHandle::new(CountingScheduler {
		cancellation_ids: WorkCancellationIdGenerator::default(),
		invoke_ids: WorkInvokeIdGenerator::default(),
		close_on_schedule: Some(destination_closed.clone()),
		schedule_calls: schedule_calls.clone(),
		cancel_calls: cancel_calls.clone(),
	});

	let destination = CloseFlagSubscriber {
		closed: destination_closed,
		next_calls: next_calls.clone(),
		close_on_next: false,
		teardowns: SubscriptionData::default(),
	};

	let mut subscriber = ThrottleTimeOperator::new_with_options(
		ThrottleTimeOptions::new(Duration::from_millis(100))
			.with_output(ThrottleOutputBehavior::TrailingOnly),
		scheduler,
	)
	.operator_subscribe(destination);

	subscriber.next(10);

	assert!(subscriber.is_closed());
	assert_eq!(schedule_calls.load(Ordering::Relaxed), 1);
	assert_eq!(next_calls.load(Ordering::Relaxed), 0);
	assert_eq!(cancel_calls.load(Ordering::Relaxed), 1);
}

#[test]
fn should_ignore_signals_after_downstream_closes_and_preserve_pending_trailing_after_complete_unsubscribe()
 {
	let mut executor = MockExecutor::default();
	let scheduler = executor.get_scheduler_handle();

	let take_dest = MockObserver::<usize, &'static str>::default();
	let take_notifications = take_dest.get_notification_collector();
	let _take_sub = CreateObservable::new(
		|dest: &mut dyn Subscriber<In = usize, InError = &'static str>| {
			dest.next(1);
			dest.next(2);
			dest.error("stale boom");
			dest.complete();
		},
	)
	.throttle_time(
		ThrottleTimeOptions::new(Duration::from_millis(100))
			.with_output(ThrottleOutputBehavior::LeadingOnly),
		scheduler.clone(),
	)
	.take(1)
	.subscribe(take_dest);

	take_notifications.lock().assert_notifications(
		"throttle_time - stale signals after take(1) close",
		0,
		[
			SubscriberNotification::Next(1),
			SubscriberNotification::Complete,
		],
		true,
	);
	assert!(executor.is_empty());

	let trailing_dest = MockObserver::<usize, &'static str>::default();
	let trailing_notifications = trailing_dest.get_notification_collector();
	let _trailing_sub = CreateObservable::new(
		|dest: &mut dyn Subscriber<In = usize, InError = &'static str>| {
			dest.next(7);
			dest.complete();
			dest.next(8);
			dest.error("after complete");
			dest.complete();
			dest.unsubscribe();
		},
	)
	.throttle_time(
		ThrottleTimeOptions::new(Duration::from_millis(100))
			.with_output(ThrottleOutputBehavior::TrailingOnly),
		scheduler,
	)
	.subscribe(trailing_dest);

	executor.tick(Duration::from_millis(100));
	assert!(executor.is_empty());
	trailing_notifications.lock().assert_notifications(
		"throttle_time - complete then unsubscribe preserves pending trailing",
		0,
		[
			SubscriberNotification::Next(7),
			SubscriberNotification::Complete,
		],
		true,
	);
}
