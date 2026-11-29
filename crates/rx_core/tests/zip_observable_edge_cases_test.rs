use rx_core::prelude::*;
use rx_core_testing::prelude::*;

#[test]
fn should_complete_immediately_when_first_source_completes_empty_while_second_has_buffered_values()
{
	let destination = MockObserver::default();
	let notification_collector = destination.get_notification_collector();

	let mut subject_1 = PublishSubject::<usize>::default();
	let mut subject_2 = PublishSubject::<&'static str>::default();

	let _s = zip(subject_1.clone(), subject_2.clone()).subscribe(destination);

	subject_2.next("buffered");
	subject_1.complete();

	notification_collector.lock().assert_notifications(
		"zip",
		0,
		[SubscriberNotification::Complete],
		true,
	);
}

#[test]
fn should_complete_immediately_when_second_source_completes_empty_while_first_has_buffered_values()
{
	let destination = MockObserver::default();
	let notification_collector = destination.get_notification_collector();

	let mut subject_1 = PublishSubject::<usize>::default();
	let mut subject_2 = PublishSubject::<&'static str>::default();

	let _s = zip(subject_1.clone(), subject_2.clone()).subscribe(destination);

	subject_1.next(1);
	subject_2.complete();

	notification_collector.lock().assert_notifications(
		"zip",
		0,
		[SubscriberNotification::Complete],
		true,
	);
}

#[test]
fn should_unsubscribe_immediately_when_first_source_unsubscribes_empty_while_second_has_buffered_values()
 {
	let destination = MockObserver::default();
	let notification_collector = destination.get_notification_collector();

	let mut subject_1 = PublishSubject::<usize>::default();
	let mut subject_2 = PublishSubject::<&'static str>::default();

	let _s = zip(subject_1.clone(), subject_2.clone()).subscribe(destination);

	subject_2.next("buffered");
	subject_1.unsubscribe();

	notification_collector.lock().assert_notifications(
		"zip",
		0,
		[SubscriberNotification::Unsubscribe],
		true,
	);
}

#[test]
fn should_complete_after_draining_matched_pair_when_shorter_source_completes_and_longer_has_remainder()
 {
	let destination = MockObserver::default();
	let notification_collector = destination.get_notification_collector();

	let mut subject_1 = PublishSubject::<usize>::default();
	let mut subject_2 = PublishSubject::<&'static str>::default();

	let _s = zip(subject_1.clone(), subject_2.clone()).subscribe(destination);

	subject_2.next("a");
	subject_2.next("b");
	subject_1.next(1);
	subject_1.complete();

	notification_collector.lock().assert_notifications(
		"zip",
		0,
		[
			SubscriberNotification::Next((1, "a")),
			SubscriberNotification::Complete,
		],
		true,
	);
}
