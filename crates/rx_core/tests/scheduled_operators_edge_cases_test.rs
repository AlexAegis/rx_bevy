use std::time::Duration;

use rx_core::prelude::*;
use rx_core_operator_debounce_time::DebounceTimeSubscriber;
use rx_core_operator_delay::DelaySubscriber;
use rx_core_operator_take::TakeSubscriber;
use rx_core_scheduler_ticking::SchedulerForTickingExecutor;
use rx_core_testing::prelude::*;

#[test]
fn should_clear_executor_when_fallback_when_silent_closes_via_take_one() {
	let mut executor = MockExecutor::default();
	let scheduler = executor.get_scheduler_handle();

	let destination = MockObserver::<usize>::default();
	let collector = destination.get_notification_collector();

	let source = PublishSubject::<usize>::default();
	let _subscription = source
		.clone()
		.fallback_when_silent(|_, _, index| index + 10, scheduler.clone())
		.take(1)
		.subscribe(destination);

	executor.tick(Duration::from_millis(10));

	assert!(executor.is_empty());
	collector.lock().assert_notifications(
		"fallback_when_silent take(1)",
		0,
		[
			SubscriberNotification::Next(10),
			SubscriberNotification::Complete,
		],
		true,
	);
}

#[test]
fn should_complete_immediately_and_leave_executor_empty_for_empty_and_single_iterator_on_tick() {
	let mut executor = MockExecutor::default();
	let scheduler = executor.get_scheduler_handle();

	let empty_dest = MockObserver::<i32>::default();
	let empty_collector = empty_dest.get_notification_collector();
	let _s1 = (0..0)
		.into_observable_on_every_nth_tick(
			OnTickObservableOptions {
				emit_at_every_nth_tick: 1,
				start_on_subscribe: false,
			},
			scheduler.clone(),
		)
		.subscribe(empty_dest);

	assert!(executor.is_empty());
	empty_collector.lock().assert_notifications(
		"iterator_on_tick empty",
		0,
		[SubscriberNotification::Complete],
		true,
	);

	let single_dest = MockObserver::<i32>::default();
	let single_collector = single_dest.get_notification_collector();
	let _s2 = (0..1)
		.into_observable_on_every_nth_tick(
			OnTickObservableOptions {
				emit_at_every_nth_tick: 1,
				start_on_subscribe: true,
			},
			scheduler.clone(),
		)
		.subscribe(single_dest);

	assert!(executor.is_empty());
	single_collector.lock().assert_notifications(
		"iterator_on_tick single start_on_subscribe",
		0,
		[
			SubscriberNotification::Next(0),
			SubscriberNotification::Complete,
		],
		true,
	);

	executor.tick(Duration::from_millis(1));
	assert!(executor.is_empty());
}

#[test]
fn should_not_emit_from_timer_when_pre_closed_or_downstream_closes_before_fire() {
	let mut executor = MockExecutor::default();
	let scheduler = executor.get_scheduler_handle();

	let pre_closed_dest = MockObserver::<()>::default();
	let pre_closed_collector = pre_closed_dest.get_notification_collector();
	let _s1 = timer(Duration::from_millis(100), scheduler.clone())
		.take(0)
		.subscribe(pre_closed_dest);

	executor.tick(Duration::from_millis(200));
	assert!(executor.is_empty());
	pre_closed_collector.lock().assert_notifications(
		"timer take(0)",
		0,
		[SubscriberNotification::Complete],
		true,
	);

	let early_dest = MockObserver::<()>::default();
	let early_collector = early_dest.get_notification_collector();
	let mut shared_dest = SharedSubscriber::new(early_dest);
	let _s2 = timer(Duration::from_millis(100), scheduler.clone()).subscribe(shared_dest.clone());

	shared_dest.unsubscribe();
	executor.tick(Duration::from_millis(200));
	assert!(executor.is_empty());
	early_collector.lock().assert_notifications(
		"timer closed before fire",
		0,
		[SubscriberNotification::Unsubscribe],
		true,
	);
}

#[test]
fn should_skip_scheduling_on_take_zero_and_cancel_directly_on_complete_and_error_for_adsr() {
	let mut executor = MockExecutor::default();
	let scheduler = executor.get_scheduler_handle();

	let pre_closed_dest = MockObserver::<AdsrSignal, Never>::default();
	let pre_closed_source = PublishSubject::<AdsrTrigger, Never>::default();
	let _pre_closed = pre_closed_source
		.clone()
		.adsr(AdsrOperatorOptions::default(), scheduler.clone())
		.take(0)
		.subscribe(pre_closed_dest);
	assert!(!scheduler.lock().has_actions());

	let complete_dest = MockObserver::<AdsrSignal, Never>::default();
	let mut complete_source = PublishSubject::<AdsrTrigger, Never>::default();
	let _complete_sub = complete_source
		.clone()
		.adsr(AdsrOperatorOptions::default(), scheduler.clone())
		.subscribe(complete_dest);
	executor.tick(Duration::from_millis(0));
	assert!(!scheduler.lock().has_actions());
	assert!(!executor.is_empty());

	complete_source.complete();
	assert!(scheduler.lock().has_actions());
	executor.tick(Duration::from_millis(0));
	assert!(executor.is_empty());

	let error_dest = MockObserver::<AdsrSignal, &'static str>::default();
	let mut error_source = PublishSubject::<AdsrTrigger, &'static str>::default();
	let _error_sub = error_source
		.clone()
		.adsr(AdsrOperatorOptions::default(), scheduler.clone())
		.subscribe(error_dest);
	executor.tick(Duration::from_millis(0));
	assert!(!scheduler.lock().has_actions());
	assert!(!executor.is_empty());

	error_source.error("boom");
	assert!(scheduler.lock().has_actions());
	executor.tick(Duration::from_millis(0));
	assert!(executor.is_empty());
}

#[test]
fn should_emit_reentrant_next_before_complete_in_debounce_time() {
	let mut executor = MockExecutor::default();
	let scheduler = executor.get_scheduler_handle();

	let destination = MockObserver::<usize>::default();
	let collector = destination.get_notification_collector();

	let mut source = PublishSubject::<usize>::default();
	let mut source_for_reentry = source.clone();

	let _subscription = source
		.clone()
		.debounce_time(Duration::from_millis(100), scheduler.clone())
		.tap_next(move |value| {
			if *value == 1 {
				source_for_reentry.next(2);
				source_for_reentry.complete();
			}
		})
		.subscribe(destination);

	source.next(1);
	executor.tick(Duration::from_millis(100));
	executor.tick(Duration::from_millis(100));

	assert!(executor.is_empty());
	collector.lock().assert_notifications(
		"debounce_time reentrant",
		0,
		[
			SubscriberNotification::Next(1),
			SubscriberNotification::Next(2),
			SubscriberNotification::Complete,
		],
		true,
	);
}

#[test]
fn should_ignore_next_after_closed_in_delay_and_debounce_time() {
	let mut executor = MockExecutor::default();
	let scheduler = executor.get_scheduler_handle();

	let delay_dest = MockObserver::<usize>::default();
	let delay_collector = delay_dest.get_notification_collector();
	let mut delay_subscriber = DelaySubscriber::new(
		TakeSubscriber::new(delay_dest, 0),
		Duration::from_millis(50),
		scheduler.clone(),
	);
	assert!(delay_subscriber.is_closed());
	delay_subscriber.next(1);
	executor.tick(Duration::from_millis(0));
	assert!(executor.is_empty());
	executor.tick(Duration::from_millis(100));
	assert!(executor.is_empty());
	delay_collector.lock().assert_notifications(
		"delay direct closed next",
		0,
		[SubscriberNotification::Complete],
		true,
	);

	let debounce_dest = MockObserver::<usize>::default();
	let debounce_collector = debounce_dest.get_notification_collector();
	let mut debounce_subscriber = DebounceTimeSubscriber::new(
		TakeSubscriber::new(debounce_dest, 0),
		Duration::from_millis(50),
		scheduler.clone(),
	);
	assert!(debounce_subscriber.is_closed());
	debounce_subscriber.next(1);
	executor.tick(Duration::from_millis(0));
	assert!(executor.is_empty());
	executor.tick(Duration::from_millis(100));
	assert!(executor.is_empty());
	debounce_collector.lock().assert_notifications(
		"debounce_time direct closed next",
		0,
		[SubscriberNotification::Complete],
		true,
	);
}

#[test]
fn should_handle_reentrant_complete_from_adsr_tap_next() {
	let mut executor = MockExecutor::default();
	let scheduler = executor.get_scheduler_handle();

	let destination = MockObserver::<AdsrSignal, Never>::default();
	let notifications = destination.get_notification_collector();

	let mut source = PublishSubject::<AdsrTrigger, Never>::default();
	let mut source_for_tap = source.clone();

	let subscription = source
		.clone()
		.adsr(
			AdsrOperatorOptions {
				envelope: AdsrEnvelope {
					attack_time: Duration::from_millis(100),
					..Default::default()
				},
				..Default::default()
			},
			scheduler.clone(),
		)
		.tap_next(move |_| {
			source_for_tap.complete();
		})
		.subscribe(destination);

	source.next(AdsrTrigger {
		activated: true,
		envelope_changes: None,
	});
	executor.tick(Duration::from_millis(0));

	assert!(executor.is_empty());
	{
		let locked = notifications.lock();
		assert_eq!(locked.len(), 2);
		assert!(matches!(
			locked.nth_notification(0),
			SubscriberNotification::Next(_)
		));
		assert_eq!(
			locked.nth_notification(1),
			&SubscriberNotification::Complete
		);
		assert!(locked.nothing_happened_after_closed());
	}
	drop(subscription);
}

#[test]
fn should_handle_reentrant_unsubscribe_from_timer_and_iterator_on_tick() {
	let mut executor = MockExecutor::default();
	let scheduler = executor.get_scheduler_handle();

	let timer_dest = MockObserver::<()>::default();
	let timer_collector = timer_dest.get_notification_collector();
	let mut timer_shared_sub = SharedSubscription::default();
	let mut timer_sub_for_tap = timer_shared_sub.clone();
	let timer_sub = timer(Duration::from_millis(50), scheduler.clone())
		.tap_next(move |_| {
			timer_sub_for_tap.unsubscribe();
		})
		.subscribe(timer_dest);
	timer_shared_sub.add(timer_sub);

	executor.tick(Duration::from_millis(50));
	assert!(executor.is_empty());
	timer_collector.lock().assert_notifications(
		"timer reentrant unsubscribe",
		0,
		[
			SubscriberNotification::Next(()),
			SubscriberNotification::Unsubscribe,
		],
		true,
	);
	drop(timer_shared_sub);

	let iter_dest = MockObserver::<i32>::default();
	let iter_collector = iter_dest.get_notification_collector();
	let mut iter_shared_sub = SharedSubscription::default();
	let mut iter_sub_for_tap = iter_shared_sub.clone();
	let iter_sub = (0..1)
		.into_observable_on_every_nth_tick(
			OnTickObservableOptions {
				emit_at_every_nth_tick: 1,
				start_on_subscribe: false,
			},
			scheduler.clone(),
		)
		.tap_next(move |_| {
			iter_sub_for_tap.unsubscribe();
		})
		.subscribe(iter_dest);
	iter_shared_sub.add(iter_sub);

	executor.tick(Duration::from_millis(1));
	assert!(executor.is_empty());
	iter_collector.lock().assert_notifications(
		"iterator_on_tick reentrant unsubscribe",
		0,
		[
			SubscriberNotification::Next(0),
			SubscriberNotification::Unsubscribe,
		],
		true,
	);
	drop(iter_shared_sub);
}
