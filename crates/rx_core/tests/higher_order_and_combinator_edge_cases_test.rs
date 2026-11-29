use std::sync::{
	Arc,
	atomic::{AtomicUsize, Ordering},
};

use rx_core::prelude::*;
use rx_core_testing::prelude::*;

#[test]
fn should_not_subscribe_to_inner_for_switch_map_when_downstream_is_take_zero() {
	let subscribed = Arc::new(AtomicUsize::new(0));
	let subscribed_clone = subscribed.clone();

	let mock = MockObserver::default();
	let collector = mock.get_notification_collector();

	let _s = just(1usize)
		.switch_map(
			move |v| {
				let counter = subscribed_clone.clone();
				deferred_observable(move || {
					counter.fetch_add(1, Ordering::Relaxed);
					just(v)
				})
			},
			Never::map_into(),
		)
		.take(0)
		.subscribe(mock);

	assert_eq!(subscribed.load(Ordering::Relaxed), 0);
	collector.lock().assert_notifications(
		"switch_map take(0)",
		0,
		[SubscriberNotification::Complete],
		true,
	);
}

#[test]
fn should_not_subscribe_to_inner_for_exhaust_map_when_downstream_is_take_zero() {
	let subscribed = Arc::new(AtomicUsize::new(0));
	let subscribed_clone = subscribed.clone();

	let mock = MockObserver::default();
	let collector = mock.get_notification_collector();

	let _s = just(1usize)
		.exhaust_map(
			move |v| {
				let counter = subscribed_clone.clone();
				deferred_observable(move || {
					counter.fetch_add(1, Ordering::Relaxed);
					just(v)
				})
			},
			Never::map_into(),
		)
		.take(0)
		.subscribe(mock);

	assert_eq!(subscribed.load(Ordering::Relaxed), 0);
	collector.lock().assert_notifications(
		"exhaust_map take(0)",
		0,
		[SubscriberNotification::Complete],
		true,
	);
}

#[test]
fn should_not_subscribe_to_fallback_for_catch_when_downstream_is_take_zero() {
	let subscribed = Arc::new(AtomicUsize::new(0));
	let subscribed_clone = subscribed.clone();

	let mock = MockObserver::default();
	let collector = mock.get_notification_collector();

	let _s = throw(MockError)
		.map_never::<usize>()
		.catch(move |_| {
			let counter = subscribed_clone.clone();
			deferred_observable(move || {
				counter.fetch_add(1, Ordering::Relaxed);
				just(1usize)
			})
		})
		.take(0)
		.subscribe(mock);

	assert_eq!(subscribed.load(Ordering::Relaxed), 0);
	collector.lock().assert_notifications(
		"catch take(0)",
		0,
		[SubscriberNotification::Complete],
		true,
	);
}

#[test]
fn should_not_debug_panic_when_two_concurrent_inners_error_in_merge_map() {
	let mock = MockObserver::default();
	let collector = mock.get_notification_collector();

	let mut outer = PublishSubject::<usize, &'static str>::default();
	let mut inner_1 = PublishSubject::<usize, &'static str>::default();
	let mut inner_2 = PublishSubject::<usize, &'static str>::default();
	let inner_1_for_map = inner_1.clone();
	let inner_2_for_map = inner_2.clone();
	let mut inner_2_trigger = inner_2.clone();

	let _s = outer
		.clone()
		.merge_map(
			move |id| {
				if id == 1 {
					inner_1_for_map.clone().erase()
				} else {
					inner_2_for_map.clone().erase()
				}
			},
			2,
			|e| e,
		)
		.finalize(move || {
			inner_2_trigger.error("e2");
		})
		.subscribe(mock);

	outer.next(1);
	outer.next(2);
	inner_1.error("e1");
	inner_2.error("e2");

	collector.lock().assert_notifications(
		"merge_map concurrent errors",
		0,
		[SubscriberNotification::Error("e1")],
		true,
	);
}

#[test]
fn should_close_exhaust_map_outer_and_inner_when_inner_closes_downstream_synchronously() {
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
	let mock = MockObserver::default();
	let collector = mock.get_notification_collector();

	let inner_torn_down = Arc::new(AtomicUsize::new(0));
	let inner_torn_down_clone = inner_torn_down.clone();

	let sub = outer
		.clone()
		.exhaust_map(
			move |value| SyncEmitOpenSubObservable {
				value,
				inner_torn_down: inner_torn_down_clone.clone(),
			},
			Never::map_into(),
		)
		.take(1)
		.subscribe(mock);

	outer.next(1);
	assert!(sub.is_closed());
	assert_eq!(inner_torn_down.load(Ordering::Relaxed), 1);
	drop(sub);

	collector.lock().assert_notifications(
		"exhaust_map take(1) open inner",
		0,
		[
			SubscriberNotification::Next(1),
			SubscriberNotification::Complete,
		],
		true,
	);
}

#[test]
fn should_unsubscribe_downstream_when_last_inner_unsubscribes_after_outer_completed() {
	let mut outer = PublishSubject::<usize>::default();
	let mut inner = PublishSubject::<usize>::default();
	let inner_for_map = inner.clone();

	let mock = MockObserver::default();
	let collector = mock.get_notification_collector();

	let _s = outer
		.clone()
		.switch_map(move |_| inner_for_map.clone(), Never::map_into())
		.subscribe(mock);

	outer.next(1);
	outer.complete();
	inner.unsubscribe();

	collector.lock().assert_notifications(
		"switch_map last inner unsubscribe",
		0,
		[SubscriberNotification::Unsubscribe],
		true,
	);
}

#[test]
fn should_skip_second_source_and_forward_single_error_for_combinators() {
	{
		let o2_subscribed = Arc::new(AtomicUsize::new(0));
		let o2_counter = o2_subscribed.clone();
		let mock = MockObserver::default();
		let collector = mock.get_notification_collector();
		let _s = combine_latest(
			throw::<&'static str>("e1"),
			deferred_observable(move || {
				o2_counter.fetch_add(1, Ordering::Relaxed);
				throw::<&'static str>("e2")
			}),
		)
		.subscribe(mock);

		assert_eq!(o2_subscribed.load(Ordering::Relaxed), 0);
		collector.lock().assert_notifications(
			"combine_latest throw throw",
			0,
			[SubscriberNotification::Error("e1")],
			true,
		);
	}

	{
		let o2_subscribed = Arc::new(AtomicUsize::new(0));
		let o2_counter = o2_subscribed.clone();
		let mock = MockObserver::default();
		let collector = mock.get_notification_collector();
		let _s = combine_changes(
			throw::<&'static str>("e1"),
			deferred_observable(move || {
				o2_counter.fetch_add(1, Ordering::Relaxed);
				throw::<&'static str>("e2")
			}),
		)
		.subscribe(mock);

		assert_eq!(o2_subscribed.load(Ordering::Relaxed), 0);
		collector.lock().assert_notifications(
			"combine_changes throw throw",
			0,
			[SubscriberNotification::Error("e1")],
			true,
		);
	}

	{
		let o2_subscribed = Arc::new(AtomicUsize::new(0));
		let o2_counter = o2_subscribed.clone();
		let mock = MockObserver::default();
		let collector = mock.get_notification_collector();
		let _s = join(
			throw::<&'static str>("e1"),
			deferred_observable(move || {
				o2_counter.fetch_add(1, Ordering::Relaxed);
				throw::<&'static str>("e2")
			}),
		)
		.subscribe(mock);

		assert_eq!(o2_subscribed.load(Ordering::Relaxed), 0);
		collector.lock().assert_notifications(
			"join throw throw",
			0,
			[SubscriberNotification::Error("e1")],
			true,
		);
	}

	{
		let o2_subscribed = Arc::new(AtomicUsize::new(0));
		let o2_counter = o2_subscribed.clone();
		let mock = MockObserver::default();
		let collector = mock.get_notification_collector();
		let _s = zip(
			throw::<&'static str>("e1"),
			deferred_observable(move || {
				o2_counter.fetch_add(1, Ordering::Relaxed);
				throw::<&'static str>("e2")
			}),
		)
		.subscribe(mock);

		assert_eq!(o2_subscribed.load(Ordering::Relaxed), 0);
		collector.lock().assert_notifications(
			"zip throw throw",
			0,
			[SubscriberNotification::Error("e1")],
			true,
		);
	}
}

#[test]
fn should_skip_both_sources_when_combinators_receive_pre_closed_destination() {
	fn assert_skips_both<O>(
		label: &str,
		build: impl FnOnce(ErasedObservable<usize, Never>, ErasedObservable<usize, Never>) -> O,
	) where
		O: 'static + Observable<OutError = Never> + Send + Sync,
		O::Out: PartialEq + std::fmt::Debug,
	{
		let o1_count = Arc::new(AtomicUsize::new(0));
		let o2_count = Arc::new(AtomicUsize::new(0));
		let c1 = o1_count.clone();
		let c2 = o2_count.clone();

		let mock = MockObserver::default();
		let collector = mock.get_notification_collector();
		let sub = build(
			deferred_observable(move || {
				c1.fetch_add(1, Ordering::Relaxed);
				just(1usize)
			})
			.erase(),
			deferred_observable(move || {
				c2.fetch_add(1, Ordering::Relaxed);
				just(2usize)
			})
			.erase(),
		)
		.take(0)
		.subscribe(mock);

		assert!(sub.is_closed(), "{label} subscription should be closed");
		assert_eq!(o1_count.load(Ordering::Relaxed), 0, "{label} subscribed o1");
		assert_eq!(o2_count.load(Ordering::Relaxed), 0, "{label} subscribed o2");
		collector
			.lock()
			.assert_notifications(label, 0, [SubscriberNotification::Complete], true);
	}

	assert_skips_both("combine_latest take(0)", combine_latest);
	assert_skips_both("combine_changes take(0)", combine_changes);
	assert_skips_both("join take(0)", join);
	assert_skips_both("zip take(0)", zip);
}
