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

struct CloseFlagSubscriber {
	closed: Arc<AtomicBool>,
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
	fn next(&mut self, _next: Self::In) {}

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

#[test]
fn should_cancel_pending_work_on_error_even_with_detached_subject_destination() {
	let mut executor = MockExecutor::default();
	let scheduler = executor.get_scheduler_handle();

	let mut downstream_subject = PublishSubject::<usize, &'static str>::default();
	let destination = MockObserver::<usize, &'static str>::default();
	let notifications = destination.get_notification_collector();
	let _downstream_sub = downstream_subject.subscribe(destination);

	let mut source = PublishSubject::<usize, &'static str>::default();
	let subscription = source
		.clone()
		.observe_on(scheduler)
		.subscribe(downstream_subject.clone());

	source.next(1);
	source.error("boom");

	executor.tick(Duration::ZERO);

	assert!(executor.is_empty());
	assert!(subscription.is_closed());
	notifications.lock().assert_notifications(
		"observe_on - detached error cancel",
		0,
		[SubscriberNotification::Error("boom")],
		true,
	);
}

#[test]
fn should_report_closed_and_ignore_next_after_upstream_complete_while_work_pending() {
	let mut executor = MockExecutor::default();
	let scheduler = executor.get_scheduler_handle();

	let destination = MockObserver::<usize, &'static str>::default();
	let notifications = destination.get_notification_collector();

	let mut subscriber = ObserveOnOperator::new(scheduler).operator_subscribe(destination);
	subscriber.next(1);
	subscriber.complete();

	assert!(
		subscriber.is_closed(),
		"should report closed as soon as upstream completes"
	);

	subscriber.next(2);
	subscriber.error("ignored");
	subscriber.complete();

	executor.tick(Duration::ZERO);

	assert!(executor.is_empty());
	notifications.lock().assert_notifications(
		"observe_on - closed after upstream complete",
		0,
		[
			SubscriberNotification::Next(1),
			SubscriberNotification::Complete,
		],
		true,
	);
}

#[test]
fn should_report_closed_and_ignore_next_after_upstream_unsubscribe_while_work_pending() {
	let mut executor = MockExecutor::default();
	let scheduler = executor.get_scheduler_handle();

	let destination = MockObserver::<usize, &'static str>::default();
	let notifications = destination.get_notification_collector();

	let mut subscriber = ObserveOnOperator::new(scheduler).operator_subscribe(destination);
	subscriber.next(1);
	subscriber.unsubscribe();

	assert!(
		subscriber.is_closed(),
		"should report closed as soon as upstream unsubscribes"
	);

	subscriber.next(2);

	executor.tick(Duration::ZERO);

	assert!(executor.is_empty());
	notifications.lock().assert_notifications(
		"observe_on - closed after upstream unsubscribe",
		0,
		[
			SubscriberNotification::Next(1),
			SubscriberNotification::Unsubscribe,
		],
		true,
	);
}

#[test]
fn should_deliver_reentrant_upstream_error_triggered_inside_scheduled_next() {
	let mut executor = MockExecutor::default();
	let scheduler = executor.get_scheduler_handle();

	let mut source = PublishSubject::<usize, &'static str>::default();
	let mut source_in_next = source.clone();
	let destination = MockObserver::<usize, &'static str>::default();
	let notifications = destination.get_notification_collector();

	let subscription = source
		.clone()
		.observe_on(scheduler)
		.tap_next(move |value| {
			if *value == 1 {
				source_in_next.error("boom");
			}
		})
		.subscribe(destination);

	source.next(1);
	source.next(2);

	executor.tick(Duration::ZERO);

	assert!(executor.is_empty());
	assert!(subscription.is_closed());
	notifications.lock().assert_notifications(
		"observe_on - reentrant error inside scheduled next",
		0,
		[
			SubscriberNotification::Next(1),
			SubscriberNotification::Error("boom"),
		],
		true,
	);
}

#[test]
fn should_ignore_next_and_error_without_scheduling_or_cancelling_when_destination_is_already_closed()
 {
	let next_schedule_calls = Arc::new(AtomicUsize::new(0));
	let next_cancel_calls = Arc::new(AtomicUsize::new(0));
	let next_scheduler = SchedulerHandle::new(CountingScheduler {
		cancellation_ids: WorkCancellationIdGenerator::default(),
		invoke_ids: WorkInvokeIdGenerator::default(),
		close_on_schedule: None,
		schedule_calls: next_schedule_calls.clone(),
		cancel_calls: next_cancel_calls.clone(),
	});
	let mut next_subscriber =
		ObserveOnOperator::new(next_scheduler).operator_subscribe(CloseFlagSubscriber {
			closed: Arc::new(AtomicBool::new(true)),
			teardowns: SubscriptionData::default(),
		});

	assert!(next_subscriber.is_closed());
	next_subscriber.next(1);
	assert_eq!(next_schedule_calls.load(Ordering::Relaxed), 0);
	assert_eq!(next_cancel_calls.load(Ordering::Relaxed), 0);

	let error_schedule_calls = Arc::new(AtomicUsize::new(0));
	let error_cancel_calls = Arc::new(AtomicUsize::new(0));
	let error_scheduler = SchedulerHandle::new(CountingScheduler {
		cancellation_ids: WorkCancellationIdGenerator::default(),
		invoke_ids: WorkInvokeIdGenerator::default(),
		close_on_schedule: None,
		schedule_calls: error_schedule_calls.clone(),
		cancel_calls: error_cancel_calls.clone(),
	});
	let mut error_subscriber =
		ObserveOnOperator::new(error_scheduler).operator_subscribe(CloseFlagSubscriber {
			closed: Arc::new(AtomicBool::new(true)),
			teardowns: SubscriptionData::default(),
		});

	assert!(error_subscriber.is_closed());
	error_subscriber.error("ignored");
	assert_eq!(error_schedule_calls.load(Ordering::Relaxed), 0);
	assert_eq!(error_cancel_calls.load(Ordering::Relaxed), 0);
}

#[test]
fn should_cancel_when_destination_closes_during_schedule_work() {
	let destination_closed = Arc::new(AtomicBool::new(false));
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
		teardowns: SubscriptionData::default(),
	};
	let mut subscriber = ObserveOnOperator::new(scheduler).operator_subscribe(destination);

	subscriber.next(1);

	assert!(subscriber.is_closed());
	assert_eq!(schedule_calls.load(Ordering::Relaxed), 1);
	assert_eq!(cancel_calls.load(Ordering::Relaxed), 1);
}
