use std::sync::{
	Arc,
	atomic::{AtomicUsize, Ordering},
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
