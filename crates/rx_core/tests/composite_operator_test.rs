use rx_core::prelude::*;
use rx_core_common::{Observable, SubscriberNotification};
use rx_core_testing::prelude::*;

#[test]
fn should_create_a_new_operator_from_two() {
	let destination = MockObserver::<String, &'static str>::default();
	let notification_collector = destination.get_notification_collector();

	let mut source = PublishSubject::<usize, &'static str>::default();

	let composite = CompositeOperator::new(
		MapOperator::new(|i| i * 2),
		MapOperator::new(|i| format!("{i}")),
	);

	let subscription = source.clone().pipe(composite).subscribe(destination);

	source.next(0);
	source.next(1);
	assert!(!subscription.is_closed());

	notification_collector.lock().assert_notifications(
		"composite",
		0,
		[
			SubscriberNotification::Next("0".to_string()),
			SubscriberNotification::Next("2".to_string()),
		],
		true,
	);
}

#[test]
fn should_create_a_new_operator_from_two_using_compose_with() {
	let destination = MockObserver::<String, &'static str>::default();
	let notification_collector = destination.get_notification_collector();

	let mut source = PublishSubject::<usize, &'static str>::default();

	let composite = MapOperator::new(|i| i * 2).compose_with(MapOperator::new(|i| format!("{i}")));

	let subscription = source.clone().pipe(composite).subscribe(destination);

	source.next(0);
	source.next(1);
	assert!(!subscription.is_closed());
	source.complete();
	assert!(subscription.is_closed());

	notification_collector.lock().assert_notifications(
		"composite",
		0,
		[
			SubscriberNotification::Next("0".to_string()),
			SubscriberNotification::Next("2".to_string()),
			SubscriberNotification::Complete,
		],
		true,
	);
}

#[test]
fn should_create_a_new_operator_from_two_and_error() {
	let destination = MockObserver::<String, &'static str>::default();
	let notification_collector = destination.get_notification_collector();

	let mut source = PublishSubject::<usize, &'static str>::default();

	let composite = CompositeOperator::new(
		MapOperator::new(|i| i * 2),
		MapOperator::new(|i| format!("{i}")),
	);

	let subscription = source.clone().pipe(composite).subscribe(destination);
	let error = "error";
	source.error(error);
	assert!(subscription.is_closed());

	notification_collector.lock().assert_notifications(
		"composite",
		0,
		[SubscriberNotification::Error(error)],
		true,
	);
}

#[test]
fn should_create_a_new_operator_from_two_and_complete() {
	let destination = MockObserver::<String, &'static str>::default();
	let notification_collector = destination.get_notification_collector();

	let mut source = PublishSubject::<usize, &'static str>::default();

	let composite = CompositeOperator::new(
		MapOperator::new(|i| i * 2),
		MapOperator::new(|i| format!("{i}")),
	);

	let subscription = source.clone().pipe(composite).subscribe(destination);
	source.complete();
	assert!(subscription.is_closed());

	notification_collector.lock().assert_notifications(
		"composite",
		0,
		[SubscriberNotification::Complete],
		true,
	);
}

#[test]
#[expect(deprecated)]
fn should_delegate_signals_through_deprecated_composite_subscriber() {
	let complete_dest = MockObserver::<String, &'static str>::default();
	let complete_collector = complete_dest.get_notification_collector();
	let complete_inner = MapOperator::new(|i: usize| i * 2)
		.compose_with(MapOperator::new(|i| format!("{i}")))
		.operator_subscribe(complete_dest);
	let mut complete_sub = rx_core_operator_composite::CompositeSubscriber::<
		_,
		MockObserver<String, &'static str>,
	>::new(complete_inner);
	let tracked = complete_sub.add_tracked_teardown("composite subscriber");

	complete_sub.next(3);
	assert!(!complete_sub.is_closed());
	complete_sub.complete();
	assert!(complete_sub.is_closed());
	tracked.assert_was_torn_down();
	complete_collector.lock().assert_notifications(
		"composite subscriber complete",
		0,
		[
			SubscriberNotification::Next("6".to_string()),
			SubscriberNotification::Complete,
		],
		true,
	);

	let error_dest = MockObserver::<String, &'static str>::default();
	let error_collector = error_dest.get_notification_collector();
	let error_inner = MapOperator::new(|i: usize| i * 2)
		.compose_with(MapOperator::new(|i| format!("{i}")))
		.operator_subscribe(error_dest);
	let mut error_sub = rx_core_operator_composite::CompositeSubscriber::<
		_,
		MockObserver<String, &'static str>,
	>::new(error_inner);
	error_sub.error("boom");
	assert!(error_sub.is_closed());
	error_collector.lock().assert_notifications(
		"composite subscriber error",
		0,
		[SubscriberNotification::Error("boom")],
		true,
	);

	let unsub_dest = MockObserver::<String, &'static str>::default();
	let unsub_collector = unsub_dest.get_notification_collector();
	let unsub_inner = MapOperator::new(|i: usize| i * 2)
		.compose_with(MapOperator::new(|i| format!("{i}")))
		.operator_subscribe(unsub_dest);
	let mut unsub_sub = rx_core_operator_composite::CompositeSubscriber::<
		_,
		MockObserver<String, &'static str>,
	>::new(unsub_inner);
	unsub_sub.unsubscribe();
	assert!(unsub_sub.is_closed());
	unsub_collector.lock().assert_notifications(
		"composite subscriber unsubscribe",
		0,
		[SubscriberNotification::Unsubscribe],
		true,
	);
}

mod contracts {
	use super::*;

	#[test]
	fn rx_contract_closed_after_error() {
		let mut harness =
			TestHarness::<TestSubject<usize, MockError>, String, MockError>::new("composite");
		let observable = harness
			.create_harness_observable()
			.pipe(MapOperator::new(|i| i * 2).compose_with(MapOperator::new(|i| format!("{i}"))));
		harness.subscribe_to(observable);
		harness.source().error(MockError);
		harness.assert_terminal_notification(SubscriberNotification::Error(MockError));
	}

	#[test]
	fn rx_contract_closed_after_complete() {
		let mut harness =
			TestHarness::<TestSubject<usize, MockError>, String, MockError>::new("composite");
		let observable = harness
			.create_harness_observable()
			.pipe(MapOperator::new(|i| i * 2).compose_with(MapOperator::new(|i| format!("{i}"))));
		harness.subscribe_to(observable);
		harness.source().next(1);
		harness.source().complete();
		harness.assert_terminal_notification(SubscriberNotification::Complete);
	}

	#[test]
	fn rx_contract_closed_after_unsubscribe() {
		let mut harness =
			TestHarness::<TestSubject<usize, MockError>, String, MockError>::new("composite");
		let observable = harness
			.create_harness_observable()
			.pipe(MapOperator::new(|i| i * 2).compose_with(MapOperator::new(|i| format!("{i}"))));
		harness.subscribe_to(observable);
		harness.get_subscription_mut().unsubscribe();
		harness.assert_terminal_notification(SubscriberNotification::Unsubscribe);
	}
}
