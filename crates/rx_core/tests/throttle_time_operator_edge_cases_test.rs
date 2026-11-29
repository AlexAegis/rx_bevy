use std::{
	sync::{Arc, Mutex},
	time::Duration,
};

use rx_core::prelude::*;
use rx_core_scheduler_ticking::{Tick, TickingScheduler};
use rx_core_testing::prelude::*;

#[test]
fn should_emit_trailing_value_on_tick_overshoot_for_trailing_only() {
	let mut executor = MockExecutor::default();
	let scheduler = executor.get_scheduler_handle();

	let destination = MockObserver::<usize, &'static str>::default();
	let notifications = destination.get_notification_collector();

	let mut source = PublishSubject::<usize, &'static str>::default();
	let subscription = source
		.clone()
		.throttle_time(
			ThrottleTimeOptions::new(Duration::from_millis(10))
				.with_output(ThrottleOutputBehavior::TrailingOnly),
			scheduler,
		)
		.subscribe(destination);

	source.next(1);
	source.complete();

	executor.tick(Duration::from_millis(20));

	notifications.lock().assert_notifications(
		"throttle_time - overshoot trailing only",
		0,
		[
			SubscriberNotification::Next(1),
			SubscriberNotification::Complete,
		],
		true,
	);
	assert!(executor.is_empty());
	assert!(subscription.is_closed());
}

#[test]
fn should_emit_trailing_value_on_tick_overshoot_for_leading_and_trailing() {
	let mut executor = MockExecutor::default();
	let scheduler = executor.get_scheduler_handle();

	let destination = MockObserver::<usize, &'static str>::default();
	let notifications = destination.get_notification_collector();

	let mut source = PublishSubject::<usize, &'static str>::default();
	let subscription = source
		.clone()
		.throttle_time(
			ThrottleTimeOptions::new(Duration::from_millis(10))
				.with_output(ThrottleOutputBehavior::LeadingAndTrailing),
			scheduler,
		)
		.subscribe(destination);

	source.next(1);
	source.next(2);
	source.complete();

	executor.tick(Duration::from_millis(20));

	notifications.lock().assert_notifications(
		"throttle_time - overshoot leading and trailing",
		0,
		[
			SubscriberNotification::Next(1),
			SubscriberNotification::Next(2),
			SubscriberNotification::Complete,
		],
		true,
	);
	assert!(executor.is_empty());
	assert!(subscription.is_closed());
}

#[test]
fn should_anchor_deadline_when_subscribing_and_resuming_after_non_zero_scheduler_time() {
	let mut executor = MockExecutor::default();
	let scheduler = executor.get_scheduler_handle();

	executor.tick(Duration::from_secs(10));

	let destination = MockObserver::<usize, &'static str>::default();
	let notifications = destination.get_notification_collector();

	let mut source = PublishSubject::<usize, &'static str>::default();
	let mut subscription = source
		.clone()
		.throttle_time(
			ThrottleTimeOptions::new(Duration::from_millis(100))
				.with_output(ThrottleOutputBehavior::TrailingOnly),
			scheduler,
		)
		.subscribe(destination);

	source.next(1);
	executor.tick(Duration::from_millis(50));
	notifications
		.lock()
		.assert_is_empty("should still be inside first window after 50ms");

	executor.tick(Duration::from_millis(50));
	notifications.lock().assert_notifications(
		"throttle_time - first window after 10s start",
		0,
		[SubscriberNotification::Next(1)],
		true,
	);

	executor.tick(Duration::ZERO);
	assert!(executor.is_empty());

	executor.tick(Duration::from_secs(10));

	source.next(2);
	executor.tick(Duration::from_millis(50));
	notifications
		.lock()
		.assert_nth_notification_is_last("should still be inside resumed window after 50ms", 0);

	executor.tick(Duration::from_millis(50));
	notifications.lock().assert_notifications(
		"throttle_time - resumed window after idle 10s",
		0,
		[
			SubscriberNotification::Next(1),
			SubscriberNotification::Next(2),
		],
		true,
	);

	subscription.unsubscribe();
}

#[test]
fn should_allow_reentrant_unsubscribe_inside_leading_emission() {
	let mut executor = MockExecutor::default();
	let scheduler = executor.get_scheduler_handle();

	let mut source = PublishSubject::<usize, &'static str>::default();
	let subscription_slot: Arc<Mutex<Option<SharedSubscription>>> = Arc::new(Mutex::new(None));
	let subscription_slot_in_next = subscription_slot.clone();
	let observed = Arc::new(Mutex::new(Vec::new()));
	let observed_in_next = observed.clone();

	let shared_subscription = SharedSubscription::default();
	*subscription_slot.lock().unwrap() = Some(shared_subscription.clone());

	let subscriber = ThrottleTimeOperator::new_with_options(
		ThrottleTimeOptions::new(Duration::from_millis(100))
			.with_output(ThrottleOutputBehavior::LeadingAndTrailing),
		scheduler,
	)
	.operator_subscribe(
		FnObserver::new(
			move |value: usize| {
				observed_in_next.lock().unwrap().push(value);
				if let Some(mut sub) = subscription_slot_in_next.lock().unwrap().take() {
					sub.unsubscribe();
				}
			},
			|_: &'static str| {},
			|| {},
		)
		.upgrade(),
	);

	let sub = source.subscribe(subscriber);
	let mut shared_sub = shared_subscription;
	shared_sub.add(sub);

	source.next(1);
	source.next(2);
	executor.tick(Duration::from_millis(200));

	assert_eq!(*observed.lock().unwrap(), vec![1]);
	assert!(shared_sub.is_closed());
	assert!(executor.is_empty());
}

#[test]
fn should_allow_reentrant_next_inside_leading_emission_without_deadlock() {
	let mut executor = MockExecutor::default();
	let scheduler = executor.get_scheduler_handle();

	let mut source = PublishSubject::<usize, &'static str>::default();
	let mut source_in_next = source.clone();
	let observed = Arc::new(Mutex::new(Vec::new()));
	let observed_in_next = observed.clone();

	let mut subscription = source
		.clone()
		.throttle_time(
			ThrottleTimeOptions::new(Duration::from_millis(100))
				.with_output(ThrottleOutputBehavior::LeadingAndTrailing),
			scheduler,
		)
		.subscribe(FnObserver::new(
			move |value: usize| {
				observed_in_next.lock().unwrap().push(value);
				if value == 1 {
					source_in_next.next(2);
				}
			},
			|_: &'static str| {},
			|| {},
		));

	source.next(1);
	assert_eq!(*observed.lock().unwrap(), vec![1]);

	executor.tick(Duration::from_millis(100));
	assert_eq!(*observed.lock().unwrap(), vec![1, 2]);

	subscription.unsubscribe();
}

#[test]
fn should_ignore_duplicate_signals_after_closed() {
	let mut executor = MockExecutor::default();
	let scheduler = executor.get_scheduler_handle();

	let destination = MockObserver::<usize, &'static str>::default();
	let notifications = destination.get_notification_collector();

	let mut subscriber = ThrottleTimeOperator::new_with_options(
		ThrottleTimeOptions::new(Duration::from_millis(100))
			.with_output(ThrottleOutputBehavior::TrailingOnly),
		scheduler,
	)
	.operator_subscribe(destination);

	subscriber.next(1);
	subscriber.complete();
	subscriber.next(2);
	subscriber.complete();
	subscriber.error("duplicate");

	executor.tick(Duration::from_millis(100));

	notifications.lock().assert_notifications(
		"throttle_time - duplicate signals",
		0,
		[
			SubscriberNotification::Next(1),
			SubscriberNotification::Complete,
		],
		true,
	);
	assert!(executor.is_empty());
}

#[test]
fn should_not_overflow_when_duration_is_max_after_non_zero_elapsed_time() {
	let mut executor = MockExecutor::default();
	let scheduler = executor.get_scheduler_handle();

	executor.tick(Duration::from_secs(1));

	let mut source = PublishSubject::<usize, &'static str>::default();
	let destination = MockObserver::<usize, &'static str>::default();
	let notifications = destination.get_notification_collector();

	let subscription = source
		.clone()
		.throttle_time(ThrottleTimeOptions::new(Duration::MAX), scheduler)
		.subscribe(destination);

	source.next(1);
	source.next(2);
	executor.tick(Duration::from_secs(1));

	notifications.lock().assert_notifications(
		"throttle_time - Duration::MAX saturation",
		0,
		[SubscriberNotification::Next(1)],
		true,
	);

	source.error("done");
	executor.tick(Duration::ZERO);
	assert!(subscription.is_closed());
	assert!(executor.is_empty());
	notifications.lock().assert_notifications(
		"throttle_time - Duration::MAX error cleanup",
		0,
		[
			SubscriberNotification::Next(1),
			SubscriberNotification::Error("done"),
		],
		true,
	);
}

#[derive(Default)]
struct InlineTickScheduler {
	cancellation_ids: WorkCancellationIdGenerator,
	invoke_ids: WorkInvokeIdGenerator,
}

impl WithWorkInputOutput for InlineTickScheduler {
	type Tick = Tick;
}

impl WithWorkContextProvider for InlineTickScheduler {
	type WorkContextProvider = MockContextProvider;
}

impl Scheduler for InlineTickScheduler {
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

	fn schedule_work<W>(&mut self, mut work: W, _cancellation_id: WorkCancellationId)
	where
		W: 'static
			+ ScheduledWork<Tick = Self::Tick, WorkContextProvider = Self::WorkContextProvider>
			+ Send
			+ Sync,
	{
		let tick = Tick::default();
		work.on_scheduled_hook(tick);
		let mut context = MockContext;
		let _ = work.tick(tick, &mut context);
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

#[test]
fn should_emit_leading_value_when_zero_duration_window_expires_inline_during_schedule() {
	let scheduler = SchedulerHandle::new(InlineTickScheduler::default());
	let mut source = PublishSubject::<usize, &'static str>::default();
	let destination = MockObserver::<usize, &'static str>::default();
	let notifications = destination.get_notification_collector();

	let mut subscription = source
		.clone()
		.throttle_time(
			ThrottleTimeOptions::new(Duration::ZERO)
				.with_output(ThrottleOutputBehavior::LeadingOnly),
			scheduler,
		)
		.subscribe(destination);

	source.next(1);
	source.next(2);
	subscription.unsubscribe();

	notifications.lock().assert_notifications(
		"throttle_time - inline zero-duration leading emission",
		0,
		[
			SubscriberNotification::Next(1),
			SubscriberNotification::Next(2),
			SubscriberNotification::Unsubscribe,
		],
		true,
	);
}
