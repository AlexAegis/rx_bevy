use std::{
	panic::{AssertUnwindSafe, catch_unwind},
	sync::{
		Arc, Mutex,
		atomic::{AtomicBool, AtomicUsize, Ordering},
	},
	time::Duration,
};

use rx_core::prelude::*;
use rx_core_common::Teardown;
use rx_core_testing::prelude::*;

struct CountingSubscriber {
	closed: bool,
	unsubscribes: Arc<AtomicUsize>,
	add_teardown_calls: Arc<AtomicUsize>,
	on_next: Option<Box<dyn FnMut() + Send + Sync>>,
	close_on_next: bool,
}

impl WithPrimaryCategory for CountingSubscriber {
	type PrimaryCategory = PrimaryCategorySubscriber;
}

impl ObserverInput for CountingSubscriber {
	type In = usize;
	type InError = Never;
}

impl RxObserver for CountingSubscriber {
	fn next(&mut self, _next: Self::In) {
		if let Some(on_next) = self.on_next.as_mut() {
			on_next();
		}
		if self.close_on_next {
			self.closed = true;
		}
	}

	fn error(&mut self, _error: Self::InError) {
		self.unsubscribe();
	}

	fn complete(&mut self) {
		self.unsubscribe();
	}
}

impl SubscriptionLike for CountingSubscriber {
	fn is_closed(&self) -> bool {
		self.closed
	}

	fn unsubscribe(&mut self) {
		self.closed = true;
		self.unsubscribes.fetch_add(1, Ordering::Relaxed);
	}
}

impl TeardownCollection for CountingSubscriber {
	fn add_teardown(&mut self, teardown: Teardown) {
		self.add_teardown_calls.fetch_add(1, Ordering::Relaxed);
		if self.closed {
			teardown.execute();
		}
	}
}

impl ObserverUpgradesToSelf for CountingSubscriber {}

struct SyncEmitOpenSubObservable {
	value: usize,
	unsubscribed: Arc<AtomicUsize>,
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
		let counter = self.unsubscribed.clone();
		sub.add_fn(move || {
			counter.fetch_add(1, Ordering::Relaxed);
		});
		dest.next(self.value);
		sub
	}
}

#[test]
fn should_skip_cancelled_or_closed_pending_reentrant_erased_subscribes() {
	let subscribe_attempts = Arc::new(AtomicUsize::new(0));
	let subscribe_attempts_cb = subscribe_attempts.clone();
	let mut erased = deferred_observable(move || {
		let attempt = subscribe_attempts_cb.fetch_add(1, Ordering::Relaxed);
		just(attempt)
	})
	.erase();

	let mut erased_in_cb = erased.clone();
	let cancelled_unsubscribes = Arc::new(AtomicUsize::new(0));
	let cancelled_dest = CountingSubscriber {
		closed: false,
		unsubscribes: cancelled_unsubscribes.clone(),
		add_teardown_calls: Arc::new(AtomicUsize::new(0)),
		on_next: None,
		close_on_next: false,
	};
	let cancelled_dest_slot = Arc::new(Mutex::new(Some(cancelled_dest)));

	let mut pre_closed_dest = MockObserver::<usize>::default();
	let pre_closed_collector = pre_closed_dest.get_notification_collector();
	pre_closed_dest.unsubscribe();
	let pre_closed_dest_slot = Arc::new(Mutex::new(Some(pre_closed_dest)));
	let pre_closed_sub_holder = Arc::new(Mutex::new(None));
	let pre_closed_sub_holder_cb = pre_closed_sub_holder.clone();

	let _outer = erased.subscribe(FnObserver::new(
		move |_| {
			if let Some(dest_1) = cancelled_dest_slot.lock().unwrap().take() {
				let mut pending_sub = erased_in_cb.subscribe(dest_1);
				pending_sub.unsubscribe();
			}
			if let Some(dest_2) = pre_closed_dest_slot.lock().unwrap().take() {
				let pending_sub = erased_in_cb.subscribe(dest_2);
				*pre_closed_sub_holder_cb.lock().unwrap() = Some(pending_sub);
			}
		},
		|_| {},
		|| {},
	));

	assert_eq!(subscribe_attempts.load(Ordering::Relaxed), 1);
	assert_eq!(cancelled_unsubscribes.load(Ordering::Relaxed), 1);
	pre_closed_collector.lock().assert_notifications(
		"erased pending pre-closed destination",
		0,
		[SubscriberNotification::Unsubscribe],
		true,
	);
	drop(pre_closed_sub_holder);
}

#[test]
fn should_attach_open_reentrant_erased_subscription_and_unsubscribe_if_closed_during_subscribe() {
	let mut open_subject = PublishSubject::<usize>::default();
	let open_subject_for_deferred = open_subject.clone();
	let inner_unsub_count = Arc::new(AtomicUsize::new(0));
	let inner_unsub_count_cb = inner_unsub_count.clone();
	let sync_open_unsub_count = Arc::new(AtomicUsize::new(0));
	let sync_open_unsub_count_cb = sync_open_unsub_count.clone();
	let attempts = Arc::new(AtomicUsize::new(0));
	let attempts_cb = attempts.clone();

	let mut erased = deferred_observable(move || {
		let attempt = attempts_cb.fetch_add(1, Ordering::Relaxed);
		match attempt {
			0 => just(0_usize).erase(),
			1 => {
				let counter = inner_unsub_count_cb.clone();
				open_subject_for_deferred
					.clone()
					.finalize(move || {
						counter.fetch_add(1, Ordering::Relaxed);
					})
					.erase()
			}
			_ => SyncEmitOpenSubObservable {
				value: 99,
				unsubscribed: sync_open_unsub_count_cb.clone(),
			}
			.erase(),
		}
	})
	.erase();

	let mut erased_in_cb = erased.clone();
	let open_dest = MockObserver::<usize>::default();
	let open_collector = open_dest.get_notification_collector();
	let open_dest_slot = Arc::new(Mutex::new(Some(open_dest)));
	let open_sub_holder = Arc::new(Mutex::new(None));
	let open_sub_holder_cb = open_sub_holder.clone();

	let closing_dest = MockObserver::<usize>::default();
	let closing_collector = closing_dest.get_notification_collector();
	let closing_dest_slot = Arc::new(Mutex::new(Some(closing_dest)));
	let closing_sub_holder: Arc<Mutex<Option<SubscriptionData>>> = Arc::new(Mutex::new(None));
	let closing_sub_holder_cb = closing_sub_holder.clone();

	let _outer = erased.subscribe(FnObserver::new(
		move |_| {
			if let Some(dest) = open_dest_slot.lock().unwrap().take() {
				let pending_open = erased_in_cb.subscribe(dest);
				*open_sub_holder_cb.lock().unwrap() = Some(pending_open);
			}
			if let Some(dest) = closing_dest_slot.lock().unwrap().take() {
				let holder_for_next = closing_sub_holder_cb.clone();
				let pending_closing = erased_in_cb.subscribe(
					TapNextOperator::new(move |_| {
						if let Some(sub) = holder_for_next.lock().unwrap().as_mut() {
							sub.unsubscribe();
						}
					})
					.operator_subscribe(dest.upgrade()),
				);
				*closing_sub_holder_cb.lock().unwrap() = Some(pending_closing);
			}
		},
		|_| {},
		|| {},
	));

	assert_eq!(attempts.load(Ordering::Relaxed), 3);
	assert_eq!(sync_open_unsub_count.load(Ordering::Relaxed), 1);
	closing_collector.lock().assert_notifications(
		"erased pending closed during subscribe",
		0,
		[
			SubscriberNotification::Next(99),
			SubscriberNotification::Unsubscribe,
		],
		true,
	);

	open_subject.next(42);
	open_sub_holder
		.lock()
		.unwrap()
		.take()
		.unwrap()
		.unsubscribe();
	assert_eq!(inner_unsub_count.load(Ordering::Relaxed), 1);
	open_subject.next(43);
	open_collector.lock().assert_notifications(
		"erased pending open subscription",
		0,
		[
			SubscriberNotification::Next(42),
			SubscriberNotification::Unsubscribe,
		],
		true,
	);
}

#[test]
fn should_execute_deferred_teardown_on_close_and_recover_from_poison_in_shared_subscriber() {
	let deferred_ran = Arc::new(AtomicBool::new(false));
	let deferred_ran_cb = deferred_ran.clone();
	let add_teardown_calls = Arc::new(AtomicUsize::new(0));
	let holder: Arc<Mutex<Option<SharedSubscriber<CountingSubscriber>>>> =
		Arc::new(Mutex::new(None));
	let holder_in_next = holder.clone();

	let mut shared = SharedSubscriber::new(CountingSubscriber {
		closed: false,
		unsubscribes: Arc::new(AtomicUsize::new(0)),
		add_teardown_calls: add_teardown_calls.clone(),
		on_next: Some(Box::new(move || {
			let flag = deferred_ran_cb.clone();
			if let Some(mut shared) = holder_in_next.lock().unwrap().clone() {
				shared.add_fn(move || {
					flag.store(true, Ordering::Relaxed);
				});
			}
		})),
		close_on_next: true,
	});
	*holder.lock().unwrap() = Some(shared.clone());

	shared.next(1);
	assert!(shared.is_closed());
	assert!(deferred_ran.load(Ordering::Relaxed));
	assert_eq!(add_teardown_calls.load(Ordering::Relaxed), 0);

	let inner_unsub_ran = Arc::new(AtomicBool::new(false));
	let inner_unsub_ran_cb = inner_unsub_ran.clone();
	let mut panicking_observer = FnObserver::new(
		move |_: usize| {
			panic!("poison shared subscriber");
		},
		|_: Never| {},
		|| {},
	)
	.upgrade();
	panicking_observer.add_fn(move || {
		inner_unsub_ran_cb.store(true, Ordering::Relaxed);
	});
	let mut poisoned = SharedSubscriber::new(panicking_observer);
	let mut poisoned_for_panic = poisoned.clone();
	let panic_result = mute_panic(|| {
		catch_unwind(AssertUnwindSafe(move || {
			poisoned_for_panic.next(1);
		}))
	});
	assert!(panic_result.is_err());

	let teardown_after_poison = Arc::new(AtomicBool::new(false));
	let teardown_after_poison_cb = teardown_after_poison.clone();
	poisoned.add_fn(move || {
		teardown_after_poison_cb.store(true, Ordering::Relaxed);
	});
	assert!(inner_unsub_ran.load(Ordering::Relaxed));
	assert!(teardown_after_poison.load(Ordering::Relaxed));

	let direct_poison_dest = MockObserver::<usize>::default();
	let direct_poison_collector = direct_poison_dest.get_notification_collector();
	let direct_poison_teardown_ran = Arc::new(AtomicBool::new(false));
	let direct_poison_teardown_ran_cb = direct_poison_teardown_ran.clone();
	let mut direct_poison_shared = SharedSubscriber::new(direct_poison_dest);
	let mut direct_poison_shared_clone = direct_poison_shared.clone();
	let _ = mute_panic(|| {
		catch_unwind(AssertUnwindSafe(move || {
			direct_poison_shared_clone.access_mut(|dest| {
				dest.unsubscribe();
				panic!("poison while inner closed");
			});
		}))
	});
	direct_poison_shared.add_fn(move || {
		direct_poison_teardown_ran_cb.store(true, Ordering::Relaxed);
	});
	assert!(direct_poison_teardown_ran.load(Ordering::Relaxed));
	direct_poison_collector.lock().assert_notifications(
		"shared_subscriber poisoned while already closed",
		0,
		[SubscriberNotification::Unsubscribe],
		true,
	);
}

#[test]
fn should_recover_from_poisoned_source_in_subscribe_on() {
	let mut executor = MockExecutor::default();
	let scheduler = executor.get_scheduler_handle();
	let attempts = Arc::new(AtomicUsize::new(0));
	let attempts_cb = attempts.clone();

	let mut observable = deferred_observable(move || {
		let attempt = attempts_cb.fetch_add(1, Ordering::Relaxed);
		assert!(attempt > 0, "poison subscribe_on source");
		just(42_usize)
	})
	.subscribe_on(scheduler);

	let mut first = observable.subscribe(MockObserver::<usize>::default());
	let panic_result = mute_panic(|| {
		catch_unwind(AssertUnwindSafe(|| {
			executor.tick(Duration::ZERO);
		}))
	});
	assert!(panic_result.is_err());
	first.unsubscribe();

	let destination = MockObserver::<usize>::default();
	let collector = destination.get_notification_collector();
	let _second = observable.subscribe(destination);
	executor.tick(Duration::ZERO);

	assert!(executor.is_empty());
	assert_eq!(attempts.load(Ordering::Relaxed), 2);
	collector.lock().assert_notifications(
		"subscribe_on poisoned recovery",
		0,
		[
			SubscriberNotification::Next(42),
			SubscriberNotification::Complete,
		],
		true,
	);
}
