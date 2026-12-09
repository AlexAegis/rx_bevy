use std::{
	sync::{Arc, Barrier, Mutex, mpsc},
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

#[test]
fn should_not_deadlock_throttle_time_when_destination_mutex_is_held_across_scheduler_tick() {
	fn assert_no_deadlock<F>(label: &'static str, op: F)
	where
		F: Fn(&mut PublishSubject<usize, &'static str>, &mut dyn SubscriptionLike)
			+ Send
			+ Sync
			+ 'static,
	{
		let (done_tx, done_rx) = mpsc::channel();
		thread::spawn(move || {
			for _ in 0..16 {
				let mut executor = MockExecutor::default();
				let scheduler = executor.get_scheduler_handle();

				let dest = Arc::new(Mutex::new(MockObserver::<usize, &'static str>::default()));
				let mut source = PublishSubject::<usize, &'static str>::default();
				let mut sub = source
					.clone()
					.throttle_time(
						ThrottleTimeOptions::new(Duration::from_millis(100)),
						scheduler,
					)
					.subscribe(dest.clone());

				source.next(1);

				let barrier = Arc::new(Barrier::new(2));
				let barrier_for_op = barrier.clone();
				let mut source_for_op = source.clone();
				let op_ref = &op;

				thread::scope(|scope| {
					scope.spawn(move || {
						barrier_for_op.wait();
						op_ref(&mut source_for_op, &mut sub);
					});

					let _dest_guard = dest.lock().unwrap();
					barrier.wait();
					for _ in 0..8 {
						thread::yield_now();
					}
					executor.tick(Duration::from_millis(50));
					drop(_dest_guard);
				});
			}

			let _ = done_tx.send(());
		});

		assert!(
			done_rx.recv_timeout(Duration::from_secs(5)).is_ok(),
			"throttle_time {label} deadlocked while destination mutex was held across tick"
		);
	}

	assert_no_deadlock("next", |source, _sub| source.next(2));
	assert_no_deadlock("error", |source, _sub| source.error("boom"));
	assert_no_deadlock("complete", |source, _sub| source.complete());
	assert_no_deadlock("unsubscribe", |_source, sub| sub.unsubscribe());

	let (done_tx, done_rx) = mpsc::channel();
	thread::spawn(move || {
		for _ in 0..32 {
			let mut executor = MockExecutor::default();
			let scheduler = executor.get_scheduler_handle();

			let dest = Arc::new(Mutex::new(MockObserver::<usize, &'static str>::default()));
			let source = PublishSubject::<usize, &'static str>::default();
			let _sub = source
				.clone()
				.throttle_time(
					ThrottleTimeOptions::new(Duration::from_millis(100))
						.with_output(ThrottleOutputBehavior::TrailingOnly),
					scheduler,
				)
				.subscribe(dest.clone());

			let barrier = Arc::new(Barrier::new(2));
			let barrier_for_next = barrier.clone();
			let mut source_for_next = source.clone();
			let sched_handle = executor.get_scheduler_handle();

			thread::scope(|scope| {
				let sched_guard = sched_handle.lock();
				scope.spawn(move || {
					barrier_for_next.wait();
					source_for_next.next(1);
				});

				barrier.wait();
				for _ in 0..64 {
					thread::yield_now();
				}
				let _dest_guard = dest.lock().unwrap();
				drop(sched_guard);
				for _ in 0..16 {
					thread::yield_now();
					executor.tick(Duration::from_millis(1));
				}
				drop(_dest_guard);
			});
		}
		let _ = done_tx.send(());
	});

	assert!(
		done_rx.recv_timeout(Duration::from_secs(5)).is_ok(),
		"throttle_time initial schedule deadlocked while destination mutex was held across tick"
	);
}
