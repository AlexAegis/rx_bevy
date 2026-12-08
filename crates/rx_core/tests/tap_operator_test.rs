use std::sync::{Arc, Mutex};

use rx_core::prelude::*;
use rx_core_common::{Observable, SubscriberNotification};
use rx_core_operator_take::TakeSubscriber;
use rx_core_operator_tap::{SharedTapDestination, TapSubscriber};
use rx_core_testing::prelude::*;

#[test]
fn should_forward_all_notifications_to_the_tap_destination_too() {
	let destination = MockObserver::<usize, &'static str>::default();
	let notification_collector = destination.get_notification_collector();

	let tap_destination = MockObserver::<usize, &'static str>::default();
	let tap_notification_collector = tap_destination.get_notification_collector();

	let mut source = PublishSubject::<usize, &'static str>::default();

	let subscription = source.clone().tap(tap_destination).subscribe(destination);

	source.next(0);
	source.next(1);
	assert!(!subscription.is_closed());
	source.complete();

	notification_collector.lock().assert_notifications(
		"tap",
		0,
		[
			SubscriberNotification::Next(0),
			SubscriberNotification::Next(1),
			SubscriberNotification::Complete,
		],
		true,
	);

	tap_notification_collector.lock().assert_notifications(
		"tap_destination",
		0,
		[
			SubscriberNotification::Next(0),
			SubscriberNotification::Next(1),
			SubscriberNotification::Complete,
		],
		true,
	);

	assert!(subscription.is_closed());
}

#[test]
fn should_close_when_errored() {
	let destination = MockObserver::<usize, &'static str>::default();
	let notification_collector = destination.get_notification_collector();

	let tap_destination = MockObserver::<usize, &'static str>::default();
	let tap_notification_collector = tap_destination.get_notification_collector();

	let mut source = PublishSubject::<usize, &'static str>::default();

	let mut subscription = source.clone().tap(tap_destination).subscribe(destination);
	let teardown_tracker = subscription.add_tracked_teardown("tap");

	let error = "error";
	source.error(error);

	notification_collector.lock().assert_notifications(
		"tap",
		0,
		[SubscriberNotification::Error(error)],
		true,
	);

	tap_notification_collector.lock().assert_notifications(
		"tap_destination",
		0,
		[SubscriberNotification::Error(error)],
		true,
	);

	assert!(subscription.is_closed());
	teardown_tracker.assert_was_torn_down();
}

#[test]
fn should_close_when_completed() {
	let destination = MockObserver::<usize, &'static str>::default();
	let notification_collector = destination.get_notification_collector();

	let tap_destination = MockObserver::<usize, &'static str>::default();
	let tap_notification_collector = tap_destination.get_notification_collector();

	let mut source = PublishSubject::<usize, &'static str>::default();

	let mut subscription = source.clone().tap(tap_destination).subscribe(destination);

	let teardown_tracker = subscription.add_tracked_teardown("tap");

	source.complete();

	notification_collector.lock().assert_notifications(
		"tap",
		0,
		[SubscriberNotification::Complete],
		true,
	);

	tap_notification_collector.lock().assert_notifications(
		"tap_destination",
		0,
		[SubscriberNotification::Complete],
		true,
	);

	assert!(subscription.is_closed());
	teardown_tracker.assert_was_torn_down();
}

#[test]
fn should_compose() {
	let destination = MockObserver::<usize, &'static str>::default();
	let notification_collector = destination.get_notification_collector();

	let tap_destination = MockObserver::<usize, &'static str>::default();
	let tap_notification_collector = tap_destination.get_notification_collector();

	let mut source = PublishSubject::<usize, &'static str>::default();

	let composed = compose_operator::<usize, &'static str>().tap(tap_destination);

	let subscription = source.clone().pipe(composed).subscribe(destination);

	source.complete();

	notification_collector.lock().assert_notifications(
		"tap",
		0,
		[SubscriberNotification::Complete],
		true,
	);

	tap_notification_collector.lock().assert_notifications(
		"tap_destination",
		0,
		[SubscriberNotification::Complete],
		true,
	);

	assert!(subscription.is_closed());
}

#[test]
fn should_not_forward_to_tap_destination_when_destination_is_already_closed() {
	let destination = MockObserver::<usize, &'static str>::default();
	let notification_collector = destination.get_notification_collector();

	let tap_destination = MockObserver::<usize, &'static str>::default();
	let tap_notification_collector = tap_destination.get_notification_collector();

	let mut subscriber = TapSubscriber::new(
		TakeSubscriber::new(destination, 0),
		SharedTapDestination::new(tap_destination),
	);

	assert!(subscriber.is_closed());
	subscriber.next(1);
	subscriber.error("boom");
	subscriber.complete();

	tap_notification_collector
		.lock()
		.assert_is_empty("tap already closed");
	notification_collector.lock().assert_notifications(
		"tap destination already closed",
		0,
		[SubscriberNotification::Complete],
		true,
	);
}

#[test]
fn should_not_forward_to_destination_when_tap_closes_destination_during_callback() {
	struct ClosingTapObserver {
		target: Arc<Mutex<MockObserver<usize, &'static str>>>,
		observed: MockObserver<usize, &'static str>,
	}

	impl WithPrimaryCategory for ClosingTapObserver {
		type PrimaryCategory = PrimaryCategoryObserver;
	}

	impl ObserverInput for ClosingTapObserver {
		type In = usize;
		type InError = &'static str;
	}

	impl RxObserver for ClosingTapObserver {
		fn next(&mut self, next: Self::In) {
			self.observed.next(next);
			self.target.unsubscribe();
		}

		fn error(&mut self, error: Self::InError) {
			self.observed.error(error);
			self.target.unsubscribe();
		}

		fn complete(&mut self) {
			self.observed.complete();
			self.target.unsubscribe();
		}
	}

	{
		let destination = MockObserver::<usize, &'static str>::default();
		let collector = destination.get_notification_collector();
		let shared_destination = Arc::new(Mutex::new(destination));
		let tap_observer = MockObserver::<usize, &'static str>::default();
		let tap_collector = tap_observer.get_notification_collector();

		let mut source = PublishSubject::<usize, &'static str>::default();
		let _sub = source
			.clone()
			.pipe(TapOperator::new(ClosingTapObserver {
				target: shared_destination.clone(),
				observed: tap_observer,
			}))
			.subscribe(shared_destination);

		source.next(7);
		tap_collector.lock().assert_notifications(
			"tap close on next observer",
			0,
			[SubscriberNotification::Next(7)],
			true,
		);
		collector.lock().assert_notifications(
			"tap close on next destination",
			0,
			[SubscriberNotification::Unsubscribe],
			true,
		);
	}

	{
		let destination = MockObserver::<usize, &'static str>::default();
		let collector = destination.get_notification_collector();
		let shared_destination = Arc::new(Mutex::new(destination));
		let tap_observer = MockObserver::<usize, &'static str>::default();
		let tap_collector = tap_observer.get_notification_collector();

		let mut source = PublishSubject::<usize, &'static str>::default();
		let _sub = source
			.clone()
			.pipe(TapOperator::new(ClosingTapObserver {
				target: shared_destination.clone(),
				observed: tap_observer,
			}))
			.subscribe(shared_destination);

		source.error("boom");
		tap_collector.lock().assert_notifications(
			"tap close on error observer",
			0,
			[SubscriberNotification::Error("boom")],
			true,
		);
		collector.lock().assert_notifications(
			"tap close on error destination",
			0,
			[SubscriberNotification::Unsubscribe],
			true,
		);
	}

	{
		let destination = MockObserver::<usize, &'static str>::default();
		let collector = destination.get_notification_collector();
		let shared_destination = Arc::new(Mutex::new(destination));
		let tap_observer = MockObserver::<usize, &'static str>::default();
		let tap_collector = tap_observer.get_notification_collector();

		let mut source = PublishSubject::<usize, &'static str>::default();
		let _sub = source
			.clone()
			.pipe(TapOperator::new(ClosingTapObserver {
				target: shared_destination.clone(),
				observed: tap_observer,
			}))
			.subscribe(shared_destination);

		source.complete();
		tap_collector.lock().assert_notifications(
			"tap close on complete observer",
			0,
			[SubscriberNotification::Complete],
			true,
		);
		collector.lock().assert_notifications(
			"tap close on complete destination",
			0,
			[SubscriberNotification::Unsubscribe],
			true,
		);
	}
}

mod contracts {
	use super::*;

	#[test]
	fn rx_contract_closed_after_error() {
		let mut harness =
			TestHarness::<TestSubject<usize, MockError>, usize, MockError>::new("tap");
		let observable = harness
			.create_harness_observable()
			.tap(MockObserver::default());
		harness.subscribe_to(observable);
		harness.source().error(MockError);
		harness.assert_terminal_notification(SubscriberNotification::Error(MockError));
	}

	#[test]
	fn rx_contract_closed_after_complete() {
		let mut harness =
			TestHarness::<TestSubject<usize, MockError>, usize, MockError>::new("tap");
		let observable = harness
			.create_harness_observable()
			.tap(MockObserver::default());
		harness.subscribe_to(observable);
		harness.source().complete();
		harness.assert_terminal_notification(SubscriberNotification::Complete);
	}

	#[test]
	fn rx_contract_closed_after_unsubscribe() {
		let mut harness =
			TestHarness::<TestSubject<usize, MockError>, usize, MockError>::new("tap");
		let observable = harness
			.create_harness_observable()
			.tap(MockObserver::default());
		harness.subscribe_to(observable);
		harness.get_subscription_mut().unsubscribe();
		harness.assert_terminal_notification(SubscriberNotification::Unsubscribe);
	}
}
