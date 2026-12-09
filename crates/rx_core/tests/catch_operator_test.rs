use std::sync::{
	Arc, Mutex,
	atomic::{AtomicUsize, Ordering},
};

use rx_core::prelude::*;
use rx_core_operator_catch::internal::CatchSubscriber;
use rx_core_operator_take::TakeSubscriber;
use rx_core_testing::prelude::*;

mod feature {
	use super::*;

	#[test]
	fn should_catch_an_upstream_error() {
		let destination = MockObserver::default();
		let notification_collector = destination.get_notification_collector();

		let mut source = PublishSubject::<_, _>::default();

		let subscription = source
			.clone()
			.catch(move |_error| just(99))
			.subscribe(destination);

		notification_collector.lock().assert_is_empty("catch");

		let error = "error";
		source.next(1);
		source.next(2);
		source.next(3);
		source.error(error);

		notification_collector.lock().assert_notifications(
			"catch",
			0,
			[
				SubscriberNotification::Next(1),
				SubscriberNotification::Next(2),
				SubscriberNotification::Next(3),
				SubscriberNotification::Next(99),
				SubscriberNotification::Complete,
			],
			true,
		);

		assert!(
			subscription.is_closed(),
			"subscription should be closed after completion"
		);
	}

	#[test]
	fn should_unsubscribe_active_fallback_when_next_closes_downstream_and_ignore_next_after_close()
	{
		let destination = MockObserver::<usize, &'static str>::default();
		let notification_collector = destination.get_notification_collector();

		let fallback = PublishSubject::<usize, &'static str>::default();
		let fallback_for_catch = fallback.clone();
		let fallback_torn_down = Arc::new(AtomicUsize::new(0));
		let fallback_torn_down_cb = fallback_torn_down.clone();

		let mut catch_subscriber = CatchSubscriber::new(
			TakeSubscriber::new(destination, 1),
			move |_error: &'static str| {
				fallback_for_catch.clone().finalize(move || {
					fallback_torn_down_cb.fetch_add(1, Ordering::Relaxed);
				})
			},
		);

		catch_subscriber.error("boom");
		assert!(!catch_subscriber.is_closed());
		assert_eq!(fallback_torn_down.load(Ordering::Relaxed), 0);

		catch_subscriber.next(1);
		assert!(catch_subscriber.is_closed());
		assert_eq!(fallback_torn_down.load(Ordering::Relaxed), 1);

		catch_subscriber.next(2);
		drop(catch_subscriber);

		notification_collector.lock().assert_notifications(
			"catch next closes downstream",
			0,
			[
				SubscriberNotification::Next(1),
				SubscriberNotification::Complete,
			],
			true,
		);
	}

	#[test]
	fn should_unsubscribe_open_fallback_when_fallback_closes_downstream_synchronously() {
		struct SyncEmitOpenSubObservable {
			value: usize,
			fallback_torn_down: Arc<AtomicUsize>,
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
				observer: Destination,
			) -> Self::Subscription<Destination::Upgraded>
			where
				Destination:
					'static + UpgradeableObserver<In = Self::Out, InError = Self::OutError>,
			{
				let mut dest = observer.upgrade();
				let mut inner_sub = SharedSubscription::default();
				let counter = self.fallback_torn_down.clone();
				inner_sub.add_fn(move || {
					counter.fetch_add(1, Ordering::Relaxed);
				});
				dest.next(self.value);
				inner_sub
			}
		}

		let destination = MockObserver::<usize, Never>::default();
		let notification_collector = destination.get_notification_collector();

		let mut source = PublishSubject::<usize, &'static str>::default();
		let fallback_torn_down = Arc::new(AtomicUsize::new(0));
		let fallback_torn_down_clone = fallback_torn_down.clone();

		let subscription = source
			.clone()
			.catch(move |_error| SyncEmitOpenSubObservable {
				value: 99,
				fallback_torn_down: fallback_torn_down_clone.clone(),
			})
			.take(1)
			.subscribe(destination);

		source.error("boom");
		assert!(subscription.is_closed());
		assert_eq!(fallback_torn_down.load(Ordering::Relaxed), 1);
		drop(subscription);

		notification_collector.lock().assert_notifications(
			"catch sync close open fallback",
			0,
			[
				SubscriberNotification::Next(99),
				SubscriberNotification::Complete,
			],
			true,
		);
	}

	#[test]
	fn should_unsubscribe_active_fallback_when_unsubscribed_before_completion() {
		let destination = MockObserver::<usize, &'static str>::default();
		let notification_collector = destination.get_notification_collector();

		let mut source = PublishSubject::<usize, &'static str>::default();
		let mut fallback = PublishSubject::<usize, &'static str>::default();
		let fallback_for_catch = fallback.clone();
		let mut fallback_teardown = SharedSubscription::default();
		let tracked_fallback = fallback_teardown.add_tracked_teardown("catch active fallback");

		let mut subscription = source
			.clone()
			.catch(move |_error| {
				fallback_for_catch
					.clone()
					.finalize(move || fallback_teardown.unsubscribe())
			})
			.subscribe(destination);

		source.error("boom");
		fallback.next(10);
		assert!(!subscription.is_closed());

		subscription.unsubscribe();
		tracked_fallback.assert_was_torn_down();
		assert!(subscription.is_closed());

		fallback.next(20);
		notification_collector.lock().assert_notifications(
			"catch active fallback unsubscribe",
			0,
			[
				SubscriberNotification::Next(10),
				SubscriberNotification::Unsubscribe,
			],
			true,
		);
	}
}

mod teardown {
	use super::*;

	#[test]
	fn should_catch_an_upstream_error() {
		let destination = MockObserver::default();
		let notification_collector = destination.get_notification_collector();

		let mut source = PublishSubject::<_, _>::default();

		let mut tracked_subscription = SharedSubscription::default();
		let inner_teardown_tracker = tracked_subscription.add_tracked_teardown("catch - inner");

		let mut subscription = source
			.clone()
			.catch(move |_error| {
				just(99).finalize(move || {
					tracked_subscription.unsubscribe();
				})
			})
			.subscribe(destination);
		let tracked_teardown = subscription.add_tracked_teardown("catch - outer");

		notification_collector.lock().assert_is_empty("catch");

		let error = "error";
		source.next(1);
		source.next(2);
		source.next(3);
		source.error(error);

		notification_collector.lock().assert_notifications(
			"catch",
			0,
			[
				SubscriberNotification::Next(1),
				SubscriberNotification::Next(2),
				SubscriberNotification::Next(3),
				SubscriberNotification::Next(99),
				SubscriberNotification::Complete,
			],
			true,
		);

		tracked_teardown.assert_was_torn_down();
		inner_teardown_tracker.assert_was_torn_down();

		assert!(
			subscription.is_closed(),
			"subscription should be closed after completion"
		);
	}

	#[test]
	fn should_not_emit_unsubscribe_after_fallback_complete_when_teardown_unsubscribes_catch() {
		let mut destination = MockObserver::<usize, &'static str>::default();
		let notification_collector = destination.get_notification_collector();

		let mut shared_sub = SharedSubscription::default();
		let mut shared_sub_for_teardown = shared_sub.clone();
		destination.add_fn(move || {
			shared_sub_for_teardown.unsubscribe();
		});

		let mut fallback = PublishSubject::<usize, &'static str>::default();
		let fallback_for_catch = fallback.clone();
		let catch_sub = Arc::new(Mutex::new(CatchSubscriber::new(
			destination,
			move |_error: &'static str| fallback_for_catch.clone(),
		)));
		let catch_sub_for_teardown = catch_sub.clone();
		shared_sub.add_fn(move || {
			catch_sub_for_teardown.lock().unwrap().unsubscribe();
		});

		catch_sub.lock().unwrap().error("boom");
		fallback.complete();

		assert!(shared_sub.is_closed());
		notification_collector.lock().assert_notifications(
			"catch reentrant teardown unsubscribe on fallback complete",
			0,
			[SubscriberNotification::Complete],
			true,
		);
	}
}

mod compose {
	use super::*;

	#[test]
	fn should_compose() {
		let destination = MockObserver::default();
		let notification_collector = destination.get_notification_collector();

		let mut source = PublishSubject::<_, _>::default();

		let composed = compose_operator::<usize, &'static str>().catch(|_error| just(99));

		let subscription = source.clone().pipe(composed).subscribe(destination);

		notification_collector.lock().assert_is_empty("catch");

		let error = "error";
		source.next(1);
		source.next(2);
		source.next(3);
		source.error(error);

		notification_collector.lock().assert_notifications(
			"catch",
			0,
			[
				SubscriberNotification::Next(1),
				SubscriberNotification::Next(2),
				SubscriberNotification::Next(3),
				SubscriberNotification::Next(99),
				SubscriberNotification::Complete,
			],
			true,
		);

		assert!(
			subscription.is_closed(),
			"subscription should be closed after completion"
		);
	}
}

mod contracts {
	use super::*;

	#[test]
	fn rx_contract_closed_after_error() {
		let mut harness =
			TestHarness::<TestSubject<usize, &'static str>, usize, Never>::new("catch");
		let observable = harness.create_harness_observable().catch(|_error| just(99));
		harness.subscribe_to(observable);
		harness.source().next(1);
		harness.source().error("error");
		harness.assert_terminal_notification(SubscriberNotification::Complete);
	}

	#[test]
	fn rx_contract_closed_after_complete() {
		let mut harness =
			TestHarness::<TestSubject<usize, &'static str>, usize, Never>::new("catch");
		let observable = harness.create_harness_observable().catch(|_error| just(99));
		harness.subscribe_to(observable);
		harness.source().complete();
		harness.assert_terminal_notification(SubscriberNotification::Complete);
	}

	#[test]
	fn rx_contract_closed_after_unsubscribe() {
		let mut harness =
			TestHarness::<TestSubject<usize, &'static str>, usize, Never>::new("catch");
		let observable = harness.create_harness_observable().catch(|_error| just(99));
		harness.subscribe_to(observable);
		harness.get_subscription_mut().unsubscribe();
		harness.assert_terminal_notification(SubscriberNotification::Unsubscribe);
	}
}
