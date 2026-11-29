use core::num::NonZero;
use std::{
	marker::PhantomData,
	sync::{Arc, Mutex},
};

use rx_core_common::{
	LockWithPoisonBehavior, Observable, PhantomInvariant, RxObserver, SharedSubscriber,
	SharedSubscription, Signal, Subscriber, SubscriptionData, SubscriptionLike, Teardown,
	TeardownCollection, TeardownCollectionExtension,
};
use rx_core_macro_subscriber_derive::RxSubscriber;
use rx_core_subscriber_higher_order::{HigherOrderInnerSubscriber, HigherOrderSubscriberState};
use slab::Slab;

use crate::concurrent_subscriber_queue::ConcurrentSubscriberQueue;

#[derive(Default)]
pub(crate) struct InnerSubscriptions {
	next_token: u64,
	slab: Slab<(u64, SubscriptionData)>,
}

impl InnerSubscriptions {
	fn insert_placeholder(&mut self) -> (usize, u64) {
		let token = self.next_token;
		self.next_token = self.next_token.wrapping_add(1);
		let entry = self.slab.vacant_entry();
		let key = entry.key();
		entry.insert((token, SubscriptionData::default()));
		(key, token)
	}

	fn remove_matching(&mut self, key: usize, token: u64) -> Option<SubscriptionData> {
		if self
			.slab
			.get(key)
			.is_some_and(|(entry_token, _)| *entry_token == token)
		{
			Some(self.slab.remove(key).1)
		} else {
			None
		}
	}

	fn get_matching_mut(&mut self, key: usize, token: u64) -> Option<&mut SubscriptionData> {
		self.slab
			.get_mut(key)
			.filter(|(entry_token, _)| *entry_token == token)
			.map(|(_, subscription)| subscription)
	}

	fn drain_subscriptions(&mut self) -> Vec<SubscriptionData> {
		self.slab
			.drain()
			.map(|(_, subscription)| subscription)
			.collect()
	}
}

#[derive(RxSubscriber)]
#[rx_in(InnerObservable)]
#[rx_in_error(InnerObservable::OutError)]
pub struct ConcurrentSubscriber<InnerObservable, Destination>
where
	InnerObservable: Observable<Out = Destination::In, OutError = Destination::InError> + Signal,
	Destination: 'static + Subscriber,
{
	outer_teardown: SharedSubscription,
	shared_destination: SharedSubscriber<Destination>,
	state: Arc<Mutex<HigherOrderSubscriberState<ConcurrentSubscriberQueue<InnerObservable>>>>,
	inner_subscriptions: Arc<Mutex<InnerSubscriptions>>,
	concurrency_limit: NonZero<usize>,
	_phantom_data: PhantomInvariant<InnerObservable>,
}

impl<InnerObservable, Destination> ConcurrentSubscriber<InnerObservable, Destination>
where
	InnerObservable: Observable<Out = Destination::In, OutError = Destination::InError> + Signal,
	Destination: 'static + Subscriber,
{
	pub fn new(destination: Destination, concurrency_limit: NonZero<usize>) -> Self {
		let mut shared_destination = SharedSubscriber::new(destination);
		let state = Arc::new(Mutex::new(HigherOrderSubscriberState::<
			ConcurrentSubscriberQueue<InnerObservable>,
		>::default()));
		let inner_subscriptions = Arc::new(Mutex::new(InnerSubscriptions::default()));
		let mut outer_teardown = SharedSubscription::default();

		let inner_subscriptions_on_unsubscribe = inner_subscriptions.clone();
		let state_on_unsubscribe = state.clone();

		outer_teardown.add_fn(move || {
			let queued_observables: Vec<_> = {
				let mut state = state_on_unsubscribe.lock_ignore_poison();
				state
					.downstream_subscriber_state
					.unsubscribe_if_not_already();
				state.upstream_subscriber_state.unsubscribe_if_not_already();
				state.state.queue.drain(..).collect()
			};
			drop(queued_observables);

			let inner_subscriptions = inner_subscriptions_on_unsubscribe
				.lock_ignore_poison()
				.drain_subscriptions();

			for mut inner_subscription in inner_subscriptions {
				inner_subscription.unsubscribe();
			}
		});

		shared_destination.add(outer_teardown.clone());

		Self {
			outer_teardown,
			shared_destination,
			state,
			inner_subscriptions,
			concurrency_limit,
			_phantom_data: PhantomData,
		}
	}
}

fn is_downstream_closed<InnerObservable, Destination>(
	state_lock: &HigherOrderSubscriberState<ConcurrentSubscriberQueue<InnerObservable>>,
	shared_destination: &SharedSubscriber<Destination>,
	outer_teardown: &SharedSubscription,
) -> bool
where
	InnerObservable: Observable<Out = Destination::In, OutError = Destination::InError> + Signal,
	Destination: 'static + Subscriber,
{
	state_lock.downstream_subscriber_state.is_closed()
		|| shared_destination.is_closed()
		|| outer_teardown.is_closed()
}

pub(crate) fn try_subscribe_next_in_queue<InnerObservable, Destination>(
	state: &Arc<Mutex<HigherOrderSubscriberState<ConcurrentSubscriberQueue<InnerObservable>>>>,
	inner_subscriptions: &Arc<Mutex<InnerSubscriptions>>,
	shared_destination: &SharedSubscriber<Destination>,
	outer_teardown: &SharedSubscription,
	concurrency_limit: NonZero<usize>,
	allow_completing_slot: bool,
) -> bool
where
	InnerObservable: Observable<Out = Destination::In, OutError = Destination::InError> + Signal,
	Destination: 'static + Subscriber,
{
	let next = {
		let mut state_lock = state.lock_ignore_poison();
		let limit = usize::from(concurrency_limit);
		let at_capacity = if allow_completing_slot {
			state_lock.non_completed_subscriptions > limit
		} else {
			state_lock.non_completed_subscriptions >= limit
		};
		if is_downstream_closed(&state_lock, shared_destination, outer_teardown) || at_capacity {
			None
		} else if let Some(next) = state_lock.state.queue.pop_front() {
			state_lock.non_completed_subscriptions += 1;
			state_lock.non_unsubscribed_subscriptions += 1;
			Some(next)
		} else {
			None
		}
	};

	if let Some(next) = next {
		create_inner_subscription(
			next,
			state.clone(),
			inner_subscriptions.clone(),
			shared_destination.clone(),
			outer_teardown.clone(),
			concurrency_limit,
		);
		true
	} else {
		false
	}
}

pub(crate) fn create_inner_subscription<InnerObservable, Destination>(
	mut next_observable: InnerObservable,
	state: Arc<Mutex<HigherOrderSubscriberState<ConcurrentSubscriberQueue<InnerObservable>>>>,
	inner_subscriptions: Arc<Mutex<InnerSubscriptions>>,
	shared_destination: SharedSubscriber<Destination>,
	outer_teardown: SharedSubscription,
	concurrency_limit: NonZero<usize>,
) where
	InnerObservable: Observable<Out = Destination::In, OutError = Destination::InError> + Signal,
	Destination: 'static + Subscriber,
{
	let (key, token) = inner_subscriptions
		.lock_ignore_poison()
		.insert_placeholder();

	if shared_destination.is_closed()
		|| outer_teardown.is_closed()
		|| state
			.lock_ignore_poison()
			.downstream_subscriber_state
			.is_closed()
	{
		inner_subscriptions
			.lock_ignore_poison()
			.remove_matching(key, token);
		let mut state_lock = state.lock_ignore_poison();
		state_lock.non_completed_subscriptions =
			state_lock.non_completed_subscriptions.saturating_sub(1);
		state_lock.non_unsubscribed_subscriptions =
			state_lock.non_unsubscribed_subscriptions.saturating_sub(1);
		return;
	}

	let state_on_complete_clone = state.clone();
	let shared_destination_on_complete_clone = shared_destination.clone();
	let inner_subscriptions_on_complete_clone = inner_subscriptions.clone();

	let inner_subscriptions_clone = inner_subscriptions.clone();

	let outer_teardown_on_complete_clone = outer_teardown.clone();
	let mut outer_teardown_on_unsubscribe = outer_teardown.clone();
	let mut shared_destination_on_unsubscribe = shared_destination.clone();

	let next_subscription = next_observable.subscribe(HigherOrderInnerSubscriber::new(
		key,
		shared_destination.clone(),
		state.clone(),
		move |_key| {
			try_subscribe_next_in_queue(
				&state_on_complete_clone,
				&inner_subscriptions_on_complete_clone,
				&shared_destination_on_complete_clone,
				&outer_teardown_on_complete_clone,
				concurrency_limit,
				true,
			);
		},
		move |key| {
			let removed_subscription = inner_subscriptions
				.lock_ignore_poison()
				.remove_matching(key, token);
			if let Some(mut subscription) = removed_subscription
				&& !subscription.is_closed()
			{
				subscription.unsubscribe();
			}

			while try_subscribe_next_in_queue(
				&state,
				&inner_subscriptions,
				&shared_destination,
				&outer_teardown,
				concurrency_limit,
				false,
			) {}

			let mut state_lock = state.lock_ignore_poison();
			let can_unsubscribe = state_lock.can_downstream_unsubscribe();
			let upstream_errored = state_lock.upstream_subscriber_state.is_errored();
			let downstream_errored = state_lock.downstream_subscriber_state.is_errored();
			drop(state_lock);

			if can_unsubscribe && !upstream_errored && !downstream_errored {
				shared_destination_on_unsubscribe.unsubscribe();
				outer_teardown_on_unsubscribe.unsubscribe();
			}
		},
	));

	if !next_subscription.is_closed() {
		let mut orphan = None;
		{
			let mut inner = inner_subscriptions_clone.lock_ignore_poison();
			if let Some(entry) = inner.get_matching_mut(key, token) {
				entry.add(next_subscription);
			} else {
				orphan = Some(next_subscription);
			}
		}

		if let Some(mut orphan) = orphan
			&& !orphan.is_closed()
		{
			orphan.unsubscribe();
		}
	} else {
		let removed_subscription = inner_subscriptions_clone
			.lock_ignore_poison()
			.remove_matching(key, token);
		if let Some(mut subscription) = removed_subscription
			&& !subscription.is_closed()
		{
			subscription.unsubscribe();
		}
	}
}

impl<InnerObservable, Destination> RxObserver for ConcurrentSubscriber<InnerObservable, Destination>
where
	InnerObservable: Observable<Out = Destination::In, OutError = Destination::InError> + Signal,
	Destination: 'static + Subscriber,
{
	fn next(&mut self, next: Self::In) {
		if !self.is_closed() {
			let mut state = self.state.lock_ignore_poison();
			if is_downstream_closed(&state, &self.shared_destination, &self.outer_teardown)
				|| state.upstream_subscriber_state.is_closed()
			{
				return;
			}

			if state.non_completed_subscriptions < self.concurrency_limit.into() {
				state.non_completed_subscriptions += 1;
				state.non_unsubscribed_subscriptions += 1;
				drop(state);

				create_inner_subscription(
					next,
					self.state.clone(),
					self.inner_subscriptions.clone(),
					self.shared_destination.clone(),
					self.outer_teardown.clone(),
					self.concurrency_limit,
				);
			} else {
				state.state.queue.push_back(next);
			}
		}
	}

	fn error(&mut self, error: Self::InError) {
		if !self.is_closed() {
			self.state.lock_ignore_poison().upstream_error();

			self.shared_destination.error(error);
			self.outer_teardown.unsubscribe();
		}
	}

	fn complete(&mut self) {
		if !self.is_closed()
			&& self
				.state
				.lock_ignore_poison()
				.upstream_completed_can_downstream()
		{
			self.shared_destination.complete();
			self.outer_teardown.unsubscribe();
		}
	}
}

impl<InnerObservable, Destination> SubscriptionLike
	for ConcurrentSubscriber<InnerObservable, Destination>
where
	InnerObservable: Observable<Out = Destination::In, OutError = Destination::InError> + Signal,
	Destination: 'static + Subscriber,
{
	#[inline]
	fn is_closed(&self) -> bool {
		self.shared_destination.is_closed() || self.outer_teardown.is_closed()
	}

	fn unsubscribe(&mut self) {
		if !self.is_closed() {
			self.shared_destination.unsubscribe();
		}
	}
}

impl<InnerObservable, Destination> TeardownCollection
	for ConcurrentSubscriber<InnerObservable, Destination>
where
	InnerObservable: Observable<Out = Destination::In, OutError = Destination::InError> + Signal,
	Destination: 'static + Subscriber,
{
	fn add_teardown(&mut self, teardown: Teardown) {
		self.outer_teardown.add_teardown(teardown);
	}
}

#[cfg(test)]
#[path = "concurrent_subscriber_tests.rs"]
mod tests;
