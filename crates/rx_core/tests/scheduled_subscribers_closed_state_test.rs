use std::time::Duration;

use rx_core::prelude::*;
use rx_core_operator_adsr::AdsrSubscriber;
use rx_core_operator_debounce_time::DebounceTimeSubscriber;
use rx_core_operator_delay::DelaySubscriber;
use rx_core_operator_fallback_when_silent::FallbackWhenSilentSubscriber;
use rx_core_operator_take::TakeSubscriber;
use rx_core_testing::prelude::*;

#[test]
fn should_ignore_late_error_and_complete_on_delay_subscriber() {
	let mut executor = MockExecutor::default();
	let scheduler = executor.get_scheduler_handle();

	let complete_dest = MockObserver::<usize, &'static str>::default();
	let complete_collector = complete_dest.get_notification_collector();
	let mut complete_sub =
		DelaySubscriber::new(complete_dest, Duration::from_millis(50), scheduler.clone());

	complete_sub.next(1);
	complete_sub.complete();
	complete_sub.error("late");
	complete_sub.unsubscribe();

	executor.tick(Duration::from_millis(50));
	assert!(executor.is_empty());
	complete_collector.lock().assert_notifications(
		"delay late error after complete",
		0,
		[
			SubscriberNotification::Next(1),
			SubscriberNotification::Complete,
		],
		true,
	);

	let unsub_dest = MockObserver::<usize, &'static str>::default();
	let unsub_collector = unsub_dest.get_notification_collector();
	let mut unsub_sub =
		DelaySubscriber::new(unsub_dest, Duration::from_millis(50), scheduler.clone());

	unsub_sub.next(2);
	unsub_sub.unsubscribe();
	unsub_sub.complete();

	executor.tick(Duration::from_millis(50));
	assert!(executor.is_empty());
	unsub_collector.lock().assert_notifications(
		"delay late complete after unsubscribe",
		0,
		[
			SubscriberNotification::Next(2),
			SubscriberNotification::Unsubscribe,
		],
		true,
	);

	let closed_dest = MockObserver::<usize, &'static str>::default();
	let closed_collector = closed_dest.get_notification_collector();
	let mut closed_sub = DelaySubscriber::new(
		TakeSubscriber::new(closed_dest, 0),
		Duration::from_millis(50),
		scheduler.clone(),
	);

	assert!(!scheduler.lock().has_actions());
	closed_sub.error("ignored");
	executor.tick(Duration::from_millis(50));
	assert!(executor.is_empty());
	closed_collector.lock().assert_notifications(
		"delay error on already closed destination",
		0,
		[SubscriberNotification::Complete],
		true,
	);
}

#[test]
fn should_ignore_late_error_and_complete_on_debounce_time_subscriber() {
	let mut executor = MockExecutor::default();
	let scheduler = executor.get_scheduler_handle();

	let complete_dest = MockObserver::<usize, &'static str>::default();
	let complete_collector = complete_dest.get_notification_collector();
	let mut complete_sub =
		DebounceTimeSubscriber::new(complete_dest, Duration::from_millis(50), scheduler.clone());

	complete_sub.next(1);
	complete_sub.complete();
	complete_sub.error("late");
	complete_sub.unsubscribe();

	executor.tick(Duration::from_millis(50));
	assert!(executor.is_empty());
	complete_collector.lock().assert_notifications(
		"debounce_time late error after complete",
		0,
		[
			SubscriberNotification::Next(1),
			SubscriberNotification::Complete,
		],
		true,
	);

	let unsub_dest = MockObserver::<usize, &'static str>::default();
	let unsub_collector = unsub_dest.get_notification_collector();
	let mut unsub_sub =
		DebounceTimeSubscriber::new(unsub_dest, Duration::from_millis(50), scheduler.clone());

	unsub_sub.next(2);
	unsub_sub.unsubscribe();
	unsub_sub.complete();

	executor.tick(Duration::from_millis(50));
	assert!(executor.is_empty());
	unsub_collector.lock().assert_notifications(
		"debounce_time late complete after unsubscribe",
		0,
		[
			SubscriberNotification::Next(2),
			SubscriberNotification::Unsubscribe,
		],
		true,
	);

	let closed_dest = MockObserver::<usize, &'static str>::default();
	let closed_collector = closed_dest.get_notification_collector();
	let mut closed_sub = DebounceTimeSubscriber::new(
		TakeSubscriber::new(closed_dest, 0),
		Duration::from_millis(50),
		scheduler.clone(),
	);

	assert!(!scheduler.lock().has_actions());
	closed_sub.error("ignored");
	executor.tick(Duration::from_millis(50));
	assert!(executor.is_empty());
	closed_collector.lock().assert_notifications(
		"debounce_time error on already closed destination",
		0,
		[SubscriberNotification::Complete],
		true,
	);
}

#[test]
fn should_handle_terminal_calls_without_work_on_already_closed_adsr_subscriber() {
	let mut executor = MockExecutor::default();
	let scheduler = executor.get_scheduler_handle();

	let destination = MockObserver::<AdsrSignal, &'static str>::default();
	let collector = destination.get_notification_collector();
	let mut subscriber = AdsrSubscriber::new(
		TakeSubscriber::new(destination, 0),
		AdsrOperatorOptions::default(),
		scheduler.clone(),
	);

	assert!(subscriber.is_closed());
	assert!(!scheduler.lock().has_actions());

	subscriber.error("ignored");
	subscriber.complete();
	subscriber.unsubscribe();

	assert!(!scheduler.lock().has_actions());
	executor.tick(Duration::from_millis(10));
	assert!(executor.is_empty());
	collector.lock().assert_notifications(
		"adsr terminal calls on closed destination",
		0,
		[SubscriberNotification::Complete],
		true,
	);
}

#[test]
fn should_handle_unsubscribe_without_work_on_already_closed_fallback_when_silent_subscriber() {
	let mut executor = MockExecutor::default();
	let scheduler = executor.get_scheduler_handle();

	let destination = MockObserver::<usize, &'static str>::default();
	let collector = destination.get_notification_collector();
	let mut subscriber = FallbackWhenSilentSubscriber::new(
		TakeSubscriber::new(destination, 0),
		|_, _, _| 99,
		scheduler.clone(),
	);

	assert!(subscriber.is_closed());
	assert!(!scheduler.lock().has_actions());

	subscriber.unsubscribe();
	assert!(!scheduler.lock().has_actions());

	executor.tick(Duration::from_millis(16));
	assert!(executor.is_empty());
	collector.lock().assert_notifications(
		"fallback_when_silent unsubscribe on closed destination",
		0,
		[SubscriberNotification::Complete],
		true,
	);
}
