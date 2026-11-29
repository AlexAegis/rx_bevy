use std::{
	collections::VecDeque,
	marker::PhantomData,
	sync::{Arc, Mutex},
	thread::ThreadId,
};

use crate::{
	ErasedSubscriber, LockWithPoisonBehavior, Observable, PhantomInvariant, SharedSubscription,
	Signal, Subscriber, SubscriptionData, SubscriptionLike, TeardownCollectionExtension,
	UpgradeableObserver,
};
use rx_core_macro_observable_derive::RxObservable;

struct PendingErasedSubscribe<Out, OutError>
where
	Out: Signal,
	OutError: Signal,
{
	destination: ErasedSubscriber<Out, OutError>,
	subscription: SharedSubscription,
}

struct ErasedDispatchState<Out, OutError>
where
	Out: Signal,
	OutError: Signal,
{
	active_thread: Option<ThreadId>,
	pending: VecDeque<PendingErasedSubscribe<Out, OutError>>,
}

impl<Out, OutError> Default for ErasedDispatchState<Out, OutError>
where
	Out: Signal,
	OutError: Signal,
{
	fn default() -> Self {
		Self {
			active_thread: None,
			pending: VecDeque::new(),
		}
	}
}

struct PendingCleanupGuard<Out, OutError>
where
	Out: Signal,
	OutError: Signal,
{
	pending: VecDeque<PendingErasedSubscribe<Out, OutError>>,
}

impl<Out, OutError> Default for PendingCleanupGuard<Out, OutError>
where
	Out: Signal,
	OutError: Signal,
{
	fn default() -> Self {
		Self {
			pending: VecDeque::new(),
		}
	}
}

impl<Out, OutError> Drop for PendingCleanupGuard<Out, OutError>
where
	Out: Signal,
	OutError: Signal,
{
	fn drop(&mut self) {
		for mut item in self.pending.drain(..) {
			if !item.destination.is_closed() {
				item.destination.unsubscribe();
			}
			if !item.subscription.is_closed() {
				item.subscription.unsubscribe();
			}
		}
	}
}

struct ActiveThreadGuard<'a, Out, OutError>
where
	Out: Signal,
	OutError: Signal,
{
	dispatch_state: Arc<Mutex<ErasedDispatchState<Out, OutError>>>,
	pending_cleanup: &'a mut PendingCleanupGuard<Out, OutError>,
}

impl<Out, OutError> Drop for ActiveThreadGuard<'_, Out, OutError>
where
	Out: Signal,
	OutError: Signal,
{
	fn drop(&mut self) {
		let mut state = self.dispatch_state.lock_ignore_poison();
		state.active_thread = None;
		if std::thread::panicking() {
			self.pending_cleanup.pending = std::mem::take(&mut state.pending);
		}
	}
}

#[derive(RxObservable)]
#[_rx_core_common_crate(crate)]
#[rx_out(Out)]
#[rx_out_error(OutError)]
pub struct ErasedObservable<Out, OutError>
where
	Out: Signal,
	OutError: Signal,
{
	subscribe:
		Arc<Mutex<dyn FnMut(ErasedSubscriber<Out, OutError>) -> SubscriptionData + Send + Sync>>,
	dispatch_state: Arc<Mutex<ErasedDispatchState<Out, OutError>>>,
	_phantom_data: PhantomInvariant<(Out, OutError)>,
}

impl<Out, OutError> ErasedObservable<Out, OutError>
where
	Out: 'static + Signal,
	OutError: 'static + Signal,
{
	pub fn new<O>(mut observable: O) -> Self
	where
		O: 'static + Observable<Out = Out, OutError = OutError> + Send + Sync,
	{
		ErasedObservable {
			subscribe: Arc::new(Mutex::new(move |destination| {
				let subscription = observable.subscribe(destination);
				SubscriptionData::new_with_teardown(subscription.into())
			})),
			dispatch_state: Arc::new(Mutex::new(ErasedDispatchState::default())),
			_phantom_data: PhantomData,
		}
	}
}

impl<Out, OutError> Clone for ErasedObservable<Out, OutError>
where
	Out: 'static + Signal,
	OutError: 'static + Signal,
{
	fn clone(&self) -> Self {
		Self {
			subscribe: self.subscribe.clone(),
			dispatch_state: self.dispatch_state.clone(),
			_phantom_data: PhantomData,
		}
	}
}

impl<Out, OutError> Observable for ErasedObservable<Out, OutError>
where
	Out: Signal,
	OutError: Signal,
{
	type Subscription<Destination>
		= SubscriptionData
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
		let current_thread = std::thread::current().id();
		{
			let mut state = self.dispatch_state.lock_ignore_poison();
			if state.active_thread == Some(current_thread) {
				let shared_subscription = SharedSubscription::default();
				state.pending.push_back(PendingErasedSubscribe {
					destination: ErasedSubscriber::new(destination.upgrade()),
					subscription: shared_subscription.clone(),
				});
				return SubscriptionData::new_with_teardown(shared_subscription.into());
			}
		}

		let mut pending_cleanup = PendingCleanupGuard::default();

		let mut subscribe = self
			.subscribe
			.lock()
			.unwrap_or_else(|poison_error| poison_error.into_inner());

		self.dispatch_state.lock_ignore_poison().active_thread = Some(current_thread);
		let _active_guard = ActiveThreadGuard {
			dispatch_state: self.dispatch_state.clone(),
			pending_cleanup: &mut pending_cleanup,
		};

		let subscription = (subscribe)(ErasedSubscriber::new(destination.upgrade()));

		while let Some(pending) = self.dispatch_state.lock_ignore_poison().pending.pop_front() {
			let mut pending_subscription = pending.subscription;
			let mut pending_destination = pending.destination;
			if pending_subscription.is_closed() || pending_destination.is_closed() {
				if !pending_destination.is_closed() {
					pending_destination.unsubscribe();
				}
				if !pending_subscription.is_closed() {
					pending_subscription.unsubscribe();
				}
				continue;
			}

			let mut inner_subscription = (subscribe)(pending_destination);
			if inner_subscription.is_closed() || pending_subscription.is_closed() {
				if !inner_subscription.is_closed() {
					inner_subscription.unsubscribe();
				}
				if !pending_subscription.is_closed() {
					pending_subscription.unsubscribe();
				}
			} else {
				pending_subscription.add(inner_subscription);
			}
		}

		subscription
	}
}
