use std::{
	panic::{AssertUnwindSafe, catch_unwind},
	sync::{
		Arc, Barrier, Mutex,
		atomic::{AtomicUsize, Ordering},
	},
	thread,
};

use rx_core::prelude::*;
use rx_core_testing::prelude::*;

#[test]
fn should_deliver_all_notifications_under_two_thread_contention_on_cloned_tap_operator() {
	struct CountingTapObserver {
		count: Arc<AtomicUsize>,
		sum: Arc<AtomicUsize>,
	}

	impl WithPrimaryCategory for CountingTapObserver {
		type PrimaryCategory = PrimaryCategoryObserver;
	}

	impl ObserverInput for CountingTapObserver {
		type In = usize;
		type InError = Never;
	}

	impl RxObserver for CountingTapObserver {
		fn next(&mut self, next: Self::In) {
			self.count.fetch_add(1, Ordering::Relaxed);
			self.sum.fetch_add(next, Ordering::Relaxed);
			thread::yield_now();
		}

		fn error(&mut self, _error: Self::InError) {}

		fn complete(&mut self) {}
	}

	let count = Arc::new(AtomicUsize::new(0));
	let sum = Arc::new(AtomicUsize::new(0));
	let tap_operator = TapOperator::new(CountingTapObserver {
		count: count.clone(),
		sum: sum.clone(),
	});

	let mut subject_1 = PublishSubject::<usize>::default();
	let mut subject_2 = PublishSubject::<usize>::default();

	let dest_1 = MockObserver::<usize>::default();
	let collector_1 = dest_1.get_notification_collector();
	let dest_2 = MockObserver::<usize>::default();
	let collector_2 = dest_2.get_notification_collector();

	let _s1 = subject_1
		.clone()
		.pipe(tap_operator.clone())
		.subscribe(dest_1);
	let _s2 = subject_2.clone().pipe(tap_operator).subscribe(dest_2);

	let start = Arc::new(Barrier::new(2));
	let start_1 = start.clone();
	let start_2 = start.clone();

	thread::scope(|scope| {
		scope.spawn(move || {
			start_1.wait();
			for value in 0..500 {
				subject_1.next(value);
			}
		});

		scope.spawn(move || {
			start_2.wait();
			for value in 500..1000 {
				subject_2.next(value);
			}
		});
	});

	assert_eq!(count.load(Ordering::Relaxed), 1000);
	assert_eq!(sum.load(Ordering::Relaxed), (0..1000).sum::<usize>());
	assert_eq!(collector_1.lock().len(), 500);
	assert_eq!(collector_2.lock().len(), 500);
}

#[test]
fn should_recover_cleanly_after_panicking_tap_observer() {
	struct PanickingTapObserver {
		observed: Arc<Mutex<Vec<usize>>>,
	}

	impl WithPrimaryCategory for PanickingTapObserver {
		type PrimaryCategory = PrimaryCategoryObserver;
	}

	impl ObserverInput for PanickingTapObserver {
		type In = usize;
		type InError = Never;
	}

	impl RxObserver for PanickingTapObserver {
		fn next(&mut self, next: Self::In) {
			assert!(next != 1, "intentional tap panic");
			self.observed.lock_ignore_poison().push(next);
		}

		fn error(&mut self, _error: Self::InError) {}

		fn complete(&mut self) {}
	}

	let observed = Arc::new(Mutex::new(Vec::new()));
	let tap_operator = TapOperator::new(PanickingTapObserver {
		observed: observed.clone(),
	});

	let panic_result = mute_panic(|| {
		let tap_for_panic = tap_operator.clone();
		catch_unwind(AssertUnwindSafe(move || {
			let dest = MockObserver::<usize>::default();
			let _sub = just(1usize).pipe(tap_for_panic).subscribe(dest);
		}))
	});
	assert!(panic_result.is_err());

	let dest_same_thread = MockObserver::<usize>::default();
	let collector_same_thread = dest_same_thread.get_notification_collector();
	let _s2 = just(2usize)
		.pipe(tap_operator.clone())
		.subscribe(dest_same_thread);

	let dest_other_thread = MockObserver::<usize>::default();
	let collector_other_thread = dest_other_thread.get_notification_collector();
	thread::scope(|scope| {
		scope.spawn(move || {
			let _s3 = just(3usize).pipe(tap_operator).subscribe(dest_other_thread);
		});
	});

	assert_eq!(*observed.lock_ignore_poison(), vec![2, 3]);
	collector_same_thread.lock().assert_notifications(
		"tap recovery same thread",
		0,
		[
			SubscriberNotification::Next(2),
			SubscriberNotification::Complete,
		],
		true,
	);
	collector_other_thread.lock().assert_notifications(
		"tap recovery other thread",
		0,
		[
			SubscriberNotification::Next(3),
			SubscriberNotification::Complete,
		],
		true,
	);
}
