use std::sync::{
	Arc,
	atomic::{AtomicBool, AtomicUsize, Ordering},
};

use rx_core::prelude::*;
use rx_core_subscriber_higher_order_switch::SwitchSubscriber;
use rx_core_testing::prelude::*;

#[test]
fn should_switch_to_new_input_observables_immediately() {
	let destination = MockObserver::<usize, &'static str>::default();
	let notification_collector = destination.get_notification_collector();

	let mut switch_subscriber =
		SwitchSubscriber::<PublishSubject<usize, &'static str>, _>::new(destination);

	let mut inner_1 = PublishSubject::<usize, &'static str>::default();
	let mut inner_2 = PublishSubject::<usize, &'static str>::default();

	switch_subscriber.next(inner_1.clone());

	notification_collector
		.lock()
		.assert_is_empty("switch_subscriber");

	inner_1.next(0);
	inner_2.next(99); // Should be ignored!
	inner_1.next(1);

	inner_2.next(98); // Should be ignored!

	switch_subscriber.next(inner_2.clone()); // It should subscribe to it even when the previous one had not finished yet!

	inner_2.next(2);
	inner_2.next(3);
	switch_subscriber.complete(); // Should not complete it just yet, there is an active inner subscription!
	inner_2.complete();

	notification_collector.lock().assert_notifications(
		"switch_subscriber",
		0,
		[
			SubscriberNotification::Next(0),
			SubscriberNotification::Next(1),
			SubscriberNotification::Next(2),
			SubscriberNotification::Next(3),
			SubscriberNotification::Complete,
		],
		true,
	);

	assert!(switch_subscriber.is_closed())
}

#[test]
fn should_immediately_complete_if_there_are_no_active_subscriptions() {
	let destination = MockObserver::<usize, &'static str>::default();
	let notification_collector = destination.get_notification_collector();

	let mut switch_subscriber =
		SwitchSubscriber::<PublishSubject<usize, &'static str>, _>::new(destination);

	switch_subscriber.complete();

	notification_collector.lock().assert_notifications(
		"switch_subscriber",
		0,
		[SubscriberNotification::Complete],
		true,
	);

	assert!(switch_subscriber.is_closed())
}

#[test]
fn should_immediately_error_by_an_inner_error() {
	let destination = MockObserver::<usize, &'static str>::default();
	let notification_collector = destination.get_notification_collector();

	let mut switch_subscriber =
		SwitchSubscriber::<PublishSubject<usize, &'static str>, _>::new(destination);

	let mut inner_1 = PublishSubject::<usize, &'static str>::default();
	let mut inner_2 = PublishSubject::<usize, &'static str>::default();

	switch_subscriber.next(inner_1.clone());
	switch_subscriber.next(inner_2.clone());

	notification_collector
		.lock()
		.assert_is_empty("switch_subscriber");

	let error = "error";
	inner_1.error(error);

	notification_collector
		.lock()
		.assert_is_empty("switch_subscriber - after an already unsubscribed source errored");

	inner_2.error(error);

	notification_collector.lock().assert_notifications(
		"switch_subscriber",
		0,
		[SubscriberNotification::Error(error)],
		true,
	);

	assert!(switch_subscriber.is_closed())
}

#[test]
fn should_immediately_error_by_an_upstream_error() {
	let destination = MockObserver::<usize, &'static str>::default();
	let notification_collector = destination.get_notification_collector();

	let mut switch_subscriber =
		SwitchSubscriber::<PublishSubject<usize, &'static str>, _>::new(destination);

	let error = "error";
	switch_subscriber.error(error);

	notification_collector.lock().assert_notifications(
		"switch_subscriber",
		0,
		[SubscriberNotification::Error(error)],
		true,
	);

	assert!(switch_subscriber.is_closed())
}

#[test]
fn should_also_run_teardowns_on_unsubscribe() {
	let destination = MockObserver::<usize, &'static str>::default();

	let mut switch_subscriber =
		SwitchSubscriber::<PublishSubject<usize, &'static str>, _>::new(destination);

	let tracked_teardown = switch_subscriber.add_tracked_teardown("exhaust");

	switch_subscriber.unsubscribe();

	tracked_teardown.assert_was_torn_down();

	assert!(switch_subscriber.is_closed())
}

#[test]
fn should_also_run_teardowns_immediately_when_added_to_an_already_closed_subscriber() {
	let destination = MockObserver::<usize, &'static str>::default();

	let mut switch_subscriber =
		SwitchSubscriber::<PublishSubject<usize, &'static str>, _>::new(destination);

	switch_subscriber.unsubscribe();

	let tracked_teardown = switch_subscriber.add_tracked_teardown("exhaust");

	tracked_teardown.assert_was_torn_down();

	assert!(switch_subscriber.is_closed())
}

#[test]
fn should_run_teardowns_of_inner_subscribers_when_switching() {
	let destination = MockObserver::<usize, &'static str>::default();
	let notification_collector = destination.get_notification_collector();

	let mut switch_subscriber =
		SwitchSubscriber::<ErasedObservable<usize, &'static str>, _>::new(destination);

	let mut inner_1 = PublishSubject::<usize, &'static str>::default();
	let inner_2 = PublishSubject::<usize, &'static str>::default();

	let inner_1_unsubscribed = Arc::new(AtomicBool::new(false));
	let inner_1_unsubscribed_clone = inner_1_unsubscribed.clone();

	switch_subscriber.next(
		inner_1
			.clone()
			.finalize(move || inner_1_unsubscribed_clone.store(true, Ordering::Relaxed))
			.erase(),
	);

	switch_subscriber.next(inner_1.clone().erase());

	notification_collector
		.lock()
		.assert_is_empty("switch_subscriber");

	inner_1.next(0);
	inner_1.next(1);

	switch_subscriber.next(inner_2.clone().erase()); // It should subscribe to it even when the previous one had not finished yet!

	assert!(inner_1_unsubscribed.load(Ordering::Relaxed));
}

#[test]
fn should_be_able_to_unsubscribe_early_if_downstream_is_closed() {
	let destination = MockObserver::<usize, &'static str>::default();
	let notification_collector = destination.get_notification_collector();

	let mut switch_subscriber = SwitchSubscriber::<ErasedObservable<usize, &'static str>, _>::new(
		TakeOperator::new(1).operator_subscribe(destination),
	);

	let mut inner_1 = PublishSubject::<usize, &'static str>::default();

	let inner_1_unsubscribed = Arc::new(AtomicBool::new(false));
	let inner_1_unsubscribed_clone = inner_1_unsubscribed.clone();

	switch_subscriber.next(
		inner_1
			.clone()
			.finalize(move || inner_1_unsubscribed_clone.store(true, Ordering::Relaxed))
			.erase(),
	);

	inner_1.next(0);

	switch_subscriber.unsubscribe();

	inner_1.next(1);
	notification_collector.print();

	notification_collector.lock().assert_notifications(
		"switch_subscriber",
		0,
		[
			SubscriberNotification::Next(0),
			SubscriberNotification::Complete,
		],
		true,
	);

	assert!(inner_1_unsubscribed.load(Ordering::Relaxed));
}

#[test]
fn should_unsubscribe_inner_and_outer_when_inner_closes_downstream_synchronously() {
	struct SyncEmitOpenSubObservable {
		value: usize,
		inner_torn_down: Arc<AtomicUsize>,
	}

	impl WithPrimaryCategory for SyncEmitOpenSubObservable {
		type PrimaryCategory = PrimaryCategoryObservable;
	}

	impl ObservableOutput for SyncEmitOpenSubObservable {
		type Out = usize;
		type OutError = Never;
	}

	impl Observable for SyncEmitOpenSubObservable {
		type Subscription<Destination>
			= SharedSubscription
		where
			Destination: 'static + Subscriber<In = Self::Out, InError = Self::OutError>;

		fn subscribe<Destination>(
			&mut self,
			observer: Destination,
		) -> Self::Subscription<Destination::Upgraded>
		where
			Destination: 'static + UpgradeableObserver<In = Self::Out, InError = Self::OutError>,
		{
			let mut dest = observer.upgrade();
			let mut inner_sub = SharedSubscription::default();
			let counter = self.inner_torn_down.clone();
			inner_sub.add_fn(move || {
				counter.fetch_add(1, Ordering::Relaxed);
			});
			dest.next(self.value);
			inner_sub
		}
	}

	let mut outer = PublishSubject::<usize>::default();
	let outer_torn_down = Arc::new(AtomicUsize::new(0));
	let outer_torn_down_clone = outer_torn_down.clone();
	let inner_torn_down = Arc::new(AtomicUsize::new(0));
	let inner_torn_down_clone = inner_torn_down.clone();

	let destination = MockObserver::default();
	let collector = destination.get_notification_collector();

	let sub = outer
		.clone()
		.finalize(move || {
			outer_torn_down_clone.fetch_add(1, Ordering::Relaxed);
		})
		.switch_map(
			move |value| SyncEmitOpenSubObservable {
				value,
				inner_torn_down: inner_torn_down_clone.clone(),
			},
			Never::map_into(),
		)
		.take(1)
		.subscribe(destination);

	outer.next(1);
	assert!(sub.is_closed());
	assert_eq!(inner_torn_down.load(Ordering::Relaxed), 1);
	assert_eq!(outer_torn_down.load(Ordering::Relaxed), 1);
	drop(sub);

	collector.lock().assert_notifications(
		"switch_map sync close open inner",
		0,
		[
			SubscriberNotification::Next(1),
			SubscriberNotification::Complete,
		],
		true,
	);

	struct CountingClosedSubscription {
		unsubscribe_calls: Arc<AtomicUsize>,
	}

	impl WithPrimaryCategory for CountingClosedSubscription {
		type PrimaryCategory = PrimaryCategorySubscription;
	}

	impl SubscriptionLike for CountingClosedSubscription {
		fn is_closed(&self) -> bool {
			true
		}

		fn unsubscribe(&mut self) {
			self.unsubscribe_calls.fetch_add(1, Ordering::Relaxed);
		}
	}

	impl TeardownCollection for CountingClosedSubscription {
		fn add_teardown(&mut self, teardown: Teardown) {
			teardown.execute();
		}
	}

	impl Drop for CountingClosedSubscription {
		fn drop(&mut self) {}
	}

	struct SyncEmitClosedSubObservable {
		value: usize,
		unsubscribe_calls: Arc<AtomicUsize>,
	}

	impl WithPrimaryCategory for SyncEmitClosedSubObservable {
		type PrimaryCategory = PrimaryCategoryObservable;
	}

	impl ObservableOutput for SyncEmitClosedSubObservable {
		type Out = usize;
		type OutError = Never;
	}

	impl Observable for SyncEmitClosedSubObservable {
		type Subscription<Destination>
			= CountingClosedSubscription
		where
			Destination: 'static + Subscriber<In = Self::Out, InError = Self::OutError>;

		fn subscribe<Destination>(
			&mut self,
			observer: Destination,
		) -> Self::Subscription<Destination::Upgraded>
		where
			Destination: 'static + UpgradeableObserver<In = Self::Out, InError = Self::OutError>,
		{
			let mut dest = observer.upgrade();
			dest.next(self.value);
			CountingClosedSubscription {
				unsubscribe_calls: self.unsubscribe_calls.clone(),
			}
		}
	}

	let mut closed_inner_outer = PublishSubject::<usize>::default();
	let closed_inner_unsub_calls = Arc::new(AtomicUsize::new(0));
	let closed_inner_unsub_calls_cb = closed_inner_unsub_calls.clone();
	let closed_inner_dest = MockObserver::default();
	let closed_inner_collector = closed_inner_dest.get_notification_collector();
	let closed_inner_sub = closed_inner_outer
		.clone()
		.switch_map(
			move |value| SyncEmitClosedSubObservable {
				value,
				unsubscribe_calls: closed_inner_unsub_calls_cb.clone(),
			},
			Never::map_into(),
		)
		.take(1)
		.subscribe(closed_inner_dest);

	closed_inner_outer.next(7);
	assert!(closed_inner_sub.is_closed());
	assert_eq!(closed_inner_unsub_calls.load(Ordering::Relaxed), 0);
	closed_inner_collector.lock().assert_notifications(
		"switch_map sync close closed inner",
		0,
		[
			SubscriberNotification::Next(7),
			SubscriberNotification::Complete,
		],
		true,
	);
}
