use std::sync::{Arc, Mutex, MutexGuard};

use rx_core_common::{
	LockWithPoisonBehavior, RxObserver, SharedSubscriber, Subscriber, SubscriptionData,
	SubscriptionLike, Teardown, TeardownCollection,
};
use rx_core_macro_subscriber_derive::RxSubscriber;

use crate::{HigherOrderSubscriberState, HigherOrderSubscriberStateConditions};

#[derive(RxSubscriber)]
#[rx_in(Destination::In)]
#[rx_in_error(Destination::InError)]
pub struct HigherOrderInnerSubscriber<State, OnComplete, OnUnsubscribe, Destination>
where
	State: HigherOrderSubscriberStateConditions,
	OnComplete: FnOnce(usize),
	OnUnsubscribe: FnOnce(usize),
	Destination: 'static + Subscriber,
{
	inner_teardown: SubscriptionData,
	key: usize,
	state: Arc<Mutex<HigherOrderSubscriberState<State>>>,
	shared_destination: SharedSubscriber<Destination>,
	completed: bool,
	on_complete: Option<OnComplete>,
	on_unsubscribe: Option<OnUnsubscribe>,
}

impl<State, OnComplete, OnUnsubscribe, Destination>
	HigherOrderInnerSubscriber<State, OnComplete, OnUnsubscribe, Destination>
where
	State: HigherOrderSubscriberStateConditions,
	OnComplete: FnOnce(usize),
	OnUnsubscribe: FnOnce(usize),
	Destination: 'static + Subscriber,
{
	pub fn new(
		key: usize,
		shared_destination: SharedSubscriber<Destination>,
		state: Arc<Mutex<HigherOrderSubscriberState<State>>>,
		on_complete: OnComplete,
		on_unsubscribe: OnUnsubscribe,
	) -> Self {
		Self {
			inner_teardown: SubscriptionData::default(),
			key,
			completed: false,
			shared_destination,
			state,
			on_complete: Some(on_complete),
			on_unsubscribe: Some(on_unsubscribe),
		}
	}

	pub fn get_state_mut(&mut self) -> MutexGuard<'_, HigherOrderSubscriberState<State>> {
		self.state.lock_ignore_poison()
	}
}

impl<State, OnComplete, OnUnsubscribe, Destination> RxObserver
	for HigherOrderInnerSubscriber<State, OnComplete, OnUnsubscribe, Destination>
where
	State: HigherOrderSubscriberStateConditions,
	OnComplete: FnOnce(usize),
	OnUnsubscribe: FnOnce(usize),
	Destination: 'static + Subscriber,
{
	fn next(&mut self, next: Self::In) {
		if !self.is_closed() {
			self.shared_destination.next(next);

			if self.shared_destination.is_closed() {
				self.state
					.lock_ignore_poison()
					.downstream_subscriber_state
					.unsubscribe_if_not_already();
				self.unsubscribe();
			}
		}
	}

	fn error(&mut self, error: Self::InError) {
		if !self.is_closed() {
			let should_forward_error = if self.shared_destination.is_closed() {
				false
			} else {
				let mut state = self.state.lock_ignore_poison();
				if !state.downstream_subscriber_state.is_closed()
					&& !state.upstream_subscriber_state.is_errored()
				{
					state.downstream_error();
					true
				} else {
					false
				}
			};
			if should_forward_error {
				self.shared_destination.error(error);
			}
			self.unsubscribe();
		}
	}

	fn complete(&mut self) {
		if !self.is_closed() {
			self.completed = true;
			if let Some(on_complete) = self.on_complete.take() {
				on_complete(self.key);
			}

			if self
				.state
				.lock_ignore_poison()
				.inner_completed_can_downstream()
			{
				self.shared_destination.complete();
			}

			self.unsubscribe();
		}
	}
}

impl<State, OnComplete, OnUnsubscribe, Destination> TeardownCollection
	for HigherOrderInnerSubscriber<State, OnComplete, OnUnsubscribe, Destination>
where
	State: HigherOrderSubscriberStateConditions,
	OnComplete: FnOnce(usize),
	OnUnsubscribe: FnOnce(usize),
	Destination: 'static + Subscriber,
{
	#[inline]
	fn add_teardown(&mut self, teardown: Teardown) {
		self.inner_teardown.add_teardown(teardown);
	}
}

impl<State, OnComplete, OnUnsubscribe, Destination> SubscriptionLike
	for HigherOrderInnerSubscriber<State, OnComplete, OnUnsubscribe, Destination>
where
	State: HigherOrderSubscriberStateConditions,
	OnComplete: FnOnce(usize),
	OnUnsubscribe: FnOnce(usize),
	Destination: 'static + Subscriber,
{
	#[inline]
	fn is_closed(&self) -> bool {
		self.inner_teardown.is_closed()
	}

	fn unsubscribe(&mut self) {
		if !self.is_closed() {
			self.inner_teardown.unsubscribe();

			let downstream_is_not_yet_unsubscribed = {
				let mut state = self.state.lock_ignore_poison();

				state.inner_unsubscribed_and_downstream_is_not_yet_unsubscribed(self.completed)
			};

			if downstream_is_not_yet_unsubscribed
				&& let Some(on_unsubscribe) = self.on_unsubscribe.take()
			{
				on_unsubscribe(self.key);
			}
		}
	}
}

#[cfg(test)]
mod test {
	use std::sync::{
		Arc, Mutex,
		atomic::{AtomicUsize, Ordering},
	};

	use super::*;

	#[derive(RxSubscriber)]
	#[rx_in(usize)]
	#[rx_in_error(&'static str)]
	struct CountingErrorSubscriber {
		errors: Arc<AtomicUsize>,
		teardown: SubscriptionData,
	}

	impl RxObserver for CountingErrorSubscriber {
		fn next(&mut self, _next: Self::In) {}

		fn error(&mut self, _error: Self::InError) {
			self.errors.fetch_add(1, Ordering::Relaxed);
			self.unsubscribe();
		}

		fn complete(&mut self) {
			self.unsubscribe();
		}
	}

	impl SubscriptionLike for CountingErrorSubscriber {
		fn is_closed(&self) -> bool {
			self.teardown.is_closed()
		}

		fn unsubscribe(&mut self) {
			self.teardown.unsubscribe();
		}
	}

	impl TeardownCollection for CountingErrorSubscriber {
		fn add_teardown(&mut self, teardown: Teardown) {
			self.teardown.add_teardown(teardown);
		}
	}

	#[test]
	fn should_not_forward_error_when_state_already_errored_before_destination_closes() {
		let errors = Arc::new(AtomicUsize::new(0));
		let shared_destination = SharedSubscriber::new(CountingErrorSubscriber {
			errors: errors.clone(),
			teardown: SubscriptionData::default(),
		});
		let state = Arc::new(Mutex::new(HigherOrderSubscriberState::new(())));
		{
			let mut locked = state.lock_ignore_poison();
			locked.non_completed_subscriptions = 1;
			locked.non_unsubscribed_subscriptions = 1;
			locked.downstream_error();
		}

		let mut inner = HigherOrderInnerSubscriber::new(
			0,
			shared_destination.clone(),
			state.clone(),
			|_| {},
			|_| {},
		);

		inner.error("second");

		assert!(inner.is_closed());
		assert!(!shared_destination.is_closed());
		assert_eq!(errors.load(Ordering::Relaxed), 0);

		let errors_upstream = Arc::new(AtomicUsize::new(0));
		let shared_destination_upstream = SharedSubscriber::new(CountingErrorSubscriber {
			errors: errors_upstream.clone(),
			teardown: SubscriptionData::default(),
		});
		let state_upstream = Arc::new(Mutex::new(HigherOrderSubscriberState::new(())));
		{
			let mut locked = state_upstream.lock_ignore_poison();
			locked.non_completed_subscriptions = 1;
			locked.non_unsubscribed_subscriptions = 1;
			locked.upstream_error();
		}

		let mut inner_upstream = HigherOrderInnerSubscriber::new(
			1,
			shared_destination_upstream.clone(),
			state_upstream,
			|_| {},
			|_| {},
		);

		inner_upstream.error("after_upstream");

		assert!(inner_upstream.is_closed());
		assert!(!shared_destination_upstream.is_closed());
		assert_eq!(errors_upstream.load(Ordering::Relaxed), 0);
	}
}
