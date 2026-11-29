use std::time::Duration;

use rx_core::prelude::*;
use rx_core_testing::prelude::*;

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
