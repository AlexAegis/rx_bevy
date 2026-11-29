use std::sync::{
	Arc, Mutex,
	atomic::{AtomicBool, AtomicUsize, Ordering},
};

use rx_core::prelude::*;
use rx_core_testing::prelude::*;

struct UnsubscribeOnSecondClosedCheckSubscription<D> {
	is_closed_checks: AtomicUsize,
	closed: AtomicBool,
	unsubscribed: Arc<AtomicBool>,
	outer_to_unsubscribe: Arc<Mutex<Option<SharedSubscription>>>,
	teardown: SubscriptionData,
	destination: Option<D>,
}

impl<D> WithPrimaryCategory for UnsubscribeOnSecondClosedCheckSubscription<D> {
	type PrimaryCategory = PrimaryCategorySubscription;
}

impl<D> SubscriptionLike for UnsubscribeOnSecondClosedCheckSubscription<D>
where
	D: SubscriptionLike,
{
	fn is_closed(&self) -> bool {
		let check_index = self.is_closed_checks.fetch_add(1, Ordering::AcqRel);
		if check_index == 1
			&& let Some(mut outer) = self.outer_to_unsubscribe.lock().unwrap().take()
		{
			outer.unsubscribe();
		}
		self.closed.load(Ordering::Acquire) || self.teardown.is_closed()
	}

	fn unsubscribe(&mut self) {
		self.closed.store(true, Ordering::Release);
		self.unsubscribed.store(true, Ordering::Release);
		self.teardown.unsubscribe();
		if let Some(mut dest) = self.destination.take() {
			dest.unsubscribe();
		}
	}
}

impl<D> TeardownCollection for UnsubscribeOnSecondClosedCheckSubscription<D> {
	fn add_teardown(&mut self, teardown: Teardown) {
		if self.closed.load(Ordering::Acquire) {
			teardown.execute();
		} else {
			self.teardown.add_teardown(teardown);
		}
	}
}

impl<D> Drop for UnsubscribeOnSecondClosedCheckSubscription<D> {
	fn drop(&mut self) {}
}

enum AttemptSubscription<D>
where
	D: 'static + Subscriber<In = usize, InError = &'static str>,
{
	First(<PublishSubject<usize, &'static str> as Observable>::Subscription<D>),
	Second(UnsubscribeOnSecondClosedCheckSubscription<D>),
}

impl<D> WithPrimaryCategory for AttemptSubscription<D>
where
	D: 'static + Subscriber<In = usize, InError = &'static str>,
{
	type PrimaryCategory = PrimaryCategorySubscription;
}

impl<D> SubscriptionLike for AttemptSubscription<D>
where
	D: 'static + Subscriber<In = usize, InError = &'static str>,
{
	fn is_closed(&self) -> bool {
		match self {
			AttemptSubscription::First(sub) => sub.is_closed(),
			AttemptSubscription::Second(sub) => sub.is_closed(),
		}
	}

	fn unsubscribe(&mut self) {
		match self {
			AttemptSubscription::First(sub) => sub.unsubscribe(),
			AttemptSubscription::Second(sub) => sub.unsubscribe(),
		}
	}
}

impl<D> TeardownCollection for AttemptSubscription<D>
where
	D: 'static + Subscriber<In = usize, InError = &'static str>,
{
	fn add_teardown(&mut self, teardown: Teardown) {
		match self {
			AttemptSubscription::First(sub) => sub.add_teardown(teardown),
			AttemptSubscription::Second(sub) => sub.add_teardown(teardown),
		}
	}
}

impl<D> Drop for AttemptSubscription<D>
where
	D: 'static + Subscriber<In = usize, InError = &'static str>,
{
	fn drop(&mut self) {}
}

struct SwitchOnRetryObservable {
	attempts: Arc<AtomicUsize>,
	first_subject: PublishSubject<usize, &'static str>,
	retry_unsubscribed: Arc<AtomicBool>,
	outer_to_unsubscribe: Arc<Mutex<Option<SharedSubscription>>>,
}

impl WithPrimaryCategory for SwitchOnRetryObservable {
	type PrimaryCategory = PrimaryCategoryObservable;
}

impl ObservableOutput for SwitchOnRetryObservable {
	type Out = usize;
	type OutError = &'static str;
}

impl Observable for SwitchOnRetryObservable {
	type Subscription<Destination>
		= AttemptSubscription<Destination>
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
		let attempt = self.attempts.fetch_add(1, Ordering::Relaxed);
		if attempt == 0 {
			AttemptSubscription::First(self.first_subject.subscribe(destination))
		} else {
			AttemptSubscription::Second(UnsubscribeOnSecondClosedCheckSubscription {
				is_closed_checks: AtomicUsize::new(0),
				closed: AtomicBool::new(false),
				unsubscribed: self.retry_unsubscribed.clone(),
				outer_to_unsubscribe: self.outer_to_unsubscribe.clone(),
				teardown: SubscriptionData::default(),
				destination: Some(destination.upgrade()),
			})
		}
	}
}

#[test]
fn should_unsubscribe_retry_subscription_when_outer_closes_before_slot_registration() {
	let destination = MockObserver::<usize, &'static str>::default();
	let notifications = destination.get_notification_collector();
	let mut first_subject = PublishSubject::<usize, &'static str>::default();
	let retry_unsubscribed = Arc::new(AtomicBool::new(false));
	let outer_holder: Arc<Mutex<Option<SharedSubscription>>> = Arc::new(Mutex::new(None));
	let attempts = Arc::new(AtomicUsize::new(0));

	let mut retried = SwitchOnRetryObservable {
		attempts: attempts.clone(),
		first_subject: first_subject.clone(),
		retry_unsubscribed: retry_unsubscribed.clone(),
		outer_to_unsubscribe: outer_holder.clone(),
	}
	.retry(1);

	let subscription = retried.subscribe(destination);
	*outer_holder.lock().unwrap() = Some(subscription.clone());

	first_subject.error("e0");

	assert_eq!(attempts.load(Ordering::Relaxed), 2);
	assert!(
		outer_holder.lock().unwrap().is_none(),
		"check_index == 1 hook must have fired before slot registration"
	);
	assert!(subscription.is_closed());
	assert!(
		retry_unsubscribed.load(Ordering::Acquire),
		"retry subscription must be unsubscribed even if outer closes before slot registration"
	);
	notifications.lock().assert_notifications(
		"retry - outer closes before last_subscription registration",
		0,
		[SubscriberNotification::Unsubscribe],
		true,
	);
}
