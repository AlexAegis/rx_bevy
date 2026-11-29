use std::sync::{
	Arc, Mutex,
	atomic::{AtomicBool, AtomicUsize, Ordering},
};

use rx_core::prelude::*;
use rx_core_testing::prelude::*;

#[test]
fn share_disconnect_when_ref_count_zero_tears_down_sync_source_on_take_1() {
	let torn_down = Arc::new(AtomicBool::new(false));
	let torn_down_clone = torn_down.clone();

	let destination = MockObserver::<usize, Never>::default();
	let notifications = destination.get_notification_collector();

	let mut shared = BehaviorSubject::<usize, Never>::new(1)
		.finalize(move || {
			torn_down_clone.store(true, Ordering::Relaxed);
		})
		.share(
			ConnectableOptions::<ProvideWithDefault<PublishSubject<usize, Never>>>::default()
				.disconnect_when_ref_count_zero(),
		);

	let subscription =
		shared.subscribe(TakeOperator::new(1).operator_subscribe(destination.upgrade()));

	assert!(subscription.is_closed());
	assert!(
		!shared.is_connected(),
		"shared observable must not remain connected when ref count hits zero during connect"
	);
	assert!(
		torn_down.load(Ordering::Relaxed),
		"source teardown must run when ref count hits zero synchronously during connect"
	);
	notifications.lock().assert_notifications(
		"share - disconnect when ref count zero on take(1)",
		0,
		[
			SubscriberNotification::Next(1),
			SubscriberNotification::Complete,
		],
		true,
	);
}

#[test]
fn share_observable_allows_reentrant_subscribe_during_sync_connect() {
	let mut shared = just(1_usize).share(ConnectableOptions::<
		ProvideWithDefault<PublishSubject<usize, Never>>,
	>::default());
	let mut shared_in_next = shared.clone();

	let outer_destination = MockObserver::<usize, Never>::default();
	let outer_notifications = outer_destination.get_notification_collector();

	let inner_destination = MockObserver::<usize, Never>::default();
	let inner_notifications = inner_destination.get_notification_collector();
	let inner_observer_slot = Arc::new(Mutex::new(Some(inner_destination)));
	let inner_sub_holder = Arc::new(Mutex::new(None));
	let inner_sub_holder_cb = inner_sub_holder.clone();

	let outer_subscription = shared.subscribe(
		TapNextOperator::new(move |value| {
			if *value == 1
				&& let Some(inner_dest) = inner_observer_slot.lock().unwrap().take()
			{
				let inner_sub = shared_in_next.subscribe(inner_dest);
				*inner_sub_holder_cb.lock().unwrap() = Some(inner_sub);
			}
		})
		.operator_subscribe(outer_destination.upgrade()),
	);

	assert!(outer_subscription.is_closed());
	assert!(!shared.is_connected());

	outer_notifications.lock().assert_notifications(
		"share - outer sync reentrant subscribe",
		0,
		[
			SubscriberNotification::Next(1),
			SubscriberNotification::Complete,
		],
		true,
	);
	inner_notifications.lock().assert_notifications(
		"share - inner sync reentrant subscribe",
		0,
		[SubscriberNotification::Complete],
		true,
	);

	drop(inner_sub_holder);
}

#[test]
fn connectable_observable_allows_reentrant_subscribe_and_disconnect() {
	let mut connectable = ConnectableObservable::new(
		(1_usize..=3).into_observable(),
		ConnectableOptions::<ProvideWithDefault<PublishSubject<usize, Never>>>::default(),
	);

	let mut connectable_in_next = connectable.clone();
	let late_values = Arc::new(Mutex::new(Vec::new()));
	let late_values_clone = late_values.clone();
	let outer_values = Arc::new(Mutex::new(Vec::new()));
	let outer_values_clone = outer_values.clone();
	let late_sub_holder = Arc::new(Mutex::new(None));
	let late_sub_holder_clone = late_sub_holder.clone();

	let _outer_sub = connectable.subscribe(FnObserver::new(
		move |value| {
			outer_values_clone.lock().unwrap().push(value);
			if value == 1 {
				let late_values_inner = late_values_clone.clone();
				let late_sub = connectable_in_next.subscribe(FnObserver::new(
					move |late_val| {
						late_values_inner.lock().unwrap().push(late_val);
					},
					|_| {},
					|| {},
				));
				*late_sub_holder_clone.lock().unwrap() = Some(late_sub);
			} else if value == 2 {
				connectable_in_next.disconnect();
			}
		},
		|_| {},
		|| {},
	));

	let handle = connectable.connect();

	assert_eq!(*outer_values.lock().unwrap(), vec![1, 2, 3]);
	assert!(!connectable.is_connected());
	assert!(handle.is_closed());
	drop(late_sub_holder);
}

#[test]
fn connectable_observable_allows_reentrant_subscribe_from_behavior_replay() {
	let mut connectable = ConnectableObservable::new(
		never().map_never_both::<usize, Never>(),
		ConnectableOptions::new(ProvideWithCloneOf(BehaviorSubject::<usize, Never>::new(10))),
	);

	let mut connectable_in_cb = connectable.clone();
	let seen_count = Arc::new(AtomicUsize::new(0));
	let seen_outer = seen_count.clone();
	let seen_inner = seen_count.clone();

	let _sub = connectable.subscribe(FnObserver::new(
		move |value| {
			seen_outer.fetch_add(value, Ordering::Relaxed);
			let seen_inner = seen_inner.clone();
			let _nested = connectable_in_cb.subscribe(FnObserver::new(
				move |nested_value| {
					seen_inner.fetch_add(nested_value, Ordering::Relaxed);
				},
				|_| {},
				|| {},
			));
		},
		|_| {},
		|| {},
	));

	assert_eq!(seen_count.load(Ordering::Relaxed), 20);
}

#[test]
fn connectable_observable_allows_reentrant_disconnect_then_reconnect_on_sync_source() {
	let subscribe_count = Arc::new(AtomicUsize::new(0));
	let subscribe_count_clone = subscribe_count.clone();
	let mut connectable = ConnectableObservable::new(
		deferred_observable(move || {
			let run = subscribe_count_clone.fetch_add(1, Ordering::Relaxed);
			just(run + 1).map_never::<Never>()
		}),
		ConnectableOptions::<ProvideWithDefault<PublishSubject<usize, Never>>>::default(),
	);

	let mut connectable_in_next = connectable.clone();
	let reconnected = Arc::new(AtomicBool::new(false));
	let reconnected_clone = reconnected.clone();
	let received = Arc::new(Mutex::new(Vec::new()));
	let received_clone = received.clone();

	let _sub = connectable.subscribe(FnObserver::new(
		move |value| {
			received_clone.lock().unwrap().push(value);
			if !reconnected_clone.swap(true, Ordering::Relaxed) {
				connectable_in_next.disconnect();
				let _second_handle = connectable_in_next.connect();
			}
		},
		|_| {},
		|| {},
	));

	let _first_handle = connectable.connect();

	assert_eq!(subscribe_count.load(Ordering::Relaxed), 2);
	assert_eq!(*received.lock().unwrap(), vec![1]);
	assert!(!connectable.is_connected());
}

#[test]
fn share_disconnect_when_ref_count_zero_allows_resubscribe_inside_finalize() {
	let second_destination = MockObserver::<usize, Never>::default();
	let second_notifications = second_destination.get_notification_collector();
	let second_dest_slot = Arc::new(Mutex::new(Some(second_destination)));
	let second_sub_holder = Arc::new(Mutex::new(None));
	let second_sub_holder_cb = second_sub_holder.clone();
	let resubscribe_slot: Arc<Mutex<Option<ErasedObservable<usize, Never>>>> =
		Arc::new(Mutex::new(None));
	let resubscribe_in_finalize = resubscribe_slot.clone();
	let finalize_count = Arc::new(AtomicUsize::new(0));
	let finalize_count_cb = finalize_count.clone();

	let mut shared = BehaviorSubject::<usize, Never>::new(1)
		.finalize(move || {
			finalize_count_cb.fetch_add(1, Ordering::Relaxed);
			if let Some(mut shared_obs) =
				Option::take(&mut *resubscribe_in_finalize.lock().unwrap())
				&& let Some(second_dest) = second_dest_slot.lock().unwrap().take()
			{
				let second_sub = shared_obs.subscribe(second_dest);
				*second_sub_holder_cb.lock().unwrap() = Some(second_sub);
			}
		})
		.share(
			ConnectableOptions::<ProvideWithDefault<PublishSubject<usize, Never>>>::default()
				.disconnect_when_ref_count_zero(),
		);
	*resubscribe_slot.lock().unwrap() = Some(shared.clone().erase());

	let first_destination = MockObserver::<usize, Never>::default();
	let first_notifications = first_destination.get_notification_collector();

	let first_sub =
		shared.subscribe(TakeOperator::new(1).operator_subscribe(first_destination.upgrade()));

	assert!(first_sub.is_closed());
	assert_eq!(finalize_count.load(Ordering::Relaxed), 1);
	first_notifications.lock().assert_notifications(
		"share - first take(1) subscriber",
		0,
		[
			SubscriberNotification::Next(1),
			SubscriberNotification::Complete,
		],
		true,
	);
	second_notifications.lock().assert_notifications(
		"share - resubscribed in finalize",
		0,
		[SubscriberNotification::Next(1)],
		true,
	);

	second_sub_holder
		.lock()
		.unwrap()
		.take()
		.unwrap()
		.unsubscribe();
	assert!(!shared.is_connected());
	assert_eq!(finalize_count.load(Ordering::Relaxed), 2);
}

struct ClosingOnAddTeardownSubscription {
	closed: AtomicBool,
}

impl WithPrimaryCategory for ClosingOnAddTeardownSubscription {
	type PrimaryCategory = PrimaryCategorySubscription;
}

impl SubscriptionLike for ClosingOnAddTeardownSubscription {
	fn is_closed(&self) -> bool {
		self.closed.load(Ordering::Acquire)
	}

	fn unsubscribe(&mut self) {
		self.closed.store(true, Ordering::Release);
	}
}

impl TeardownCollection for ClosingOnAddTeardownSubscription {
	fn add_teardown(&mut self, teardown: Teardown) {
		self.closed.store(true, Ordering::Release);
		teardown.execute();
	}
}

impl Drop for ClosingOnAddTeardownSubscription {
	fn drop(&mut self) {}
}

struct ClosingOnAddTeardownObservable;

impl WithPrimaryCategory for ClosingOnAddTeardownObservable {
	type PrimaryCategory = PrimaryCategoryObservable;
}

impl ObservableOutput for ClosingOnAddTeardownObservable {
	type Out = usize;
	type OutError = Never;
}

impl Observable for ClosingOnAddTeardownObservable {
	type Subscription<Destination>
		= ClosingOnAddTeardownSubscription
	where
		Destination: 'static + Subscriber<In = Self::Out, InError = Self::OutError>;

	fn subscribe<Destination>(
		&mut self,
		destination: Destination,
	) -> Self::Subscription<Destination::Upgraded>
	where
		Destination:
			'static + UpgradeableObserver<In = Self::Out, InError = Self::OutError> + Send + Sync,
	{
		let mut dest = destination.upgrade();
		dest.next(1);
		ClosingOnAddTeardownSubscription {
			closed: AtomicBool::new(false),
		}
	}
}

#[test]
fn connection_handle_add_teardown_does_not_deadlock_if_inner_closes_during_attach() {
	let mut handle = ConnectionHandle::new(ClosingOnAddTeardownSubscription {
		closed: AtomicBool::new(false),
	});
	let mut handle_in_teardown = handle.clone();
	let teardown_ran = Arc::new(AtomicBool::new(false));
	let teardown_ran_clone = teardown_ran.clone();

	handle.add_fn(move || {
		assert!(handle_in_teardown.is_closed());
		handle_in_teardown.unsubscribe();
		teardown_ran_clone.store(true, Ordering::Relaxed);
	});

	assert!(teardown_ran.load(Ordering::Relaxed));
	assert!(handle.is_closed());
}

#[test]
fn connectable_recovers_if_pending_teardown_panics_during_activate() {
	let mut connectable = ConnectableObservable::new(
		ClosingOnAddTeardownObservable,
		ConnectableOptions::<ProvideWithDefault<PublishSubject<usize, Never>>>::default(),
	);

	let mut connectable_in_next = connectable.clone();
	let should_attach_panic = Arc::new(AtomicBool::new(true));
	let should_attach_panic_cb = should_attach_panic.clone();
	let captured_handle = Arc::new(Mutex::new(None));
	let captured_handle_cb = captured_handle.clone();
	let received = Arc::new(Mutex::new(Vec::new()));
	let received_cb = received.clone();

	let _sub = connectable.subscribe(FnObserver::new(
		move |value| {
			received_cb.lock().unwrap().push(value);
			if should_attach_panic_cb.swap(false, Ordering::AcqRel) {
				let mut in_flight = connectable_in_next.connect();
				in_flight.add_fn(|| panic!("pending teardown boom"));
				*captured_handle_cb.lock().unwrap() = Some(in_flight);
			}
		},
		|_| {},
		|| {},
	));

	let mut connectable_for_panic = connectable.clone();
	let panic_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
		let _ = connectable_for_panic.connect();
	}));

	assert!(panic_result.is_err());
	assert!(!connectable.is_connected());
	assert!(
		captured_handle
			.lock()
			.unwrap()
			.as_ref()
			.is_some_and(|handle| handle.is_closed()),
		"pending handle must be closed after panic unwind during activate"
	);

	let mut second_handle = connectable.connect();
	assert!(connectable.is_connected());
	assert!(!second_handle.is_closed());
	assert_eq!(*received.lock().unwrap(), vec![1, 1]);
	second_handle.unsubscribe();
	assert!(!connectable.is_connected());
}
