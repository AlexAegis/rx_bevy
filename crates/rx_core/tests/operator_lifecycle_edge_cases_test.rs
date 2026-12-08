use std::sync::{
	Arc, Mutex,
	atomic::{AtomicUsize, Ordering},
};

use rx_core::prelude::*;
use rx_core_testing::prelude::*;

#[test]
fn should_unsubscribe_inner_on_outer_complete_before_drop_for_with_latest_from() {
	let destination = MockObserver::<(usize, &'static str), &'static str>::default();
	let collector = destination.get_notification_collector();

	let mut source = PublishSubject::<usize, &'static str>::default();
	let inner = PublishSubject::<&'static str, &'static str>::default();

	let mut inner_teardown = SharedSubscription::default();
	let tracked_inner = inner_teardown.add_tracked_teardown("with_latest_from inner");

	let _subscription = source
		.clone()
		.with_latest_from(inner.clone().finalize(move || inner_teardown.unsubscribe()))
		.subscribe(destination);

	source.complete();

	tracked_inner.assert_was_torn_down();
	collector.lock().assert_notifications(
		"with_latest_from complete",
		0,
		[SubscriberNotification::Complete],
		true,
	);
}

#[test]
fn should_unsubscribe_inner_on_outer_error_before_drop_for_with_latest_from() {
	let destination = MockObserver::<(usize, &'static str), &'static str>::default();
	let collector = destination.get_notification_collector();

	let mut source = PublishSubject::<usize, &'static str>::default();
	let inner = PublishSubject::<&'static str, &'static str>::default();

	let mut inner_teardown = SharedSubscription::default();
	let tracked_inner = inner_teardown.add_tracked_teardown("with_latest_from inner");

	let _subscription = source
		.clone()
		.with_latest_from(inner.clone().finalize(move || inner_teardown.unsubscribe()))
		.subscribe(destination);

	source.error("boom");

	tracked_inner.assert_was_torn_down();
	collector.lock().assert_notifications(
		"with_latest_from error",
		0,
		[SubscriberNotification::Error("boom")],
		true,
	);
}

#[test]
fn should_continue_tapping_across_multiple_subscriptions() {
	let tap_observer = MockObserver::<usize>::default();
	let tap_collector = tap_observer.get_notification_collector();

	let mut observable = just(1usize).tap(tap_observer);

	let dest_1 = MockObserver::<usize>::default();
	let collector_1 = dest_1.get_notification_collector();
	let _s1 = observable.subscribe(dest_1);

	let dest_2 = MockObserver::<usize>::default();
	let collector_2 = dest_2.get_notification_collector();
	let _s2 = observable.subscribe(dest_2);

	collector_1.lock().assert_notifications(
		"tap sub 1",
		0,
		[
			SubscriberNotification::Next(1),
			SubscriberNotification::Complete,
		],
		true,
	);
	collector_2.lock().assert_notifications(
		"tap sub 2",
		0,
		[
			SubscriberNotification::Next(1),
			SubscriberNotification::Complete,
		],
		true,
	);
	tap_collector.lock().assert_notifications(
		"tap observer",
		0,
		[
			SubscriberNotification::Next(1),
			SubscriberNotification::Complete,
			SubscriberNotification::Next(1),
			SubscriberNotification::Complete,
		],
		true,
	);
}

#[test]
fn should_emit_only_complete_for_take_zero_on_throw_and_just_and_empty() {
	let throw_dest = MockObserver::<Never, &'static str>::default();
	let throw_collector = throw_dest.get_notification_collector();
	let _s1 = throw("e").take(0).subscribe(throw_dest);
	throw_collector.lock().assert_notifications(
		"throw take(0)",
		0,
		[SubscriberNotification::Complete],
		true,
	);

	let just_dest = MockObserver::<usize>::default();
	let just_collector = just_dest.get_notification_collector();
	let _s2 = just(1usize).take(0).subscribe(just_dest);
	just_collector.lock().assert_notifications(
		"just take(0)",
		0,
		[SubscriberNotification::Complete],
		true,
	);

	let empty_dest = MockObserver::<Never>::default();
	let empty_collector = empty_dest.get_notification_collector();
	let _s3 = empty().take(0).subscribe(empty_dest);
	empty_collector.lock().assert_notifications(
		"empty take(0)",
		0,
		[SubscriberNotification::Complete],
		true,
	);
}

#[test]
fn should_unsubscribe_shared_subscriber_when_subscribing_to_none_option_or_dead_weak() {
	let mock_opt = MockObserver::<usize>::default();
	let opt_collector = mock_opt.get_notification_collector();
	let shared_opt = SharedSubscriber::new(mock_opt);

	let mut none_obs: Option<JustObservable<usize>> = None;
	let sub_opt = none_obs.subscribe(shared_opt.clone());

	assert!(sub_opt.is_closed());
	assert!(shared_opt.is_closed());
	opt_collector.lock().assert_notifications(
		"option none subscribe",
		0,
		[SubscriberNotification::Unsubscribe],
		true,
	);

	let mock_weak = MockObserver::<usize>::default();
	let weak_collector = mock_weak.get_notification_collector();
	let shared_weak = SharedSubscriber::new(mock_weak);

	let strong = Arc::new(Mutex::new(just(1usize)));
	let mut dead_weak = Arc::downgrade(&strong);
	drop(strong);

	let sub_weak = dead_weak.subscribe(shared_weak.clone());

	assert!(sub_weak.is_closed());
	assert!(shared_weak.is_closed());
	weak_collector.lock().assert_notifications(
		"weak none subscribe",
		0,
		[SubscriberNotification::Unsubscribe],
		true,
	);
}

#[test]
fn should_ignore_signals_after_unsubscribe_in_print_observer() {
	struct CountingDebug(Arc<AtomicUsize>);

	impl std::fmt::Debug for CountingDebug {
		fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
			self.0.fetch_add(1, Ordering::Relaxed);
			write!(f, "counting")
		}
	}

	let next_formats = Arc::new(AtomicUsize::new(0));
	let error_formats = Arc::new(AtomicUsize::new(0));

	let mut observer = PrintObserver::<CountingDebug, CountingDebug>::new("guard");
	let teardown_count = Arc::new(AtomicUsize::new(0));
	let teardown_count_clone = teardown_count.clone();
	observer.add_fn(move || {
		teardown_count_clone.fetch_add(1, Ordering::Relaxed);
	});

	observer.unsubscribe();
	assert!(observer.is_closed());
	assert_eq!(teardown_count.load(Ordering::Relaxed), 1);

	observer.next(CountingDebug(next_formats.clone()));
	observer.error(CountingDebug(error_formats.clone()));
	observer.complete();

	assert_eq!(next_formats.load(Ordering::Relaxed), 0);
	assert_eq!(error_formats.load(Ordering::Relaxed), 0);
	assert_eq!(teardown_count.load(Ordering::Relaxed), 1);
}

#[test]
fn should_not_deadlock_on_reentrant_tap_across_cloned_tap_operator() {
	struct ReentrantTapObserver {
		tapped: Arc<Mutex<Vec<usize>>>,
		second_subject: PublishSubject<usize>,
	}

	impl WithPrimaryCategory for ReentrantTapObserver {
		type PrimaryCategory = PrimaryCategoryObserver;
	}

	impl ObserverInput for ReentrantTapObserver {
		type In = usize;
		type InError = Never;
	}

	impl RxObserver for ReentrantTapObserver {
		fn next(&mut self, next: Self::In) {
			self.tapped.lock_ignore_poison().push(next);
			if next == 1 {
				self.second_subject.next(2);
			}
		}

		fn error(&mut self, _error: Self::InError) {}

		fn complete(&mut self) {}
	}

	let tapped = Arc::new(Mutex::new(Vec::new()));
	let mut subject_1 = PublishSubject::<usize>::default();
	let subject_2 = PublishSubject::<usize>::default();

	let tap_operator = TapOperator::new(ReentrantTapObserver {
		tapped: tapped.clone(),
		second_subject: subject_2.clone(),
	});

	let dest_1 = MockObserver::<usize>::default();
	let collector_1 = dest_1.get_notification_collector();
	let dest_2 = MockObserver::<usize>::default();
	let collector_2 = dest_2.get_notification_collector();

	let _s1 = subject_1
		.clone()
		.pipe(tap_operator.clone())
		.subscribe(dest_1);
	let _s2 = subject_2.clone().pipe(tap_operator).subscribe(dest_2);

	subject_1.next(1);

	assert_eq!(*tapped.lock_ignore_poison(), vec![1, 2]);
	collector_1.lock().assert_notifications(
		"reentrant tap stream 1",
		0,
		[SubscriberNotification::Next(1)],
		true,
	);
	collector_2.lock().assert_notifications(
		"reentrant tap stream 2",
		0,
		[SubscriberNotification::Next(2)],
		true,
	);
}

#[test]
fn should_unsubscribe_inner_when_downstream_closes_early_on_next_for_with_latest_from() {
	let destination = MockObserver::<(usize, &'static str), &'static str>::default();
	let collector = destination.get_notification_collector();

	let mut source = PublishSubject::<usize, &'static str>::default();
	let mut inner = PublishSubject::<&'static str, &'static str>::default();

	let mut inner_teardown = SharedSubscription::default();
	let tracked_inner = inner_teardown.add_tracked_teardown("with_latest_from inner take(1)");

	let _subscription = source
		.clone()
		.with_latest_from(inner.clone().finalize(move || inner_teardown.unsubscribe()))
		.take(1)
		.subscribe(destination);

	inner.next("a");
	source.next(1);

	tracked_inner.assert_was_torn_down();
	collector.lock().assert_notifications(
		"with_latest_from take(1)",
		0,
		[
			SubscriberNotification::Next((1, "a")),
			SubscriberNotification::Complete,
		],
		true,
	);
}

#[test]
fn should_not_double_unsubscribe_already_closed_destination_for_none_option_or_dead_weak() {
	let mut mock_opt = MockObserver::<usize>::default();
	let opt_collector = mock_opt.get_notification_collector();
	mock_opt.unsubscribe();

	let mut none_obs: Option<JustObservable<usize>> = None;
	let sub_opt = none_obs.subscribe(mock_opt);

	assert!(sub_opt.is_closed());
	opt_collector.lock().assert_notifications(
		"option none already closed destination",
		0,
		[SubscriberNotification::Unsubscribe],
		true,
	);

	let mut mock_weak = MockObserver::<usize>::default();
	let weak_collector = mock_weak.get_notification_collector();
	mock_weak.unsubscribe();

	let strong = Arc::new(Mutex::new(just(1usize)));
	let mut dead_weak = Arc::downgrade(&strong);
	drop(strong);

	let sub_weak = dead_weak.subscribe(mock_weak);

	assert!(sub_weak.is_closed());
	weak_collector.lock().assert_notifications(
		"weak none already closed destination",
		0,
		[SubscriberNotification::Unsubscribe],
		true,
	);
}
