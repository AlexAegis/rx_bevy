use std::{
	sync::{Arc, Mutex, TryLockError},
	time::Duration,
};

use core::marker::PhantomData;

use rx_core_common::{
	Observable, PhantomInvariant, ScheduledWork, Scheduler, SchedulerHandle, SharedSubscriber,
	SharedSubscription, Subscriber, SubscriptionLike, Teardown, TeardownCollectionExtension,
	WithWorkContextProvider, WithWorkInputOutput, WorkContextProvider, WorkResult, WorkTick,
};
use rx_core_macro_subscription_derive::RxSubscription;

struct SubscribeOnWork<Destination, Source, S>
where
	Destination: 'static + Subscriber,
	Source:
		'static + Observable<Out = Destination::In, OutError = Destination::InError> + Send + Sync,
	S: 'static + Scheduler,
{
	destination: SharedSubscriber<Destination>,
	upstream_subscription: SharedSubscription,
	source: Arc<Mutex<Source>>,
	delay: Duration,
	scheduled_at: Option<Duration>,
	_scheduler: PhantomInvariant<S>,
}

impl<Destination, Source, S> WithWorkInputOutput for SubscribeOnWork<Destination, Source, S>
where
	Destination: 'static + Subscriber,
	Source:
		'static + Observable<Out = Destination::In, OutError = Destination::InError> + Send + Sync,
	S: 'static + Scheduler,
{
	type Tick = S::Tick;
}

impl<Destination, Source, S> WithWorkContextProvider for SubscribeOnWork<Destination, Source, S>
where
	Destination: 'static + Subscriber,
	Source:
		'static + Observable<Out = Destination::In, OutError = Destination::InError> + Send + Sync,
	S: 'static + Scheduler,
{
	type WorkContextProvider = S::WorkContextProvider;
}

impl<Destination, Source, S> ScheduledWork for SubscribeOnWork<Destination, Source, S>
where
	Destination: 'static + Subscriber,
	Source:
		'static + Observable<Out = Destination::In, OutError = Destination::InError> + Send + Sync,
	S: 'static + Scheduler + Send + Sync,
{
	fn on_scheduled_hook(&mut self, tick_input: Self::Tick) {
		self.scheduled_at = Some(tick_input.now());
	}

	fn tick(
		&mut self,
		tick: Self::Tick,
		_context: &mut <Self::WorkContextProvider as WorkContextProvider>::Item<'_>,
	) -> WorkResult {
		if self.destination.is_closed() {
			return WorkResult::Done;
		}

		let scheduled_at = *self.scheduled_at.get_or_insert_with(|| tick.now());
		if tick.now().saturating_sub(scheduled_at) < self.delay {
			return WorkResult::Pending;
		}

		let subscription = match self.source.try_lock() {
			Ok(mut source) => source.subscribe(self.destination.clone()),
			Err(TryLockError::Poisoned(poison_error)) => poison_error
				.into_inner()
				.subscribe(self.destination.clone()),
			Err(TryLockError::WouldBlock) => return WorkResult::Pending,
		};

		if self.destination.is_closed() {
			let mut subscription = subscription;
			subscription.unsubscribe();
			return WorkResult::Done;
		}

		self.upstream_subscription.add(subscription);
		WorkResult::Done
	}
}

#[derive(RxSubscription)]
#[rx_delegate_teardown_collection]
#[rx_delegate_subscription_like_to_destination]
pub struct SubscribeOnSubscription<Destination, Source>
where
	Destination: 'static + Subscriber,
	Source:
		'static + Observable<Out = Destination::In, OutError = Destination::InError> + Send + Sync,
{
	#[destination]
	destination: SharedSubscriber<Destination>,
	_phantom_source: PhantomData<Source>,
}

impl<Destination, Source> SubscribeOnSubscription<Destination, Source>
where
	Destination: 'static + Subscriber,
	Source:
		'static + Observable<Out = Destination::In, OutError = Destination::InError> + Send + Sync,
{
	pub fn new<S: 'static + Scheduler + Send + Sync>(
		destination: Destination,
		source: Arc<Mutex<Source>>,
		delay: Duration,
		scheduler: SchedulerHandle<S>,
	) -> Self {
		let mut destination = SharedSubscriber::new(destination);
		let mut upstream_subscription = SharedSubscription::default();

		let cancellation_id = {
			let mut scheduler = scheduler.lock();
			let cancellation_id = scheduler.generate_cancellation_id();

			scheduler.schedule_work(
				SubscribeOnWork::<Destination, Source, S> {
					destination: destination.clone(),
					upstream_subscription: upstream_subscription.clone(),
					source,
					delay,
					scheduled_at: None,
					_scheduler: PhantomData,
				},
				cancellation_id,
			);

			cancellation_id
		};

		upstream_subscription.add(Teardown::new_work_cancellation(cancellation_id, scheduler));
		destination.add(upstream_subscription.clone());

		Self {
			destination,
			_phantom_source: PhantomData,
		}
	}
}
