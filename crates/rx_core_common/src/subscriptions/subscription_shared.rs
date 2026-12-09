use std::sync::{Arc, Mutex, MutexGuard, TryLockError};

use rx_core_macro_subscription_derive::RxSubscription;

use crate::{
	LockWithPoisonBehavior, SubscriptionClosedFlag, SubscriptionData, SubscriptionLike,
	SubscriptionLikePushNotificationExtension, SubscriptionNotification, SubscriptionWithTeardown,
	Teardown, TeardownCollection, TeardownCollectionExtension,
};

pub(crate) const SUBSCRIPTION_MAX_RECURSION_DEPTH: usize = 10;

#[derive(Debug)]
pub(crate) struct SubscriptionUnsubscribeLockError;

#[derive(Debug)]
struct SubscriptionDeferredState {
	pub(crate) deferred_notifications_queue: Vec<SubscriptionNotification>,
	pub(crate) deferred_teardowns: Vec<Teardown>,

	/// Separate close flag for the real, applied closedness, as non-deferred
	/// signals only have to respect this.
	pub(crate) closed_flag: SubscriptionClosedFlag,
	/// This flag is only meant to block incoming notifications, if an unsubscribe
	/// had already observed, to not accept more.
	pub(crate) observed_unsubscribe: bool,
}

impl SubscriptionDeferredState {
	pub(crate) fn defer_notification(&mut self, notification: SubscriptionNotification) {
		// The first unsubscribe notification must be let through
		let is_first_unsubscribe = matches!(notification, SubscriptionNotification::Unsubscribe)
			&& !self.observed_unsubscribe;

		if *self.closed_flag && !is_first_unsubscribe {
			return;
		}

		self.deferred_notifications_queue.push(notification);
	}

	pub(crate) fn defer_teardown(&mut self, teardown: Teardown) {
		self.deferred_teardowns.push(teardown);
	}

	pub(crate) fn take_notification_queue(&mut self) -> Vec<SubscriptionNotification> {
		std::mem::take(&mut self.deferred_notifications_queue)
	}

	pub(crate) fn take_deferred_teardowns(&mut self) -> Vec<Teardown> {
		std::mem::take(&mut self.deferred_teardowns)
	}

	/// The state is considered dirty when there are unprocessed notifications
	/// or teardowns in the queue.
	pub(crate) fn is_dirty(&self) -> bool {
		!self.deferred_notifications_queue.is_empty() || !self.deferred_teardowns.is_empty()
	}

	pub(crate) fn is_unsubscribed(&self) -> bool {
		self.observed_unsubscribe
	}

	pub(crate) fn is_closed(&self) -> bool {
		self.is_closed_ignoring_deferred() || self.observed_unsubscribe
	}

	/// Is actually closed, ignoring currently deferred notifications
	pub(crate) fn is_closed_ignoring_deferred(&self) -> bool {
		*self.closed_flag
	}
}

impl Drop for SubscriptionDeferredState {
	fn drop(&mut self) {
		// The flag might not be closed on drop
		self.closed_flag.close();

		if !std::thread::panicking() {
			debug_assert!(
				!self.is_dirty(),
				"SubscriptionDeferredState was dropped dirty!"
			);
		}
	}
}

impl Default for SubscriptionDeferredState {
	fn default() -> Self {
		Self {
			closed_flag: false.into(),
			observed_unsubscribe: false,
			deferred_notifications_queue: Vec::default(),
			deferred_teardowns: Vec::default(),
		}
	}
}

#[derive(RxSubscription, Default, Clone, Debug)]
#[_rx_core_common_crate(crate)]
#[rx_skip_unsubscribe_on_drop_impl] // It's shared
pub struct SharedSubscription {
	subscription: Arc<Mutex<SubscriptionData>>,
	deferred_state: Arc<Mutex<SubscriptionDeferredState>>,
}

impl SharedSubscription {
	pub fn new<S>(mut subscription: S) -> Self
	where
		S: 'static + SubscriptionWithTeardown + Send + Sync,
	{
		let mut shared_subscription = Self::default();
		subscription.add(shared_subscription.clone());
		shared_subscription.add(subscription);
		shared_subscription
	}

	fn try_apply_deferred(&mut self) {
		if self.deferred_state.lock_ignore_poison().is_dirty()
			&& let Ok(mut subscription) = self.subscription.try_lock()
		{
			SharedSubscription::apply_notification_queue(
				self.deferred_state.clone(),
				&mut subscription,
			);
		}
	}

	fn apply_notification_queue(
		state: Arc<Mutex<SubscriptionDeferredState>>,
		subscriber: &mut MutexGuard<'_, SubscriptionData>,
	) {
		for queue_depth in 0..=SUBSCRIPTION_MAX_RECURSION_DEPTH {
			let (teardowns, notifications) = {
				let mut locked_state = state.lock_ignore_poison();

				// Don't panic on the last round if the queue is already empty.
				if !locked_state.is_dirty() {
					break;
				}

				if queue_depth == SUBSCRIPTION_MAX_RECURSION_DEPTH {
					panic!(
						"Subscription notification queue did not drain in {SUBSCRIPTION_MAX_RECURSION_DEPTH} rounds!"
					)
				}

				(
					locked_state.take_deferred_teardowns(),
					locked_state.take_notification_queue(),
				)
			};

			for teardown in teardowns {
				if state.lock_clear_poison().is_closed_ignoring_deferred() || subscriber.is_closed()
				{
					teardown.execute();
				} else {
					subscriber.add_teardown(teardown);
				}
			}

			// Each closedness check acquires a fresh lock for up-to-date
			// information and immediately releases it to allow applied
			// notifications to acquire it again
			for notification in notifications.into_iter() {
				let is_unsubscribe = matches!(&notification, SubscriptionNotification::Unsubscribe);

				// Other notifications can be safely dropped when already closed
				if !state.lock_clear_poison().is_closed_ignoring_deferred() {
					subscriber.push(notification);
				}

				if is_unsubscribe {
					state.lock_ignore_poison().closed_flag.close();
				}
			}
		}
	}

	pub(crate) fn try_unsubscribe(&mut self) -> Result<(), SubscriptionUnsubscribeLockError> {
		match self.subscription.try_lock() {
			Ok(mut subscription) => {
				Self::apply_notification_queue(self.deferred_state.clone(), &mut subscription); // First, the notification queue!

				self.deferred_state.lock_ignore_poison().closed_flag.close();

				if !subscription.is_closed() {
					subscription.unsubscribe();
				}

				Ok(())
			}
			Err(_) => Err(SubscriptionUnsubscribeLockError),
		}
	}
}

impl SubscriptionLike for SharedSubscription {
	fn is_closed(&self) -> bool {
		self.deferred_state.lock_ignore_poison().is_closed()
			|| self
				.subscription
				.try_lock()
				.map(|s| s.is_closed())
				.unwrap_or(false)
	}

	fn unsubscribe(&mut self) {
		self.try_apply_deferred();

		let was_unsubscribed = {
			let mut state = self.deferred_state.lock_ignore_poison();
			let was_unsubscribed = state.is_unsubscribed();
			state.observed_unsubscribe = true;
			was_unsubscribed
		};

		if !was_unsubscribed && let Err(_unsubscribe_error) = self.try_unsubscribe() {
			self.deferred_state
				.lock_ignore_poison()
				.defer_notification(SubscriptionNotification::Unsubscribe);
		}

		self.try_apply_deferred();
	}
}

impl TeardownCollection for SharedSubscription {
	fn add_teardown(&mut self, teardown: Teardown) {
		if self.is_closed() {
			teardown.execute();
			return;
		}

		match self.subscription.try_lock() {
			Ok(mut subscription) => {
				Self::apply_notification_queue(self.deferred_state.clone(), &mut subscription);
				if subscription.is_closed() || self.deferred_state.lock_ignore_poison().is_closed()
				{
					drop(subscription);
					teardown.execute();
				} else {
					subscription.add_teardown(teardown);
				}
			}
			Err(TryLockError::WouldBlock) => {
				let immediate_teardown = {
					let mut state = self.deferred_state.lock_ignore_poison();
					if state.is_closed() {
						Some(teardown)
					} else {
						state.defer_teardown(teardown);
						None
					}
				};
				if let Some(teardown) = immediate_teardown {
					teardown.execute();
				}
			}
			Err(TryLockError::Poisoned(poison_error)) => {
				let mut subscription = poison_error.into_inner();
				if !subscription.is_closed() {
					subscription.unsubscribe();
				}
				drop(subscription);
				teardown.execute();
			}
		}

		self.try_apply_deferred();
	}
}

impl Drop for SharedSubscription {
	fn drop(&mut self) {
		// Don't do anything, it's shared
		self.try_apply_deferred();
	}
}

#[cfg(test)]
mod test {
	use std::sync::atomic::{AtomicBool, Ordering};

	use super::*;

	#[test]
	fn should_defer_an_unsubscribe_while_the_subscription_is_locked() {
		let mut shared_subscription = SharedSubscription::default();

		let was_torn_down = Arc::new(AtomicBool::new(false));
		let was_torn_down_clone = was_torn_down.clone();
		shared_subscription.add(Teardown::new(move || {
			was_torn_down_clone.store(true, Ordering::Relaxed);
		}));

		// Asserting while the lock is held would poison it on failure.
		let subscription = shared_subscription.subscription.clone();
		let (was_closed_while_locked, was_torn_down_while_locked) = {
			let _lock = subscription.lock_ignore_poison();
			shared_subscription.clone().unsubscribe();
			(
				shared_subscription.is_closed(),
				was_torn_down.load(Ordering::Relaxed),
			)
		};

		assert!(
			was_closed_while_locked,
			"Should be closed once the unsubscribe is observed"
		);
		assert!(
			!was_torn_down_while_locked,
			"Should not tear down while the subscription is locked"
		);

		shared_subscription.unsubscribe();

		assert!(
			was_torn_down.load(Ordering::Relaxed),
			"Should apply the deferred unsubscribe once the lock is released"
		);
	}

	#[test]
	fn should_defer_and_drain_teardowns_while_subscription_is_locked() {
		let mut shared = SharedSubscription::default();
		let deferred_ran = Arc::new(AtomicBool::new(false));
		let deferred_ran_cb = deferred_ran.clone();

		let ran_while_locked = {
			let sub_lock = shared.subscription.clone();
			let _lock = sub_lock.lock_ignore_poison();
			shared.add_fn(move || {
				deferred_ran_cb.store(true, Ordering::Relaxed);
			});
			deferred_ran.load(Ordering::Relaxed)
		};
		assert!(!ran_while_locked);

		shared.try_apply_deferred();
		assert!(!deferred_ran.load(Ordering::Relaxed));

		shared.unsubscribe();
		assert!(deferred_ran.load(Ordering::Relaxed));

		let mut shared_closed = SharedSubscription::default();
		let deferred_closed_ran = Arc::new(AtomicBool::new(false));
		let deferred_closed_ran_cb = deferred_closed_ran.clone();

		{
			let sub_lock = shared_closed.subscription.clone();
			let mut lock = sub_lock.lock_ignore_poison();
			shared_closed.add_fn(move || {
				deferred_closed_ran_cb.store(true, Ordering::Relaxed);
			});
			lock.unsubscribe();
		}

		shared_closed.try_apply_deferred();
		assert!(deferred_closed_ran.load(Ordering::Relaxed));
	}

	#[test]
	fn should_unsubscribe_and_execute_teardown_when_subscription_mutex_is_poisoned() {
		let mut poisoned = SharedSubscription::default();
		let inner_ran = Arc::new(AtomicBool::new(false));
		let inner_ran_cb = inner_ran.clone();
		poisoned.add_fn(move || {
			inner_ran_cb.store(true, Ordering::Relaxed);
		});
		let mutex = poisoned.subscription.clone();
		let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
			let _guard = mutex.lock().unwrap();
			panic!("poison shared subscription");
		}));

		let after_poison_ran = Arc::new(AtomicBool::new(false));
		let after_poison_ran_cb = after_poison_ran.clone();
		poisoned.add_fn(move || {
			after_poison_ran_cb.store(true, Ordering::Relaxed);
		});
		assert!(inner_ran.load(Ordering::Relaxed));
		assert!(after_poison_ran.load(Ordering::Relaxed));

		let mut already_closed_poisoned = SharedSubscription::default();
		let mutex_closed = already_closed_poisoned.subscription.clone();
		let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
			let mut guard = mutex_closed.lock().unwrap();
			guard.unsubscribe();
			panic!("poison already closed shared subscription");
		}));
		let closed_after_poison_ran = Arc::new(AtomicBool::new(false));
		let closed_after_poison_ran_cb = closed_after_poison_ran.clone();
		already_closed_poisoned.add_fn(move || {
			closed_after_poison_ran_cb.store(true, Ordering::Relaxed);
		});
		assert!(closed_after_poison_ran.load(Ordering::Relaxed));
	}
}
