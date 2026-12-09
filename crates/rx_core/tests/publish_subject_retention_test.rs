use std::sync::{
	Arc, Mutex,
	atomic::{AtomicBool, AtomicUsize, Ordering},
};

use rx_core::prelude::*;
use rx_core_testing::prelude::*;

#[test]
fn should_drop_self_closing_take_1_subscribers_immediately_on_emission() {
	let mut subject = PublishSubject::<usize, &'static str>::default();
	let canary = Arc::new(());
	let completed_count = Arc::new(AtomicUsize::new(0));
	let mut subscriptions = Vec::with_capacity(1000);

	for _ in 0..1000 {
		let canary_clone = canary.clone();
		let completed_clone = completed_count.clone();
		let observer = FnObserver::new(
			move |_value: usize| {
				let _keep_alive = &canary_clone;
			},
			|_: &'static str| {},
			move || {
				completed_clone.fetch_add(1, Ordering::Relaxed);
			},
		);
		let subscription = subject.clone().take(1).subscribe(observer);
		subscriptions.push(subscription);
	}

	assert_eq!(Arc::strong_count(&canary), 1001);

	subject.next(42);
	drop(subscriptions);

	assert_eq!(completed_count.load(Ordering::Relaxed), 1000);
	assert_eq!(
		Arc::strong_count(&canary),
		1,
		"all self-closing take(1) observers must be pruned and dropped while subject stays open"
	);

	let live_destination = MockObserver::<usize, &'static str>::default();
	let notifications = live_destination.get_notification_collector();
	let _live = subject.subscribe(live_destination);
	subject.next(99);

	notifications.lock().assert_notifications(
		"publish_subject - live after pruning",
		0,
		[SubscriberNotification::Next(99)],
		true,
	);
}

#[test]
fn should_prune_self_closing_subscriber_even_when_subscription_handle_is_dropped_after_close() {
	let mut subject = PublishSubject::<usize>::default();
	let canary = Arc::new(());
	let canary_clone = canary.clone();

	let observer = FnObserver::new(
		move |_value: usize| {
			let _keep_alive = &canary_clone;
		},
		|_: Never| {},
		|| {},
	);
	let mut destination = SharedSubscriber::new(observer.upgrade());

	let mut subscription = subject.subscribe(destination.clone());
	assert_eq!(Arc::strong_count(&canary), 2);

	destination.unsubscribe();
	drop(destination);

	subscription.unsubscribe();
	drop(subscription);

	assert_eq!(
		Arc::strong_count(&canary),
		1,
		"unsubscribing a MulticastSubscription for an already-closed subscriber must drop it"
	);
}

#[test]
fn should_drain_reentrant_signal_queued_from_teardown_during_multicast_unsubscribe() {
	let mut subject = PublishSubject::<usize>::default();
	let mut subject_in_teardown = subject.clone();

	let listener = MockObserver::<usize>::default();
	let listener_notifications = listener.get_notification_collector();
	let _listener_sub = subject.subscribe(listener);

	let mut triggering = MockObserver::<usize>::default();
	triggering.add_fn(move || {
		subject_in_teardown.next(42);
	});
	let mut triggering_sub = subject.subscribe(triggering);

	triggering_sub.unsubscribe();

	listener_notifications.lock().assert_notifications(
		"publish_subject - reentrant next during multicast unsubscribe teardown",
		0,
		[SubscriberNotification::Next(42)],
		true,
	);
}

#[test]
fn should_skip_closed_subscriber_on_subject_unsubscribe_and_drop_closed_deferred_add() {
	let mut subject = PublishSubject::<usize>::default();

	let closed_observer = MockObserver::<usize>::default();
	let closed_notifications = closed_observer.get_notification_collector();
	let mut closed_dest = Arc::new(Mutex::new(closed_observer));
	let _sub = subject.subscribe(closed_dest.clone());
	closed_dest.unsubscribe();

	subject.unsubscribe();
	closed_notifications.lock().assert_notifications(
		"publish_subject - externally closed subscriber skipped on subject unsubscribe",
		0,
		[SubscriberNotification::Unsubscribe],
		true,
	);

	let mut active_subject = PublishSubject::<usize>::default();
	let mut subject_in_next = active_subject.clone();
	let deferred_observer = MockObserver::<usize>::default();
	let deferred_notifications = deferred_observer.get_notification_collector();
	let deferred_arc = Arc::new(Mutex::new(deferred_observer));
	let deferred_weak = Arc::downgrade(&deferred_arc);
	let deferred_slot = Mutex::new(Some(deferred_arc));
	let dropped_before_next = Arc::new(AtomicBool::new(false));
	let dropped_before_next_cb = dropped_before_next.clone();

	let _driver = active_subject.subscribe(FnObserver::new(
		move |value| {
			if value == 1 {
				if let Some(mut deferred_dest) = deferred_slot.lock().unwrap().take() {
					let deferred_sub = subject_in_next.subscribe(deferred_dest.clone());
					deferred_dest.unsubscribe();
					drop(deferred_dest);
					subject_in_next.next(2);
					drop(deferred_sub);
				}
			} else if value == 2 {
				dropped_before_next_cb.store(deferred_weak.strong_count() == 0, Ordering::Relaxed);
			}
		},
		|_: Never| {},
		|| {},
	));

	active_subject.next(1);

	assert!(
		dropped_before_next.load(Ordering::Relaxed),
		"closed deferred subscriber must be dropped before insertion on queue drain"
	);
	deferred_notifications.lock().assert_notifications(
		"publish_subject - deferred add closed before queue drain",
		0,
		[SubscriberNotification::Unsubscribe],
		true,
	);
}
