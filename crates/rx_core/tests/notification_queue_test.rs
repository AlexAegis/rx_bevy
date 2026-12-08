use rx_core_common::SubscriberNotification;
use rx_core_notification_store::{NotificationQueue, QueueOverflowBehavior, QueueOverflowOptions};

#[test]
fn should_have_a_waiting_state_before_any_notification_is_received() {
	let queue = NotificationQueue::<usize, &'static str>::default();
	assert!(queue.is_waiting());
}

#[test]
fn should_stop_waiting_after_a_next_notification_is_received() {
	let mut queue = NotificationQueue::<usize, &'static str>::default();
	queue.push(SubscriberNotification::Next(1));
	assert!(!queue.is_waiting());
}

#[test]
fn should_take_up_the_state_of_the_front_after_popping_a_next() {
	let mut queue = NotificationQueue::<usize, &'static str>::default();
	assert!(queue.is_waiting());

	queue.push(SubscriberNotification::Next(1));
	queue.push(SubscriberNotification::Unsubscribe);

	assert!(!queue.is_waiting());
	assert_eq!(queue.pop_next_if_in_front(), Some(1));
	assert!(queue.is_unsubscribed());
}

#[test]
fn should_be_able_to_step_to_next_notifications() {
	let mut queue = NotificationQueue::<usize, &'static str>::default();
	assert!(queue.is_waiting());

	queue.push(SubscriberNotification::Next(1));
	queue.push(SubscriberNotification::Next(2));
	queue.push(SubscriberNotification::Next(3));
	queue.push(SubscriberNotification::Unsubscribe);

	assert_eq!(queue.len(), 4);
	assert!(!queue.is_waiting());
	assert_eq!(queue.pop_next_if_in_front(), Some(1));
	assert_eq!(queue.pop_next_if_in_front(), Some(2));
	assert_eq!(queue.pop_next_if_in_front(), Some(3));
	assert_eq!(queue.pop_next_if_in_front(), None);
	assert!(queue.is_unsubscribed());
}

#[test]
fn should_be_able_to_return_the_next_notification() {
	let mut queue = NotificationQueue::<usize, &'static str>::default();
	assert!(queue.is_waiting());

	queue.push(SubscriberNotification::Next(1));
	queue.push(SubscriberNotification::Next(2));

	assert_eq!(queue.get_front(), Some(&SubscriberNotification::Next(1)));
}

#[test]
fn should_push_a_complete_notification_with_the_complete_fn() {
	let mut queue = NotificationQueue::<usize, &'static str>::default();
	assert!(queue.is_waiting());

	queue.complete();

	assert!(queue.is_completed());
	assert!(
		!queue.is_unsubscribed(),
		"the notification queue should not automatically unsubscribe"
	);

	assert_eq!(queue.get_front(), Some(&SubscriberNotification::Complete));
}

#[test]
fn should_store_an_error_notification_with_the_error_fn() {
	let mut queue = NotificationQueue::<usize, &'static str>::default();
	assert!(queue.is_waiting());

	let error = "error";
	queue.error(error);

	assert!(queue.is_errored());
	assert!(
		!queue.is_unsubscribed(),
		"the notification queue should not automatically unsubscribe"
	);

	assert_eq!(queue.get_front(), None);
	assert_eq!(queue.take_error(), Some(error));
	assert_eq!(queue.take_error(), None);
}

#[test]
fn should_push_an_unsubscribe_notification_with_the_unsubscribe_fn() {
	let mut queue = NotificationQueue::<usize, &'static str>::default();
	assert!(queue.is_waiting());
	queue.unsubscribe();

	assert!(queue.is_unsubscribed());

	assert_eq!(
		queue.get_front(),
		Some(&SubscriberNotification::Unsubscribe)
	);
}

#[test]
fn should_not_mark_completed_before_queued_nexts_are_popped_when_using_complete_fn() {
	let mut queue = NotificationQueue::<usize, &'static str>::default();
	queue.push(SubscriberNotification::Next(1));
	queue.complete();

	assert!(!queue.is_completed());
	assert!(!queue.is_closed());
	assert_eq!(queue.pop_next_if_in_front(), Some(1));
	assert!(queue.is_completed());
	assert!(!queue.is_unsubscribed());
}

#[test]
fn should_not_mark_unsubscribed_before_queued_nexts_are_popped_when_using_unsubscribe_fn() {
	let mut queue = NotificationQueue::<usize, &'static str>::default();
	queue.push(SubscriberNotification::Next(1));
	queue.unsubscribe();

	assert!(!queue.is_unsubscribed());
	assert!(!queue.is_closed());
	assert_eq!(queue.pop_next_if_in_front(), Some(1));
	assert!(queue.is_unsubscribed());
}

#[test]
fn should_expose_unsubscribe_after_complete_at_front() {
	let mut queue = NotificationQueue::<usize, &'static str>::default();
	queue.push(SubscriberNotification::Next(1));
	queue.complete();
	queue.unsubscribe();

	assert!(!queue.is_completed());
	assert!(!queue.is_unsubscribed());
	assert_eq!(queue.pop_next_if_in_front(), Some(1));
	assert!(queue.is_completed());
	assert!(queue.is_unsubscribed());

	let mut empty_queue = NotificationQueue::<usize, &'static str>::default();
	empty_queue.complete();
	assert!(empty_queue.is_completed());
	assert!(!empty_queue.is_unsubscribed());
	empty_queue.unsubscribe();
	assert!(empty_queue.is_completed());
	assert!(empty_queue.is_unsubscribed());
}

#[test]
fn should_ignore_next_when_max_queue_length_is_zero() {
	for overflow_behavior in [
		QueueOverflowBehavior::DropOldest,
		QueueOverflowBehavior::IgnoreNext,
	] {
		let mut queue = NotificationQueue::<usize, &'static str>::new(QueueOverflowOptions {
			max_queue_length: 0,
			overflow_behavior,
		});
		queue.push(SubscriberNotification::Next(1));
		assert_eq!(queue.len(), 0);
		assert_eq!(queue.count_nexts(), 0);
		assert!(queue.is_waiting());
		assert_eq!(queue.pop_next_if_in_front(), None);

		queue.complete();
		assert!(queue.is_completed());
	}
}

#[test]
fn should_ignore_error_after_complete_and_keep_first_error_only() {
	let mut completed_queue = NotificationQueue::<usize, &'static str>::default();
	completed_queue.complete();
	completed_queue.error("late");

	assert!(completed_queue.is_completed());
	assert!(!completed_queue.is_errored());
	assert_eq!(completed_queue.take_error(), None);

	let mut errored_queue = NotificationQueue::<usize, &'static str>::default();
	errored_queue.error("first");
	errored_queue.error("second");

	assert!(errored_queue.is_errored());
	assert_eq!(errored_queue.take_error(), Some("first"));
	assert_eq!(errored_queue.take_error(), None);
}

#[test]
fn should_keep_unsubscribed_state_idempotent_on_repeated_unsubscribe() {
	let mut queue = NotificationQueue::<usize, &'static str>::default();
	queue.unsubscribe();
	queue.unsubscribe();

	assert!(queue.is_unsubscribed());
	assert!(queue.is_closed());
	assert_eq!(queue.len(), 2);
}

mod overflow_behavior_drop_oldest {

	use super::*;

	#[test]
	fn should_drop_the_oldest_notification_when_exceeding_limit() {
		let mut queue = NotificationQueue::<usize, &'static str>::new(QueueOverflowOptions {
			max_queue_length: 2,
			overflow_behavior: QueueOverflowBehavior::DropOldest,
		});
		assert!(queue.is_waiting());

		queue.push(SubscriberNotification::Next(1));
		queue.push(SubscriberNotification::Next(2));
		queue.push(SubscriberNotification::Next(3));
		queue.push(SubscriberNotification::Next(4));
		queue.push(SubscriberNotification::Unsubscribe);
		assert!(!queue.is_waiting());

		assert_eq!(queue.pop_next_if_in_front(), Some(3));
		assert_eq!(queue.pop_next_if_in_front(), Some(4));
		assert!(queue.is_unsubscribed());
	}

	#[test]
	fn should_drop_the_oldest_next_and_not_the_newest_when_exceeding_limit() {
		let mut queue = NotificationQueue::<usize, &'static str>::new(QueueOverflowOptions {
			max_queue_length: 2,
			overflow_behavior: QueueOverflowBehavior::DropOldest,
		});

		queue.push(SubscriberNotification::Next(1));
		queue.push(SubscriberNotification::Next(2));
		queue.push(SubscriberNotification::Complete);
		queue.push(SubscriberNotification::Next(3));

		assert_eq!(queue.len(), 3);
		assert_eq!(queue.pop_next_if_in_front(), Some(2));
		assert_eq!(queue.get_front(), Some(&SubscriberNotification::Complete));
	}

	#[test]
	fn should_take_up_the_state_of_the_new_front_after_dropping_the_oldest_next() {
		let mut queue = NotificationQueue::<usize, &'static str>::new(QueueOverflowOptions {
			max_queue_length: 1,
			overflow_behavior: QueueOverflowBehavior::DropOldest,
		});

		queue.push(SubscriberNotification::Next(1));
		queue.push(SubscriberNotification::Complete);
		queue.push(SubscriberNotification::Next(2));

		assert_eq!(queue.get_front(), Some(&SubscriberNotification::Complete));
		assert!(queue.is_completed());
	}

	#[test]
	fn should_never_drop_a_complete_that_is_in_front_of_the_oldest_next() {
		let mut queue = NotificationQueue::<usize, &'static str>::new(QueueOverflowOptions {
			max_queue_length: 2,
			overflow_behavior: QueueOverflowBehavior::DropOldest,
		});

		queue.push(SubscriberNotification::Complete);
		queue.push(SubscriberNotification::Next(1));
		queue.push(SubscriberNotification::Next(2));
		queue.push(SubscriberNotification::Next(3));

		assert_eq!(queue.len(), 3);
		assert_eq!(queue.get_front(), Some(&SubscriberNotification::Complete));
	}
}

mod overflow_behavior_ignore_next {

	use super::*;

	#[test]
	fn should_drop_the_newest_notification_when_exceeding_limit() {
		let mut queue = NotificationQueue::<usize, &'static str>::new(QueueOverflowOptions {
			max_queue_length: 2,
			overflow_behavior: QueueOverflowBehavior::IgnoreNext,
		});
		assert!(queue.is_waiting());

		queue.push(SubscriberNotification::Next(1));
		queue.push(SubscriberNotification::Next(2));
		queue.push(SubscriberNotification::Next(3));
		queue.push(SubscriberNotification::Next(4));
		queue.push(SubscriberNotification::Unsubscribe);
		assert!(!queue.is_waiting());

		assert_eq!(queue.pop_next_if_in_front(), Some(1));
		assert_eq!(queue.pop_next_if_in_front(), Some(2));
		assert!(queue.is_unsubscribed());
	}
}
