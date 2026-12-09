use std::sync::{
	Arc, Mutex,
	atomic::{AtomicBool, AtomicUsize, Ordering},
};

use rx_core::prelude::*;
use rx_core_common::Teardown;
use rx_core_testing::prelude::*;

struct TrackingSubscription {
	closed: Arc<AtomicBool>,
	add_teardown_calls: Arc<AtomicUsize>,
	dropped: Arc<AtomicBool>,
}

impl WithPrimaryCategory for TrackingSubscription {
	type PrimaryCategory = PrimaryCategorySubscription;
}

impl SubscriptionLike for TrackingSubscription {
	fn is_closed(&self) -> bool {
		self.closed.load(Ordering::Acquire)
	}

	fn unsubscribe(&mut self) {
		self.closed.store(true, Ordering::Release);
	}
}

impl TeardownCollection for TrackingSubscription {
	fn add_teardown(&mut self, teardown: Teardown) {
		self.add_teardown_calls.fetch_add(1, Ordering::Relaxed);
		if self.is_closed() {
			teardown.execute();
		}
	}
}

impl Drop for TrackingSubscription {
	fn drop(&mut self) {
		self.dropped.store(true, Ordering::Release);
	}
}

struct SyncEmitOpenSubObservable {
	value: usize,
	sub_unsubscribed: Arc<AtomicUsize>,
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
		destination: Destination,
	) -> Self::Subscription<Destination::Upgraded>
	where
		Destination:
			'static + UpgradeableObserver<In = Self::Out, InError = Self::OutError> + Send + Sync,
	{
		let mut dest = destination.upgrade();
		let mut sub = SharedSubscription::default();
		let counter = self.sub_unsubscribed.clone();
		sub.add_fn(move || {
			counter.fetch_add(1, Ordering::Relaxed);
		});
		dest.next(self.value);
		sub
	}
}

#[test]
fn should_attach_pending_teardowns_on_activate_and_handle_closed_handle_operations() {
	let sub_unsubscribed = Arc::new(AtomicUsize::new(0));
	let mut connectable = ConnectableObservable::new(
		SyncEmitOpenSubObservable {
			value: 1,
			sub_unsubscribed: sub_unsubscribed.clone(),
		},
		ConnectableOptions::<ProvideWithDefault<PublishSubject<usize, Never>>>::default(),
	);

	let mut connectable_in_next = connectable.clone();
	let pending_teardown_runs = Arc::new(AtomicUsize::new(0));
	let pending_teardown_runs_cb = pending_teardown_runs.clone();

	let _sub = connectable.subscribe(FnObserver::new(
		move |_| {
			let mut pending = connectable_in_next.connect();
			let counter = pending_teardown_runs_cb.clone();
			pending.add_fn(move || {
				counter.fetch_add(1, Ordering::Relaxed);
			});
		},
		|_| {},
		|| {},
	));

	let mut handle = connectable.connect();
	assert!(!handle.is_closed());
	assert_eq!(pending_teardown_runs.load(Ordering::Relaxed), 0);

	handle.unsubscribe();
	assert!(handle.is_closed());
	assert_eq!(pending_teardown_runs.load(Ordering::Relaxed), 1);
	assert_eq!(sub_unsubscribed.load(Ordering::Relaxed), 1);

	handle.unsubscribe();
	assert_eq!(pending_teardown_runs.load(Ordering::Relaxed), 1);

	let late_teardown_runs = Arc::new(AtomicUsize::new(0));
	let late_teardown_runs_cb = late_teardown_runs.clone();
	handle.add_fn(move || {
		late_teardown_runs_cb.fetch_add(1, Ordering::Relaxed);
	});
	assert_eq!(late_teardown_runs.load(Ordering::Relaxed), 1);
}

#[test]
fn should_execute_pending_teardowns_when_sync_source_completes_or_unsubscribes_while_pending() {
	let sync_teardown_runs = Arc::new(AtomicUsize::new(0));
	let sync_teardown_runs_cb = sync_teardown_runs.clone();
	let sync_closed_during_teardown = Arc::new(AtomicBool::new(false));
	let sync_closed_during_teardown_cb = sync_closed_during_teardown.clone();
	let mut sync_connectable = ConnectableObservable::new(
		just(1_usize),
		ConnectableOptions::<ProvideWithDefault<PublishSubject<usize, Never>>>::default(),
	);
	let mut sync_connectable_in_next = sync_connectable.clone();

	let _s1 = sync_connectable.subscribe(FnObserver::new(
		move |_| {
			let mut pending = sync_connectable_in_next.connect();
			let pending_in_teardown = pending.clone();
			let counter = sync_teardown_runs_cb.clone();
			let closed_flag = sync_closed_during_teardown_cb.clone();
			pending.add_fn(move || {
				closed_flag.store(pending_in_teardown.is_closed(), Ordering::Relaxed);
				counter.fetch_add(1, Ordering::Relaxed);
			});
		},
		|_| {},
		|| {},
	));

	let sync_handle = sync_connectable.connect();
	assert!(sync_handle.is_closed());
	assert!(sync_closed_during_teardown.load(Ordering::Relaxed));
	assert_eq!(sync_teardown_runs.load(Ordering::Relaxed), 1);

	let open_unsubscribed = Arc::new(AtomicUsize::new(0));
	let pending_unsub_teardown_runs = Arc::new(AtomicUsize::new(0));
	let pending_unsub_teardown_runs_cb = pending_unsub_teardown_runs.clone();
	let mut open_connectable = ConnectableObservable::new(
		SyncEmitOpenSubObservable {
			value: 2,
			sub_unsubscribed: open_unsubscribed.clone(),
		},
		ConnectableOptions::<ProvideWithDefault<PublishSubject<usize, Never>>>::default(),
	);
	let mut open_connectable_in_next = open_connectable.clone();

	let _s2 = open_connectable.subscribe(FnObserver::new(
		move |_| {
			let mut pending = open_connectable_in_next.connect();
			let counter = pending_unsub_teardown_runs_cb.clone();
			pending.add_fn(move || {
				counter.fetch_add(1, Ordering::Relaxed);
			});
			pending.unsubscribe();
			assert_eq!(pending_unsub_teardown_runs_cb.load(Ordering::Relaxed), 1);
		},
		|_| {},
		|| {},
	));

	let open_handle = open_connectable.connect();
	assert!(open_handle.is_closed());
	assert_eq!(pending_unsub_teardown_runs.load(Ordering::Relaxed), 1);
	assert_eq!(open_unsubscribed.load(Ordering::Relaxed), 1);
}

#[test]
fn should_execute_teardown_immediately_when_active_handle_inner_subscription_is_already_closed() {
	let closed = Arc::new(AtomicBool::new(false));
	let add_teardown_calls = Arc::new(AtomicUsize::new(0));
	let dropped = Arc::new(AtomicBool::new(false));
	let mut handle = ConnectionHandle::new(TrackingSubscription {
		closed: closed.clone(),
		add_teardown_calls: add_teardown_calls.clone(),
		dropped: dropped.clone(),
	});
	closed.store(true, Ordering::Release);

	let ran = Arc::new(AtomicBool::new(false));
	let ran_cb = ran.clone();
	handle.add_fn(move || {
		ran_cb.store(true, Ordering::Relaxed);
	});

	assert!(ran.load(Ordering::Relaxed));
	assert!(handle.is_closed());
	assert_eq!(add_teardown_calls.load(Ordering::Relaxed), 0);
	assert!(dropped.load(Ordering::Acquire));
}

#[test]
fn should_skip_cancelled_queued_reconnect_and_return_false_when_disconnecting_idle() {
	let subscribe_count = Arc::new(AtomicUsize::new(0));
	let subscribe_count_cb = subscribe_count.clone();
	let mut connectable = ConnectableObservable::new(
		deferred_observable(move || {
			let run = subscribe_count_cb.fetch_add(1, Ordering::Relaxed);
			just(run + 1)
		}),
		ConnectableOptions::<ProvideWithDefault<PublishSubject<usize, Never>>>::default(),
	);

	let mut connectable_in_next = connectable.clone();
	let cancelled = Arc::new(AtomicBool::new(false));
	let cancelled_cb = cancelled.clone();
	let observed = Arc::new(Mutex::new(Vec::new()));
	let observed_cb = observed.clone();

	let _sub = connectable.subscribe(FnObserver::new(
		move |value| {
			observed_cb.lock().unwrap().push(value);
			if !cancelled_cb.swap(true, Ordering::Relaxed) {
				connectable_in_next.disconnect();
				let mut queued = connectable_in_next.connect();
				queued.unsubscribe();
			}
		},
		|_| {},
		|| {},
	));

	let handle = connectable.connect();
	assert!(handle.is_closed());
	assert_eq!(subscribe_count.load(Ordering::Relaxed), 1);
	assert_eq!(*observed.lock().unwrap(), vec![1]);
	assert!(!connectable.is_connected());
	assert!(!connectable.disconnect());
}

#[test]
fn should_clean_up_open_in_flight_handle_when_source_subscribe_panics() {
	let in_flight_teardown_ran = Arc::new(AtomicBool::new(false));
	let in_flight_teardown_ran_cb = in_flight_teardown_ran.clone();
	let mut sub_panic_connectable = ConnectableObservable::new(
		CreateObservable::new(
			move |dest: &mut dyn Subscriber<In = usize, InError = Never>| {
				dest.next(1);
				panic!("subscribe panic with open in-flight handle");
			},
		),
		ConnectableOptions::<ProvideWithDefault<PublishSubject<usize, Never>>>::default(),
	);
	let mut sub_panic_in_next = sub_panic_connectable.clone();
	let _s3 = sub_panic_connectable.subscribe(FnObserver::new(
		move |_| {
			let mut in_flight = sub_panic_in_next.connect();
			let ran = in_flight_teardown_ran_cb.clone();
			in_flight.add_fn(move || {
				ran.store(true, Ordering::Relaxed);
			});
		},
		|_| {},
		|| {},
	));

	let mut sub_panic_for_call = sub_panic_connectable.clone();
	let res3 = mute_panic(|| {
		std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
			let _ = sub_panic_for_call.connect();
		}))
	});
	assert!(res3.is_err());
	assert!(in_flight_teardown_ran.load(Ordering::Relaxed));
	assert!(!sub_panic_connectable.is_connected());
}
