use std::sync::{
	Arc, Mutex,
	atomic::{AtomicU8, Ordering},
};

use derive_where::derive_where;
use rx_core_common::{
	LockWithPoisonBehavior, SubscriptionLike, SubscriptionWithTeardown, Teardown,
	TeardownCollection,
};
use rx_core_macro_subscription_derive::RxSubscription;

const TEARDOWN_ARMED_IN_LOCK: u8 = 0;
const TEARDOWN_DEFERRED_TO_CALLER: u8 = 1;
const TEARDOWN_ACTIVE: u8 = 2;

enum ConnectionSlot<Subscription>
where
	Subscription: SubscriptionWithTeardown,
{
	Pending(Vec<Teardown>),
	Active(Subscription),
	Closed,
}

/// Subscription that represents an active connection for a
/// [ConnectableObservable][crate::observable::ConnectableObservable].
#[derive_where(Clone)]
#[derive(RxSubscription)]
#[rx_skip_unsubscribe_on_drop_impl]
pub struct ConnectionHandle<Subscription>
where
	Subscription: SubscriptionWithTeardown,
{
	handle: Arc<Mutex<ConnectionSlot<Subscription>>>,
}

impl<Subscription> ConnectionHandle<Subscription>
where
	Subscription: SubscriptionWithTeardown,
{
	pub fn new(subscription: Subscription) -> Self {
		Self {
			handle: Arc::new(Mutex::new(ConnectionSlot::Active(subscription))),
		}
	}

	pub(crate) fn new_pending() -> Self {
		Self {
			handle: Arc::new(Mutex::new(ConnectionSlot::Pending(Vec::new()))),
		}
	}

	pub(crate) fn activate(&self, mut subscription: Subscription) {
		enum ActivationStep<S> {
			Done,
			AttachPending(S, Vec<Teardown>),
			ExecuteTeardowns(Vec<Teardown>),
			Unsubscribe(S),
		}

		struct AttachPendingGuard<'a, S>
		where
			S: SubscriptionWithTeardown,
		{
			handle: &'a Arc<Mutex<ConnectionSlot<S>>>,
			armed: bool,
		}

		impl<S> Drop for AttachPendingGuard<'_, S>
		where
			S: SubscriptionWithTeardown,
		{
			fn drop(&mut self) {
				if !self.armed {
					return;
				}
				let remaining_teardowns = {
					let mut slot = self.handle.lock_ignore_poison();
					match std::mem::replace(&mut *slot, ConnectionSlot::Closed) {
						ConnectionSlot::Pending(teardowns) => Some(teardowns),
						ConnectionSlot::Active(existing) => {
							*slot = ConnectionSlot::Active(existing);
							None
						}
						ConnectionSlot::Closed => None,
					}
				};
				if let Some(teardowns) = remaining_teardowns {
					for teardown in teardowns {
						teardown.execute();
					}
				}
			}
		}

		loop {
			let step = {
				let mut slot = self.handle.lock_ignore_poison();
				match std::mem::replace(&mut *slot, ConnectionSlot::Closed) {
					ConnectionSlot::Pending(teardowns) => {
						if subscription.is_closed() {
							ActivationStep::ExecuteTeardowns(teardowns)
						} else if teardowns.is_empty() {
							*slot = ConnectionSlot::Active(subscription);
							ActivationStep::Done
						} else {
							*slot = ConnectionSlot::Pending(Vec::new());
							ActivationStep::AttachPending(subscription, teardowns)
						}
					}
					ConnectionSlot::Active(existing) => {
						*slot = ConnectionSlot::Active(existing);
						ActivationStep::Unsubscribe(subscription)
					}
					ConnectionSlot::Closed => ActivationStep::Unsubscribe(subscription),
				}
			};

			match step {
				ActivationStep::Done => return,
				ActivationStep::AttachPending(mut sub, teardowns) => {
					let mut guard = AttachPendingGuard {
						handle: &self.handle,
						armed: true,
					};
					for teardown in teardowns {
						sub.add_teardown(teardown);
					}
					guard.armed = false;
					subscription = sub;
				}
				ActivationStep::ExecuteTeardowns(teardowns) => {
					for teardown in teardowns {
						teardown.execute();
					}
					return;
				}
				ActivationStep::Unsubscribe(mut orphan) => {
					if !orphan.is_closed() {
						orphan.unsubscribe();
					}
					return;
				}
			}
		}
	}

	pub(crate) fn ptr_eq(&self, other: &Self) -> bool {
		Arc::ptr_eq(&self.handle, &other.handle)
	}
}

impl<Subscription> SubscriptionLike for ConnectionHandle<Subscription>
where
	Subscription: SubscriptionWithTeardown,
{
	fn is_closed(&self) -> bool {
		match &*self.handle.lock_ignore_poison() {
			ConnectionSlot::Pending(_) => false,
			ConnectionSlot::Active(subscription) => subscription.is_closed(),
			ConnectionSlot::Closed => true,
		}
	}

	fn unsubscribe(&mut self) {
		enum UnsubscribeAction<S> {
			None,
			ExecuteTeardowns(Vec<Teardown>),
			Unsubscribe(S),
		}

		let action = {
			let mut slot = self.handle.lock_ignore_poison();
			match std::mem::replace(&mut *slot, ConnectionSlot::Closed) {
				ConnectionSlot::Pending(teardowns) => {
					UnsubscribeAction::ExecuteTeardowns(teardowns)
				}
				ConnectionSlot::Active(subscription) => {
					UnsubscribeAction::Unsubscribe(subscription)
				}
				ConnectionSlot::Closed => UnsubscribeAction::None,
			}
		};

		match action {
			UnsubscribeAction::None => {}
			UnsubscribeAction::ExecuteTeardowns(teardowns) => {
				for teardown in teardowns {
					teardown.execute();
				}
			}
			UnsubscribeAction::Unsubscribe(mut subscription) => {
				if !subscription.is_closed() {
					subscription.unsubscribe();
				}
			}
		}
	}
}

impl<Subscription> TeardownCollection for ConnectionHandle<Subscription>
where
	Subscription: SubscriptionWithTeardown,
{
	fn add_teardown(&mut self, teardown: Teardown) {
		enum AddTeardownOutcome {
			Stored,
			ExecuteNow(Teardown),
			CheckDeferred(Arc<AtomicU8>, Arc<Mutex<Option<Teardown>>>),
		}

		let outcome = {
			let mut slot = self.handle.lock_ignore_poison();
			match &mut *slot {
				ConnectionSlot::Pending(teardowns) => {
					teardowns.push(teardown);
					AddTeardownOutcome::Stored
				}
				ConnectionSlot::Active(subscription) => {
					if subscription.is_closed() {
						*slot = ConnectionSlot::Closed;
						AddTeardownOutcome::ExecuteNow(teardown)
					} else {
						let state = Arc::new(AtomicU8::new(TEARDOWN_ARMED_IN_LOCK));
						let deferred = Arc::new(Mutex::new(Some(teardown)));
						let state_in_cb = state.clone();
						let deferred_in_cb = deferred.clone();
						subscription.add_teardown(Teardown::new(move || {
							if state_in_cb
								.compare_exchange(
									TEARDOWN_ARMED_IN_LOCK,
									TEARDOWN_DEFERRED_TO_CALLER,
									Ordering::AcqRel,
									Ordering::Acquire,
								)
								.is_err()
								&& let Some(teardown) = deferred_in_cb.lock_ignore_poison().take()
							{
								teardown.execute();
							}
						}));
						AddTeardownOutcome::CheckDeferred(state, deferred)
					}
				}
				ConnectionSlot::Closed => AddTeardownOutcome::ExecuteNow(teardown),
			}
		};

		match outcome {
			AddTeardownOutcome::Stored => {}
			AddTeardownOutcome::ExecuteNow(teardown) => teardown.execute(),
			AddTeardownOutcome::CheckDeferred(state, deferred) => {
				if state
					.compare_exchange(
						TEARDOWN_ARMED_IN_LOCK,
						TEARDOWN_ACTIVE,
						Ordering::AcqRel,
						Ordering::Acquire,
					)
					.is_err()
					&& let Some(teardown) = deferred.lock_ignore_poison().take()
				{
					teardown.execute();
				}
			}
		}
	}
}

impl<Subscription> Drop for ConnectionHandle<Subscription>
where
	Subscription: SubscriptionWithTeardown,
{
	fn drop(&mut self) {
		// Must not unsubscribe on drop; it's shared
	}
}
