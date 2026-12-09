use std::sync::{
	Arc, Mutex,
	atomic::{AtomicUsize, Ordering},
};

use rx_core::prelude::*;
use rx_core_testing::prelude::*;

#[test]
fn should_execute_once_when_max_retries_is_zero() {
	let destination = MockObserver::<usize, usize>::default();
	let notifications = destination.get_notification_collector();
	let attempts = Arc::new(AtomicUsize::new(0));
	let attempts_clone = attempts.clone();

	let mut retried = deferred_observable(move || {
		let attempt = attempts_clone.fetch_add(1, Ordering::Relaxed);
		throw(attempt).map_never()
	})
	.retry(0);

	let subscription = retried.subscribe(destination);

	assert_eq!(attempts.load(Ordering::Relaxed), 1);
	assert!(subscription.is_closed());
	notifications.lock().assert_notifications(
		"retry(0)",
		0,
		[SubscriberNotification::Error(0)],
		true,
	);
}

#[test]
fn should_execute_initial_plus_max_retries_and_forward_final_sync_error() {
	let destination = MockObserver::<usize, usize>::default();
	let notifications = destination.get_notification_collector();
	let attempts = Arc::new(AtomicUsize::new(0));
	let attempts_clone = attempts.clone();

	let mut retried = deferred_observable(move || {
		let attempt = attempts_clone.fetch_add(1, Ordering::Relaxed);
		throw(attempt).map_never()
	})
	.retry(2);

	let subscription = retried.subscribe(destination);

	assert_eq!(attempts.load(Ordering::Relaxed), 3);
	assert!(subscription.is_closed());
	notifications.lock().assert_notifications(
		"retry(2) - sync distinct errors",
		0,
		[SubscriberNotification::Error(2)],
		true,
	);
}

#[test]
fn should_forward_final_retry_error_after_async_initial_error() {
	let destination = MockObserver::<usize, &'static str>::default();
	let notifications = destination.get_notification_collector();
	let mut first_subject = PublishSubject::<usize, &'static str>::default();
	let first_subject_clone = first_subject.clone();
	let attempts = Arc::new(AtomicUsize::new(0));
	let attempts_clone = attempts.clone();

	let mut retried = deferred_observable(move || {
		let attempt = attempts_clone.fetch_add(1, Ordering::Relaxed);
		match attempt {
			0 => first_subject_clone.clone().erase(),
			1 => throw("err-retry-1").map_never().erase(),
			2 => throw("err-retry-2").map_never().erase(),
			_ => throw("err-unexpected").map_never().erase(),
		}
	})
	.retry(2);

	let subscription = retried.subscribe(destination);
	first_subject.next(10);
	first_subject.error("err-initial");

	assert_eq!(attempts.load(Ordering::Relaxed), 3);
	assert!(subscription.is_closed());
	notifications.lock().assert_notifications(
		"retry(2) - async then sync distinct errors",
		0,
		[
			SubscriberNotification::Next(10),
			SubscriberNotification::Error("err-retry-2"),
		],
		true,
	);
}

#[test]
fn should_allow_reentrant_subscribe_without_panicking_or_deadlocking() {
	let mut retried = just(7_usize).map_never::<&'static str>().retry(1);
	let mut retried_clone = retried.clone();
	let observed = Arc::new(Mutex::new(Vec::new()));
	let observed_outer = observed.clone();
	let observed_inner = observed.clone();

	let _sub = retried.subscribe(FnObserver::new(
		move |value| {
			observed_outer.lock().unwrap().push(value);
			let observed_inner = observed_inner.clone();
			let _nested_sub = retried_clone.subscribe(FnObserver::new(
				move |nested_value| {
					observed_inner.lock().unwrap().push(nested_value * 10);
				},
				|_| {},
				|| {},
			));
		},
		|_| {},
		|| {},
	));

	assert_eq!(*observed.lock().unwrap(), vec![7, 70]);
}

#[test]
fn should_recover_source_after_panic_during_subscribe() {
	let attempts = Arc::new(AtomicUsize::new(0));
	let attempts_clone = attempts.clone();

	let mut retried = deferred_observable(move || {
		let attempt = attempts_clone.fetch_add(1, Ordering::Relaxed);
		if attempt == 0 {
			panic!("simulated subscribe panic");
		}
		just(42_usize).map_never::<&'static str>()
	})
	.retry(1);

	let mut retried_for_panic = retried.clone();
	let panic_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
		let _ = retried_for_panic.subscribe(MockObserver::<usize, &'static str>::default());
	}));
	assert!(panic_result.is_err());

	let destination = MockObserver::<usize, &'static str>::default();
	let notifications = destination.get_notification_collector();
	let subscription = retried.subscribe(destination);

	assert!(subscription.is_closed());
	notifications.lock().assert_notifications(
		"retry - post-panic recovery",
		0,
		[
			SubscriberNotification::Next(42),
			SubscriberNotification::Complete,
		],
		true,
	);
}

#[test]
fn should_stop_sync_retry_attempt_when_outer_subscription_unsubscribes_in_next() {
	let destination = MockObserver::<usize, &'static str>::default();
	let notifications = destination.get_notification_collector();
	let mut first_subject = PublishSubject::<usize, &'static str>::default();
	let first_subject_clone = first_subject.clone();
	let attempts = Arc::new(AtomicUsize::new(0));
	let attempts_clone = attempts.clone();

	let retried = deferred_observable(move || {
		let attempt = attempts_clone.fetch_add(1, Ordering::Relaxed);
		if attempt == 0 {
			first_subject_clone.clone().erase()
		} else {
			(1_usize..=3).into_observable().map_never().erase()
		}
	})
	.retry(1);

	let sub_holder: Arc<Mutex<Option<SharedSubscription>>> = Arc::new(Mutex::new(None));
	let sub_holder_in_next = sub_holder.clone();

	let subscription = retried
		.tap_next(move |value| {
			if *value == 1
				&& let Some(mut sub) = sub_holder_in_next.lock().unwrap().take()
			{
				sub.unsubscribe();
			}
		})
		.subscribe(destination);

	*sub_holder.lock().unwrap() = Some(subscription.clone());

	first_subject.error("e0");

	assert!(subscription.is_closed());
	assert_eq!(attempts.load(Ordering::Relaxed), 2);
	notifications.lock().assert_notifications(
		"retry - outer unsubscribe during sync retry",
		0,
		[
			SubscriberNotification::Next(1),
			SubscriberNotification::Unsubscribe,
		],
		true,
	);
}

#[test]
fn should_unwind_without_deadlocking_when_pending_retry_teardown_resubscribes() {
	let attempts = Arc::new(AtomicUsize::new(0));
	let attempts_clone = attempts.clone();
	let retried = deferred_observable(move || {
		let attempt = attempts_clone.fetch_add(1, Ordering::Relaxed);
		just(attempt).map_never::<&'static str>()
	})
	.retry(1);

	let mut retried_in_next = retried.clone();
	let retried_in_teardown = retried.clone();
	let reentered_values = Arc::new(Mutex::new(Vec::new()));
	let reentered_values_clone = reentered_values.clone();
	let pending_sub_holder: Arc<Mutex<Option<SharedSubscription>>> = Arc::new(Mutex::new(None));
	let pending_sub_holder_cb = pending_sub_holder.clone();

	let mut retried_for_panic = retried.clone();
	let panic_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
		let _ = retried_for_panic.subscribe(FnObserver::new(
			move |_val| {
				let mut pending_sub = retried_in_next.subscribe(MockObserver::default());
				let mut retried_for_teardown = retried_in_teardown.clone();
				let reentered_inner = reentered_values_clone.clone();
				pending_sub.add_fn(move || {
					let reentered_inner = reentered_inner.clone();
					let _sub = retried_for_teardown.subscribe(FnObserver::new(
						move |v| reentered_inner.lock().unwrap().push(v),
						|_| {},
						|| {},
					));
				});
				*pending_sub_holder_cb.lock().unwrap() = Some(pending_sub);
				panic!("simulated panic with pending retry subscriber");
			},
			|_| {},
			|| {},
		));
	}));

	assert!(panic_result.is_err());
	assert!(
		pending_sub_holder
			.lock()
			.unwrap()
			.as_ref()
			.is_some_and(|sub| sub.is_closed()),
		"pending retry subscription must be closed on panic unwind"
	);
	assert_eq!(*reentered_values.lock().unwrap(), vec![1]);
}

#[test]
fn should_skip_source_when_destination_is_already_closed_or_pending_retry_is_cancelled() {
	let pre_closed_attempts = Arc::new(AtomicUsize::new(0));
	let pre_closed_attempts_cb = pre_closed_attempts.clone();
	let pre_closed_dest = MockObserver::<usize, &'static str>::default();
	let pre_closed_collector = pre_closed_dest.get_notification_collector();

	let pre_closed_sub = deferred_observable(move || {
		pre_closed_attempts_cb.fetch_add(1, Ordering::Relaxed);
		throw("boom").map_never()
	})
	.retry(2)
	.take(0)
	.subscribe(pre_closed_dest);

	assert!(pre_closed_sub.is_closed());
	assert_eq!(pre_closed_attempts.load(Ordering::Relaxed), 0);
	pre_closed_collector.lock().assert_notifications(
		"retry - pre-closed destination",
		0,
		[SubscriberNotification::Complete],
		true,
	);

	let reentrant_attempts = Arc::new(AtomicUsize::new(0));
	let reentrant_attempts_cb = reentrant_attempts.clone();
	let mut retried = deferred_observable(move || {
		let attempt = reentrant_attempts_cb.fetch_add(1, Ordering::Relaxed);
		just(attempt).map_never::<&'static str>()
	})
	.retry(1);

	let mut retried_in_cb = retried.clone();
	let pending_dest = MockObserver::<usize, &'static str>::default();
	let pending_collector = pending_dest.get_notification_collector();
	let pending_dest_slot = Arc::new(Mutex::new(Some(pending_dest)));

	let _outer = retried.subscribe(FnObserver::new(
		move |_| {
			if let Some(dest) = pending_dest_slot.lock().unwrap().take() {
				let mut pending_sub = retried_in_cb.subscribe(dest);
				pending_sub.unsubscribe();
			}
		},
		|_| {},
		|| {},
	));

	assert_eq!(reentrant_attempts.load(Ordering::Relaxed), 1);
	pending_collector.lock().assert_notifications(
		"retry - cancelled pending reentrant subscribe",
		0,
		[SubscriberNotification::Unsubscribe],
		true,
	);
}

#[test]
fn should_ignore_stale_signals_and_skip_retry_after_downstream_closes_during_next() {
	let attempts = Arc::new(AtomicUsize::new(0));
	let attempts_cb = attempts.clone();
	let destination = MockObserver::<usize, &'static str>::default();
	let notifications = destination.get_notification_collector();

	let subscription = CreateObservable::new(
		move |dest: &mut dyn Subscriber<In = usize, InError = &'static str>| {
			attempts_cb.fetch_add(1, Ordering::Relaxed);
			dest.next(1);
			dest.next(2);
			dest.error("stale boom");
			dest.complete();
		},
	)
	.retry(2)
	.take(1)
	.subscribe(destination);

	assert!(subscription.is_closed());
	assert_eq!(attempts.load(Ordering::Relaxed), 1);
	notifications.lock().assert_notifications(
		"retry - stale signals after take(1) close",
		0,
		[
			SubscriberNotification::Next(1),
			SubscriberNotification::Complete,
		],
		true,
	);
}
