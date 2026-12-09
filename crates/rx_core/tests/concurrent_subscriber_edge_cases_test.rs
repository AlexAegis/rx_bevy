use std::{
	num::NonZero,
	sync::{
		Arc,
		atomic::{AtomicUsize, Ordering},
	},
};

use rx_core::prelude::*;
use rx_core_subscriber_higher_order_concurrent::ConcurrentSubscriber;
use rx_core_testing::prelude::*;

fn tracked_inner(
	subject: PublishSubject<usize, &'static str>,
	subscribe_count: Arc<AtomicUsize>,
	canary: Arc<()>,
) -> ErasedObservable<usize, &'static str> {
	subject
		.on_subscribe(move |_| {
			subscribe_count.fetch_add(1, Ordering::Relaxed);
		})
		.finalize(move || drop(canary))
		.erase()
}

fn assert_unsubscribe_skips_and_drops_queued(limit: usize) {
	let destination = MockObserver::<usize, &'static str>::default();
	let notifications = destination.get_notification_collector();
	let mut subscriber = ConcurrentSubscriber::<ErasedObservable<usize, &'static str>, _>::new(
		destination.upgrade(),
		NonZero::new(limit).unwrap(),
	);

	let active_sub_count = Arc::new(AtomicUsize::new(0));
	let queued_sub_count = Arc::new(AtomicUsize::new(0));
	let canary = Arc::new(());

	let mut actives = Vec::with_capacity(limit);
	for _ in 0..limit {
		let subject = PublishSubject::<usize, &'static str>::default();
		subscriber.next(tracked_inner(
			subject.clone(),
			active_sub_count.clone(),
			canary.clone(),
		));
		actives.push(subject);
	}

	let mut queued = PublishSubject::<usize, &'static str>::default();
	subscriber.next(tracked_inner(
		queued.clone(),
		queued_sub_count.clone(),
		canary.clone(),
	));

	assert_eq!(active_sub_count.load(Ordering::Relaxed), limit);
	assert_eq!(queued_sub_count.load(Ordering::Relaxed), 0);

	subscriber.unsubscribe();

	assert!(subscriber.is_closed());
	assert_eq!(
		queued_sub_count.load(Ordering::Relaxed),
		0,
		"queued inner must never be subscribed during outer unsubscribe"
	);
	assert_eq!(
		Arc::strong_count(&canary),
		1,
		"all active and queued inner closures must be released"
	);

	actives[0].next(10);
	queued.next(20);

	notifications.lock().assert_notifications(
		"concurrent_subscriber - unsubscribe drops queued",
		0,
		[SubscriberNotification::Unsubscribe],
		true,
	);
}

fn assert_take_one_skips_and_drops_queued(limit: usize) {
	let destination = MockObserver::<usize, &'static str>::default();
	let notifications = destination.get_notification_collector();
	let take_destination = TakeOperator::new(1).operator_subscribe(destination.upgrade());
	let mut subscriber = ConcurrentSubscriber::<ErasedObservable<usize, &'static str>, _>::new(
		take_destination,
		NonZero::new(limit).unwrap(),
	);

	let active_sub_count = Arc::new(AtomicUsize::new(0));
	let queued_sub_count = Arc::new(AtomicUsize::new(0));
	let canary = Arc::new(());

	let mut actives = Vec::with_capacity(limit);
	for _ in 0..limit {
		let subject = PublishSubject::<usize, &'static str>::default();
		subscriber.next(tracked_inner(
			subject.clone(),
			active_sub_count.clone(),
			canary.clone(),
		));
		actives.push(subject);
	}

	let mut queued = PublishSubject::<usize, &'static str>::default();
	subscriber.next(tracked_inner(
		queued.clone(),
		queued_sub_count.clone(),
		canary.clone(),
	));

	assert_eq!(active_sub_count.load(Ordering::Relaxed), limit);
	assert_eq!(queued_sub_count.load(Ordering::Relaxed), 0);

	actives[0].next(1);

	assert!(subscriber.is_closed());
	assert_eq!(
		queued_sub_count.load(Ordering::Relaxed),
		0,
		"queued inner must never be subscribed when downstream closes early"
	);
	assert_eq!(
		Arc::strong_count(&canary),
		1,
		"all active and queued inner closures must be released after take(1)"
	);

	actives[0].next(2);
	queued.next(3);

	notifications.lock().assert_notifications(
		"concurrent_subscriber - take(1) drops queued",
		0,
		[
			SubscriberNotification::Next(1),
			SubscriberNotification::Complete,
		],
		true,
	);
}

#[test]
fn should_not_subscribe_queued_inner_on_outer_unsubscribe_limit_1() {
	assert_unsubscribe_skips_and_drops_queued(1);
}

#[test]
fn should_not_subscribe_queued_inner_on_outer_unsubscribe_limit_2() {
	assert_unsubscribe_skips_and_drops_queued(2);
}

#[test]
fn should_not_subscribe_queued_inner_when_take_1_closes_downstream_limit_1() {
	assert_take_one_skips_and_drops_queued(1);
}

#[test]
fn should_not_subscribe_queued_inner_when_take_1_closes_downstream_limit_2() {
	assert_take_one_skips_and_drops_queued(2);
}

#[test]
fn should_ignore_outer_next_after_outer_complete_while_inner_is_active_and_error_after_close() {
	let destination = MockObserver::<usize, &'static str>::default();
	let notifications = destination.get_notification_collector();
	let mut subscriber = ConcurrentSubscriber::<_, _>::new(destination, NonZero::new(2).unwrap());

	let canary = Arc::new(());
	let active_sub_count = Arc::new(AtomicUsize::new(0));
	let stale_sub_count = Arc::new(AtomicUsize::new(0));

	let mut active = PublishSubject::<usize, &'static str>::default();
	subscriber.next(tracked_inner(
		active.clone(),
		active_sub_count.clone(),
		canary.clone(),
	));
	subscriber.complete();
	assert!(!subscriber.is_closed());

	let stale = PublishSubject::<usize, &'static str>::default();
	subscriber.next(tracked_inner(
		stale,
		stale_sub_count.clone(),
		canary.clone(),
	));
	assert_eq!(active_sub_count.load(Ordering::Relaxed), 1);
	assert_eq!(stale_sub_count.load(Ordering::Relaxed), 0);

	active.next(10);
	active.complete();
	assert!(subscriber.is_closed());

	subscriber.error("stale outer error");
	notifications.lock().assert_notifications(
		"concurrent_subscriber - ignore outer next after complete and error after close",
		0,
		[
			SubscriberNotification::Next(10),
			SubscriberNotification::Complete,
		],
		true,
	);
}
