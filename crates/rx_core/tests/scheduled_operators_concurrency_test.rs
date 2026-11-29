use std::{
	sync::{Arc, Barrier},
	thread,
	time::Duration,
};

use rx_core::prelude::*;
use rx_core_scheduler_ticking::Tick;
use rx_core_testing::prelude::*;

#[test]
fn should_deliver_error_not_unsubscribe_on_reentrant_error_for_delay_and_debounce_time() {
	let mut executor = MockExecutor::default();
	let scheduler = executor.get_scheduler_handle();

	let delay_dest = MockObserver::<usize, &'static str>::default();
	let delay_collector = delay_dest.get_notification_collector();
	let mut delay_source = PublishSubject::<usize, &'static str>::default();
	let mut delay_source_for_tap = delay_source.clone();

	let _s1 = delay_source
		.clone()
		.delay(Duration::from_millis(50), scheduler.clone())
		.tap_next(move |_| {
			delay_source_for_tap.error("boom");
		})
		.subscribe(delay_dest);

	delay_source.next(1);
	executor.tick(Duration::from_millis(50));
	assert!(executor.is_empty());
	delay_collector.lock().assert_notifications(
		"delay reentrant error",
		0,
		[
			SubscriberNotification::Next(1),
			SubscriberNotification::Error("boom"),
		],
		true,
	);

	let debounce_dest = MockObserver::<usize, &'static str>::default();
	let debounce_collector = debounce_dest.get_notification_collector();
	let mut debounce_source = PublishSubject::<usize, &'static str>::default();
	let mut debounce_source_for_tap = debounce_source.clone();

	let _s2 = debounce_source
		.clone()
		.debounce_time(Duration::from_millis(50), scheduler.clone())
		.tap_next(move |_| {
			debounce_source_for_tap.error("boom");
		})
		.subscribe(debounce_dest);

	debounce_source.next(1);
	executor.tick(Duration::from_millis(50));
	assert!(executor.is_empty());
	debounce_collector.lock().assert_notifications(
		"debounce_time reentrant error",
		0,
		[
			SubscriberNotification::Next(1),
			SubscriberNotification::Error("boom"),
		],
		true,
	);
}

#[test]
fn should_deliver_error_not_unsubscribe_under_concurrent_error_for_delay_and_debounce_time() {
	{
		let mut executor = MockExecutor::default();
		let scheduler = executor.get_scheduler_handle();

		let dest = MockObserver::<usize, &'static str>::default();
		let collector = dest.get_notification_collector();
		let mut source = PublishSubject::<usize, &'static str>::default();
		let mut source_for_thread = source.clone();

		let enter_barrier = Arc::new(Barrier::new(2));
		let done_barrier = Arc::new(Barrier::new(2));
		let enter_tap = enter_barrier.clone();
		let done_tap = done_barrier.clone();

		let _sub = source
			.clone()
			.delay(Duration::from_millis(50), scheduler.clone())
			.tap_next(move |_| {
				enter_tap.wait();
				done_tap.wait();
			})
			.subscribe(dest);

		source.next(1);

		thread::scope(|scope| {
			scope.spawn(move || {
				enter_barrier.wait();
				source_for_thread.error("boom");
				done_barrier.wait();
			});

			executor.tick(Duration::from_millis(50));
		});

		executor.tick(Duration::from_millis(0));
		assert!(executor.is_empty());
		collector.lock().assert_notifications(
			"delay concurrent error",
			0,
			[
				SubscriberNotification::Next(1),
				SubscriberNotification::Error("boom"),
			],
			true,
		);
	}

	{
		let mut executor = MockExecutor::default();
		let scheduler = executor.get_scheduler_handle();

		let dest = MockObserver::<usize, &'static str>::default();
		let collector = dest.get_notification_collector();
		let mut source = PublishSubject::<usize, &'static str>::default();
		let mut source_for_thread = source.clone();

		let enter_barrier = Arc::new(Barrier::new(2));
		let done_barrier = Arc::new(Barrier::new(2));
		let enter_tap = enter_barrier.clone();
		let done_tap = done_barrier.clone();

		let _sub = source
			.clone()
			.debounce_time(Duration::from_millis(50), scheduler.clone())
			.tap_next(move |_| {
				enter_tap.wait();
				done_tap.wait();
			})
			.subscribe(dest);

		source.next(1);

		thread::scope(|scope| {
			scope.spawn(move || {
				enter_barrier.wait();
				source_for_thread.error("boom");
				done_barrier.wait();
			});

			executor.tick(Duration::from_millis(50));
		});

		executor.tick(Duration::from_millis(0));
		assert!(executor.is_empty());
		collector.lock().assert_notifications(
			"debounce_time concurrent error",
			0,
			[
				SubscriberNotification::Next(1),
				SubscriberNotification::Error("boom"),
			],
			true,
		);
	}
}

#[test]
fn should_handle_backward_tick_without_underflow_in_adsr() {
	let mut executor = MockExecutor::default();
	let scheduler = executor.get_scheduler_handle();

	let destination = MockObserver::<AdsrSignal, Never>::default();
	let notifications = destination.get_notification_collector();

	let mut source = PublishSubject::<AdsrTrigger, Never>::default();
	let _subscription = source
		.clone()
		.adsr(
			AdsrOperatorOptions {
				envelope: AdsrEnvelope {
					attack_time: Duration::from_millis(100),
					decay_time: Duration::from_millis(100),
					sustain_volume: 0.5,
					release_time: Duration::from_millis(100),
					..Default::default()
				},
				..Default::default()
			},
			scheduler.clone(),
		)
		.subscribe(destination);

	source.next(AdsrTrigger {
		activated: true,
		envelope_changes: None,
	});

	executor.tick_to(Tick::new(Duration::from_secs(10)));
	executor.tick_to(Tick::new(Duration::from_secs(5)));
	executor.tick_to(Tick::new(Duration::from_millis(5050)));

	let locked = notifications.lock();
	let first = *locked.nth_notification_as_next(0);
	let backward = *locked.nth_notification_as_next(1);
	let forward = *locked.nth_notification_as_next(2);
	assert_eq!(first.adsr_envelope_phase, AdsrEnvelopePhase::Attack);
	assert!((first.value - 0.0).abs() < 0.01);
	assert_eq!(backward.adsr_envelope_phase, AdsrEnvelopePhase::Attack);
	assert!((backward.value - 0.0).abs() < 0.01);
	assert_eq!(forward.adsr_envelope_phase, AdsrEnvelopePhase::Attack);
	assert!((forward.value - 0.5).abs() < 0.05);
}
