use std::sync::{
	Arc, Mutex,
	atomic::{AtomicBool, AtomicUsize, Ordering},
};

use rx_core::prelude::*;
use rx_core_scheduler_ticking::{Tick, TickingScheduler};
use rx_core_testing::prelude::*;

#[test]
fn publish_subject_subscribe_on_completed_allows_reentrant_is_closed_and_subscribe() {
	let mut subject = PublishSubject::<usize, &'static str>::default();
	subject.complete();

	let saw_closed = Arc::new(AtomicBool::new(false));
	let saw_closed_clone = saw_closed.clone();
	let nested_completed = Arc::new(AtomicBool::new(false));
	let nested_completed_clone = nested_completed.clone();
	let mut subject_in_cb = subject.clone();

	let subscription = subject.subscribe(FnObserver::new(
		|_| {},
		|_| {},
		move || {
			saw_closed_clone.store(subject_in_cb.is_closed(), Ordering::Relaxed);
			let nested_completed_inner = nested_completed_clone.clone();
			let _nested = subject_in_cb.subscribe(FnObserver::new(
				|_| {},
				|_| {},
				move || {
					nested_completed_inner.store(true, Ordering::Relaxed);
				},
			));
		},
	));

	assert!(subscription.is_closed());
	assert!(saw_closed.load(Ordering::Relaxed));
	assert!(nested_completed.load(Ordering::Relaxed));
}

#[test]
fn publish_subject_subscribe_on_errored_allows_reentrant_calls() {
	let mut subject = PublishSubject::<usize, &'static str>::default();
	subject.error("boom");

	let saw_closed = Arc::new(AtomicBool::new(false));
	let saw_closed_clone = saw_closed.clone();
	let nested_error = Arc::new(Mutex::new(None));
	let nested_error_clone = nested_error.clone();
	let mut subject_in_cb = subject.clone();

	let subscription = subject.subscribe(FnObserver::new(
		|_| {},
		move |_err| {
			saw_closed_clone.store(subject_in_cb.is_closed(), Ordering::Relaxed);
			subject_in_cb.next(1);
			let nested_error_inner = nested_error_clone.clone();
			let _nested = subject_in_cb.subscribe(FnObserver::new(
				|_| {},
				move |err| {
					*nested_error_inner.lock().unwrap() = Some(err);
				},
				|| {},
			));
		},
		|| {},
	));

	assert!(subscription.is_closed());
	assert!(saw_closed.load(Ordering::Relaxed));
	assert_eq!(*nested_error.lock().unwrap(), Some("boom"));
}

#[test]
fn shared_subscriber_allows_reentrant_add_teardown_in_next() {
	let teardown_ran = Arc::new(AtomicBool::new(false));
	let teardown_ran_clone = teardown_ran.clone();
	let holder: Arc<Mutex<Option<SharedSubscriber<ErasedSubscriber<usize, Never>>>>> =
		Arc::new(Mutex::new(None));
	let holder_in_next = holder.clone();

	let observer = FnObserver::new(
		move |_value: usize| {
			let teardown_ran_inner = teardown_ran_clone.clone();
			if let Some(mut shared) = holder_in_next.lock().unwrap().clone() {
				shared.add_fn(move || {
					teardown_ran_inner.store(true, Ordering::Relaxed);
				});
			}
		},
		|_: Never| {},
		|| {},
	);

	let mut shared = SharedSubscriber::new(ErasedSubscriber::new(observer.upgrade()));
	*holder.lock().unwrap() = Some(shared.clone());

	shared.next(1);
	assert!(
		!teardown_ran.load(Ordering::Relaxed),
		"teardown deferred during next should wait until unsubscribe"
	);

	shared.unsubscribe();
	assert!(teardown_ran.load(Ordering::Relaxed));
}

#[test]
fn shared_subscription_allows_reentrant_add_teardown_in_unsubscribe() {
	let mut shared = SharedSubscription::default();
	let mut shared_in_teardown = shared.clone();
	let nested_teardown_ran = Arc::new(AtomicBool::new(false));
	let nested_teardown_ran_clone = nested_teardown_ran.clone();
	let ran_immediately = Arc::new(AtomicBool::new(false));
	let ran_immediately_clone = ran_immediately.clone();

	shared.add_fn(move || {
		let nested_teardown_inner = nested_teardown_ran_clone.clone();
		shared_in_teardown.add_fn(move || {
			nested_teardown_inner.store(true, Ordering::Relaxed);
		});
		ran_immediately_clone.store(
			nested_teardown_ran_clone.load(Ordering::Relaxed),
			Ordering::Relaxed,
		);
	});

	shared.unsubscribe();

	assert!(shared.is_closed());
	assert!(nested_teardown_ran.load(Ordering::Relaxed));
	assert!(ran_immediately.load(Ordering::Relaxed));
}

#[test]
fn erased_observable_allows_reentrant_subscribe_on_same_thread() {
	let mut erased = just(5_usize).erase();
	let mut erased_in_cb = erased.clone();
	let observed = Arc::new(Mutex::new(Vec::new()));
	let observed_outer = observed.clone();
	let observed_inner = observed.clone();
	let nested_holder = Arc::new(Mutex::new(None));
	let nested_holder_in_cb = nested_holder.clone();

	let _sub = erased.subscribe(FnObserver::new(
		move |value| {
			observed_outer.lock().unwrap().push(value);
			let observed_inner = observed_inner.clone();
			let nested = erased_in_cb.subscribe(FnObserver::new(
				move |nested_value| {
					observed_inner.lock().unwrap().push(nested_value * 2);
				},
				|_| {},
				|| {},
			));
			*nested_holder_in_cb.lock().unwrap() = Some(nested);
		},
		|_| {},
		|| {},
	));

	assert_eq!(*observed.lock().unwrap(), vec![5, 10]);
	drop(nested_holder);
}

#[test]
fn erased_observable_unwinds_without_deadlocking_when_pending_teardown_resubscribes() {
	let attempts = Arc::new(AtomicUsize::new(0));
	let attempts_clone = attempts.clone();
	let erased = deferred_observable(move || {
		let attempt = attempts_clone.fetch_add(1, Ordering::Relaxed);
		just(attempt).map_never::<&'static str>()
	})
	.erase();

	let mut erased_in_next = erased.clone();
	let erased_in_teardown = erased.clone();
	let reentered_values = Arc::new(Mutex::new(Vec::new()));
	let reentered_values_clone = reentered_values.clone();
	let pending_sub_holder = Arc::new(Mutex::new(None));
	let pending_sub_holder_cb = pending_sub_holder.clone();
	let pending_notifications_holder = Arc::new(Mutex::new(None));
	let pending_notifications_holder_cb = pending_notifications_holder.clone();

	let mut erased_for_panic = erased.clone();
	let panic_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
		let _ = erased_for_panic.subscribe(FnObserver::new(
			move |_value| {
				let mut pending_dest = MockObserver::default();
				*pending_notifications_holder_cb.lock().unwrap() =
					Some(pending_dest.get_notification_collector());
				let mut erased_for_teardown = erased_in_teardown.clone();
				let reentered_inner = reentered_values_clone.clone();
				pending_dest.add_fn(move || {
					let reentered_inner = reentered_inner.clone();
					let _sub = erased_for_teardown.subscribe(FnObserver::new(
						move |v| reentered_inner.lock().unwrap().push(v),
						|_| {},
						|| {},
					));
				});
				let pending_sub = erased_in_next.subscribe(pending_dest);
				*pending_sub_holder_cb.lock().unwrap() = Some(pending_sub);
				panic!("simulated panic with pending erased subscriber");
			},
			|_| {},
			|| {},
		));
	}));

	assert!(panic_result.is_err());
	let pending_notifications = pending_notifications_holder.lock().unwrap().take().unwrap();
	pending_notifications.lock().assert_notifications(
		"erased_observable - pending closed on panic unwind",
		0,
		[SubscriberNotification::Unsubscribe],
		true,
	);
	assert_eq!(*reentered_values.lock().unwrap(), vec![1]);
	drop(pending_sub_holder);
}

type MockBoxedWork =
	Box<dyn ScheduledWork<Tick = Tick, WorkContextProvider = MockContextProvider> + Send + Sync>;

#[derive(Default)]
struct ReenterScheduler {
	cancellation_ids: WorkCancellationIdGenerator,
	invoke_ids: WorkInvokeIdGenerator,
	pending: Vec<(WorkCancellationId, MockBoxedWork)>,
	inline_on_schedule: bool,
	pending_results: usize,
}

impl WithWorkInputOutput for ReenterScheduler {
	type Tick = Tick;
}

impl WithWorkContextProvider for ReenterScheduler {
	type WorkContextProvider = MockContextProvider;
}

impl Scheduler for ReenterScheduler {
	type DelayedWorkFactory =
		<TickingScheduler<MockContextProvider> as Scheduler>::DelayedWorkFactory;
	type RepeatedWorkFactory =
		<TickingScheduler<MockContextProvider> as Scheduler>::RepeatedWorkFactory;
	type ContinuousWorkFactory =
		<TickingScheduler<MockContextProvider> as Scheduler>::ContinuousWorkFactory;
	type ImmediateWorkFactory =
		<TickingScheduler<MockContextProvider> as Scheduler>::ImmediateWorkFactory;
	type InvokedWorkFactory =
		<TickingScheduler<MockContextProvider> as Scheduler>::InvokedWorkFactory;

	fn schedule_work<W>(&mut self, mut work: W, cancellation_id: WorkCancellationId)
	where
		W: 'static
			+ ScheduledWork<Tick = Self::Tick, WorkContextProvider = Self::WorkContextProvider>
			+ Send
			+ Sync,
	{
		work.on_scheduled_hook(Tick::default());
		if self.inline_on_schedule {
			let mut context = MockContext;
			if matches!(
				work.tick(Tick::default(), &mut context),
				WorkResult::Pending
			) {
				self.pending_results += 1;
				self.pending.push((cancellation_id, Box::new(work)));
			}
		} else {
			self.pending.push((cancellation_id, Box::new(work)));
		}
	}

	fn schedule_invoked_work<W>(&mut self, _work: W, _invoke_id: WorkInvokeId)
	where
		W: 'static
			+ ScheduledWork<Tick = Self::Tick, WorkContextProvider = Self::WorkContextProvider>
			+ Send
			+ Sync,
	{
	}

	fn cancel(&mut self, cancellation_id: WorkCancellationId) {
		self.pending.retain(|(id, _)| *id != cancellation_id);
	}

	fn invoke(&mut self, _invoke_id: WorkInvokeId) {}

	fn cancel_invoked(&mut self, _invoke_id: WorkInvokeId) {}

	fn generate_cancellation_id(&mut self) -> WorkCancellationId {
		self.cancellation_ids.get_next()
	}

	fn generate_invoke_id(&mut self) -> WorkInvokeId {
		self.invoke_ids.get_next()
	}
}

fn drain_reenter_scheduler_once(scheduler: &SchedulerHandle<ReenterScheduler>) {
	let items = {
		let mut guard = scheduler.lock();
		guard.inline_on_schedule = true;
		std::mem::take(&mut guard.pending)
	};

	let mut remaining = Vec::new();
	let mut context = MockContext;
	for (id, mut work) in items {
		if matches!(
			work.tick(Tick::default(), &mut context),
			WorkResult::Pending
		) {
			remaining.push((id, work));
		}
	}

	let mut guard = scheduler.lock();
	guard.inline_on_schedule = false;
	guard.pending.extend(remaining);
}

#[test]
fn subscribe_on_allows_reentrant_subscribe_without_deadlock() {
	let scheduler = SchedulerHandle::new(ReenterScheduler::default());

	let mut observable = just(77_usize).subscribe_on(scheduler.clone()).erase();
	let mut observable_in_cb = observable.clone();
	let observed = Arc::new(Mutex::new(Vec::new()));
	let observed_outer = observed.clone();
	let observed_inner = observed.clone();
	let nested_sub_holder = Arc::new(Mutex::new(None));
	let nested_sub_holder_cb = nested_sub_holder.clone();

	let _subscription = observable.subscribe(FnObserver::new(
		move |value| {
			observed_outer.lock().unwrap().push(value);
			let observed_inner = observed_inner.clone();
			let nested = observable_in_cb.subscribe(FnObserver::new(
				move |nested_value| {
					observed_inner.lock().unwrap().push(nested_value * 2);
				},
				|_| {},
				|| {},
			));
			*nested_sub_holder_cb.lock().unwrap() = Some(nested);
		},
		|_| {},
		|| {},
	));

	drain_reenter_scheduler_once(&scheduler);
	assert_eq!(
		scheduler.lock().pending_results,
		1,
		"re-entrant tick while source is locked must hit WouldBlock and return Pending"
	);
	assert_eq!(*observed.lock().unwrap(), vec![77]);

	drain_reenter_scheduler_once(&scheduler);
	assert_eq!(*observed.lock().unwrap(), vec![77, 154]);
	assert!(scheduler.lock().pending.is_empty());
	drop(nested_sub_holder);
}

#[test]
fn shared_subscriber_allows_reentrant_add_teardown_in_unsubscribe() {
	let subscriber_teardown_ran = Arc::new(AtomicBool::new(false));
	let subscriber_teardown_ran_cb = subscriber_teardown_ran.clone();
	let ran_immediately = Arc::new(AtomicBool::new(false));
	let ran_immediately_cb = ran_immediately.clone();
	let mut shared_subscriber = SharedSubscriber::new(MockObserver::<usize>::default());
	let mut shared_subscriber_in_cb = shared_subscriber.clone();
	shared_subscriber.add_fn(move || {
		let ran = subscriber_teardown_ran_cb.clone();
		shared_subscriber_in_cb.add_fn(move || {
			ran.store(true, Ordering::Relaxed);
		});
		ran_immediately_cb.store(
			subscriber_teardown_ran_cb.load(Ordering::Relaxed),
			Ordering::Relaxed,
		);
	});
	shared_subscriber.unsubscribe();
	assert!(shared_subscriber.is_closed());
	assert!(subscriber_teardown_ran.load(Ordering::Relaxed));
	assert!(ran_immediately.load(Ordering::Relaxed));
}
