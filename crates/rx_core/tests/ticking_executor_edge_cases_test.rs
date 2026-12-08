use std::{
	sync::{
		Arc,
		atomic::{AtomicUsize, Ordering},
	},
	time::Duration,
};

use rx_core::prelude::*;
use rx_core_testing::prelude::*;

#[test]
fn should_not_deadlock_when_mid_tick_cancellation_drops_owned_timer_subscription() {
	let mut executor = MockExecutor::default();
	let scheduler = executor.get_scheduler_handle();

	let cancel_id_a = scheduler.lock().generate_cancellation_id();
	let cancel_id_b = scheduler.lock().generate_cancellation_id();

	let scheduler_for_a = scheduler.clone();
	scheduler.lock().schedule_immediate_work(
		move |_, _| {
			scheduler_for_a.lock().cancel(cancel_id_b);
		},
		cancel_id_a,
	);

	let timer_dest = MockObserver::<()>::default();
	let timer_collector = timer_dest.get_notification_collector();
	let owned_timer_subscription =
		timer(Duration::from_millis(1), scheduler.clone()).subscribe(timer_dest);

	let b_ran = Arc::new(AtomicUsize::new(0));
	let b_ran_clone = b_ran.clone();
	scheduler.lock().schedule_immediate_work(
		move |_, _| {
			let _keep_alive = &owned_timer_subscription;
			b_ran_clone.fetch_add(1, Ordering::Relaxed);
		},
		cancel_id_b,
	);

	executor.tick(Duration::from_millis(1));

	assert_eq!(b_ran.load(Ordering::Relaxed), 0);
	assert!(executor.is_empty());
	timer_collector.lock().assert_notifications(
		"cancelled task owned timer",
		0,
		[SubscriberNotification::Unsubscribe],
		true,
	);
}

#[test]
fn should_stop_immediate_repeating_work_after_first_execution_when_done() {
	let mut executor = MockExecutor::default();
	let scheduler = executor.get_scheduler_handle();

	let runs = Arc::new(AtomicUsize::new(0));
	let runs_clone = runs.clone();
	let cancel_id = scheduler.lock().generate_cancellation_id();

	scheduler.lock().schedule_repeated_work(
		move |_, _| {
			runs_clone.fetch_add(1, Ordering::Relaxed);
			WorkResult::Done
		},
		Duration::from_millis(10),
		true,
		5,
		cancel_id,
	);

	executor.tick(Duration::from_millis(50));

	assert_eq!(runs.load(Ordering::Relaxed), 1);
	assert!(executor.is_empty());
}
