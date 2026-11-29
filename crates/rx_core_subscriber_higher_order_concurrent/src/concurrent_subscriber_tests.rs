use core::num::NonZero;
use std::sync::{Arc, Mutex};

use rx_core_common::{
	ErasedSubscriber, LockWithPoisonBehavior, Observable, ObservableOutput,
	PrimaryCategoryObservable, RxObserver, SubscriptionData, SubscriptionLike, Teardown,
	TeardownCollection, TeardownCollectionExtension, UpgradeableObserver, WithPrimaryCategory,
};
use rx_core_macro_subscriber_derive::RxSubscriber;

use super::ConcurrentSubscriber;

#[derive(RxSubscriber)]
#[rx_in(usize)]
#[rx_in_error(&'static str)]
struct SinkSubscriber {
	received: Arc<Mutex<Vec<usize>>>,
	completed: Arc<Mutex<bool>>,
	teardown: SubscriptionData,
}

impl SinkSubscriber {
	fn new() -> (Self, Arc<Mutex<Vec<usize>>>, Arc<Mutex<bool>>) {
		let received = Arc::new(Mutex::new(Vec::new()));
		let completed = Arc::new(Mutex::new(false));
		(
			Self {
				received: received.clone(),
				completed: completed.clone(),
				teardown: SubscriptionData::default(),
			},
			received,
			completed,
		)
	}
}

impl RxObserver for SinkSubscriber {
	fn next(&mut self, next: Self::In) {
		if !self.is_closed() {
			self.received.lock_ignore_poison().push(next);
		}
	}

	fn error(&mut self, _error: Self::InError) {
		self.unsubscribe();
	}

	fn complete(&mut self) {
		if !self.is_closed() {
			*self.completed.lock_ignore_poison() = true;
			self.unsubscribe();
		}
	}
}

impl SubscriptionLike for SinkSubscriber {
	fn is_closed(&self) -> bool {
		self.teardown.is_closed()
	}

	fn unsubscribe(&mut self) {
		self.teardown.unsubscribe();
	}
}

impl TeardownCollection for SinkSubscriber {
	fn add_teardown(&mut self, teardown: Teardown) {
		self.teardown.add_teardown(teardown);
	}
}

#[derive(Clone)]
struct ManualAsyncObservable {
	subscriber: Arc<Mutex<Option<ErasedSubscriber<usize, &'static str>>>>,
}

impl ManualAsyncObservable {
	fn new() -> Self {
		Self {
			subscriber: Arc::new(Mutex::new(None)),
		}
	}

	fn emit_and_complete(&self, value: usize) {
		let sub = self.subscriber.lock_ignore_poison().take();
		if let Some(mut sub) = sub {
			sub.next(value);
			sub.complete();
		}
	}
}

enum TestInnerObservable {
	Async(ManualAsyncObservable),
	SyncJust(usize),
}

impl WithPrimaryCategory for TestInnerObservable {
	type PrimaryCategory = PrimaryCategoryObservable;
}

impl ObservableOutput for TestInnerObservable {
	type Out = usize;
	type OutError = &'static str;
}

impl Observable for TestInnerObservable {
	type Subscription<Destination>
		= SubscriptionData
	where
		Destination: 'static + rx_core_common::Subscriber<In = Self::Out, InError = Self::OutError>;

	fn subscribe<Destination>(
		&mut self,
		destination: Destination,
	) -> Self::Subscription<Destination::Upgraded>
	where
		Destination:
			'static + UpgradeableObserver<In = Self::Out, InError = Self::OutError> + Send + Sync,
	{
		match self {
			TestInnerObservable::Async(manual) => {
				let erased = ErasedSubscriber::new(destination.upgrade());
				*manual.subscriber.lock_ignore_poison() = Some(erased);
				let slot = manual.subscriber.clone();
				let mut sub = SubscriptionData::default();
				sub.add_fn(move || {
					if let Some(mut inner) = slot.lock_ignore_poison().take()
						&& !inner.is_closed()
					{
						inner.unsubscribe();
					}
				});
				sub
			}
			TestInnerObservable::SyncJust(value) => {
				let mut dest = destination.upgrade();
				dest.next(*value);
				dest.complete();
				let mut sub = SubscriptionData::default();
				sub.unsubscribe();
				sub
			}
		}
	}
}

#[test]
fn should_empty_inner_subscriptions_slab_after_1000_async_and_1000_sync_inners() {
	let (destination, received, completed) = SinkSubscriber::new();
	let mut subscriber =
		ConcurrentSubscriber::<TestInnerObservable, _>::new(destination, NonZero::<usize>::MIN);

	for i in 0..1000 {
		let manual = ManualAsyncObservable::new();
		subscriber.next(TestInnerObservable::Async(manual.clone()));
		manual.emit_and_complete(i);
	}
	assert!(
		subscriber
			.inner_subscriptions
			.lock_ignore_poison()
			.slab
			.is_empty(),
		"slab must have zero retained entries after 1000 completed async inners"
	);

	for i in 1000..2000 {
		subscriber.next(TestInnerObservable::SyncJust(i));
	}
	assert!(
		subscriber
			.inner_subscriptions
			.lock_ignore_poison()
			.slab
			.is_empty(),
		"slab must have zero retained entries after 1000 synchronous inners"
	);

	subscriber.complete();
	assert!(subscriber.is_closed());
	assert!(*completed.lock_ignore_poison());
	assert_eq!(received.lock_ignore_poison().len(), 2000);
}
