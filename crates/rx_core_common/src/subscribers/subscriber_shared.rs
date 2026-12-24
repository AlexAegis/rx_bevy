use std::sync::{Arc, Mutex, MutexGuard, TryLockError, Weak};

use rx_core_macro_subscriber_derive::RxSubscriber;

use crate::{
	LockWithPoisonBehavior, RxObserver, SharedDestination, Subscriber, SubscriberNotification,
	SubscriberPushNotificationExtension, SubscriptionLike, Teardown, TeardownCollection,
	UpgradeableObserver,
};

use super::subscriber_shared_deferred_state::{
	SUBSCRIBER_MAX_RECURSION_DEPTH, SubscriberCompleteLockError, SubscriberDeferredState,
	SubscriberErrorLockError, SubscriberNextLockError, SubscriberUnsubscribeLockError,
};

/// # [SharedSubscriber]
///
/// This should be the very first thing you reach for when you want to share
/// a subscriber between multiple places. Where each place with a clone of this
/// can be sure to send signals to the exact same destination.
///
/// ## Deadlock Protection
///
/// While Subscriber and other traits are implemented on plain `Arc<Mutex<D>>`s
/// too, and those too have uses of their own, this struct here features
/// deadlock protection in form of a deferred notification queue.
///
/// - If the destination is not locked, the signals just go through.
/// - If the destination is locked, the signal materializes into the queue
///   and when the lock is released by the holder, the queue will clear itself,
///   applying all deferred notifications.
#[derive(Debug, RxSubscriber)]
#[_rx_core_common_crate(crate)]
#[rx_in(Destination::In)]
#[rx_in_error(Destination::InError)]
#[rx_skip_unsubscribe_on_drop_impl]
pub struct SharedSubscriber<Destination>
where
	Destination: Subscriber + UpgradeableObserver + Send + Sync,
{
	shared_destination: Arc<Mutex<Destination>>,
	deferred_state: Arc<Mutex<SubscriberDeferredState<Destination::In, Destination::InError>>>,
}

impl<Destination> SharedSubscriber<Destination>
where
	Destination: Subscriber + UpgradeableObserver + Send + Sync,
{
	pub fn new(destination: Destination) -> Self {
		Self {
			deferred_state: Arc::new(Mutex::new(SubscriberDeferredState::default())),
			shared_destination: Arc::new(Mutex::new(destination)),
		}
	}

	/// Locks the shared destination.
	/// In case it encounters a poison error, the destination is immediately
	/// unsubscribed!
	pub fn lock(&self) -> MutexGuard<'_, Destination> {
		self.shared_destination
			.lock()
			.unwrap_or_else(|poison_error| {
				let mut destination = poison_error.into_inner();
				if !destination.is_closed() {
					destination.unsubscribe();
				}
				destination
			})
	}

	pub fn downgrade(&self) -> Weak<Mutex<Destination>> {
		Arc::downgrade(&self.shared_destination)
	}

	fn is_closed_internal(&self) -> bool {
		self.deferred_state.lock_ignore_poison().is_closed()
			|| self
				.shared_destination
				.try_lock()
				.map(|s| s.is_closed())
				.unwrap_or(false)
	}

	fn try_apply_deferred(&mut self) {
		if self.deferred_state.lock_ignore_poison().is_dirty()
			&& let Ok(mut subscriber) = self.shared_destination.try_lock()
		{
			SharedSubscriber::<Destination>::apply_notification_queue::<Destination>(
				self.deferred_state.clone(),
				&mut subscriber,
			);
		}
	}

	fn apply_notification_queue<D>(
		state: Arc<Mutex<SubscriberDeferredState<D::In, D::InError>>>,
		subscriber: &mut MutexGuard<'_, D>,
	) where
		D: Subscriber,
	{
		for queue_depth in 0..=SUBSCRIBER_MAX_RECURSION_DEPTH {
			let (teardowns, notifications) = {
				let mut locked_state = state.lock_ignore_poison();

				// Don't panic on the last round if the queue is already empty.
				if !locked_state.is_dirty() {
					break;
				}

				if queue_depth == SUBSCRIBER_MAX_RECURSION_DEPTH {
					panic!(
						"Subscriber notification queue did not drain in {SUBSCRIBER_MAX_RECURSION_DEPTH} rounds!"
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
				let is_closing = notification.is_closing();

				let should_apply = match &notification {
					SubscriberNotification::Unsubscribe => !subscriber.is_closed(),
					_ => !state.lock_clear_poison().is_closed_ignoring_deferred(),
				};

				if should_apply {
					subscriber.push(notification);
				}

				if is_closing {
					state.lock_ignore_poison().closed_flag.close();
				}
			}
		}
	}

	pub(crate) fn try_next(
		&mut self,
		next: Destination::In,
	) -> Result<(), SubscriberNextLockError<Destination::In>> {
		match self.shared_destination.try_lock() {
			Ok(mut subscribers) => {
				Self::apply_notification_queue(self.deferred_state.clone(), &mut subscribers); // First, the notification queue!

				subscribers.next(next);

				Ok(())
			}
			Err(_) => Err(SubscriberNextLockError { next }),
		}
	}

	pub(crate) fn try_error(
		&mut self,
		error: Destination::InError,
	) -> Result<(), SubscriberErrorLockError<Destination::InError>> {
		match self.shared_destination.try_lock() {
			Ok(mut subscribers) => {
				Self::apply_notification_queue(self.deferred_state.clone(), &mut subscribers); // First, the notification queue!

				subscribers.error(error);

				Ok(())
			}
			Err(_) => Err(SubscriberErrorLockError { error }),
		}
	}

	pub(crate) fn try_complete(&mut self) -> Result<(), SubscriberCompleteLockError> {
		match self.shared_destination.try_lock() {
			Ok(mut subscribers) => {
				Self::apply_notification_queue(self.deferred_state.clone(), &mut subscribers); // First, the notification queue!

				subscribers.complete();
				Ok(())
			}
			Err(_) => Err(SubscriberCompleteLockError),
		}
	}

	pub(crate) fn try_unsubscribe(&mut self) -> Result<(), SubscriberUnsubscribeLockError> {
		match self.shared_destination.try_lock() {
			Ok(mut subscriber) => {
				Self::apply_notification_queue(self.deferred_state.clone(), &mut subscriber); // First, the notification queue!

				self.deferred_state.lock_ignore_poison().closed_flag.close();

				if !subscriber.is_closed() {
					subscriber.unsubscribe();
				}

				Ok(())
			}
			Err(_) => Err(SubscriberUnsubscribeLockError),
		}
	}
}

impl<Destination> Clone for SharedSubscriber<Destination>
where
	Destination: Subscriber + Send + Sync,
{
	fn clone(&self) -> Self {
		Self {
			deferred_state: self.deferred_state.clone(),
			shared_destination: self.shared_destination.clone(),
		}
	}
}

impl<Destination> RxObserver for SharedSubscriber<Destination>
where
	Destination: 'static + Subscriber + Send + Sync,
{
	fn next(&mut self, next: Self::In) {
		if !self.is_closed()
			&& let Err(next_error) = self.try_next(next)
		{
			self.deferred_state
				.lock_ignore_poison()
				.defer_notification(SubscriberNotification::Next(next_error.next));
		}

		self.try_apply_deferred();
	}

	fn error(&mut self, error: Self::InError) {
		if !self.is_closed() {
			self.deferred_state.lock_ignore_poison().observed_error = true;

			if let Err(error_error) = self.try_error(error) {
				self.deferred_state
					.lock_ignore_poison()
					.defer_notification(SubscriberNotification::Error(error_error.error));
			}
		}
		self.try_apply_deferred();
	}

	fn complete(&mut self) {
		if !self.is_closed() {
			self.deferred_state.lock_ignore_poison().observed_completion = true;

			if let Err(_complete_error) = self.try_complete() {
				self.deferred_state
					.lock_ignore_poison()
					.defer_notification(SubscriberNotification::Complete);
			}
		}
		self.try_apply_deferred();
	}
}

impl<Destination> SubscriptionLike for SharedSubscriber<Destination>
where
	Destination: 'static + Subscriber + Send + Sync,
{
	fn is_closed(&self) -> bool {
		self.is_closed_internal()
	}

	fn unsubscribe(&mut self) {
		let was_unsubscribed = {
			let mut state = self.deferred_state.lock_ignore_poison();
			let was_unsubscribed = state.is_unsubscribed();
			state.observed_unsubscribe = true;
			was_unsubscribed
		};

		if !was_unsubscribed && let Err(_unsubscribe_error) = self.try_unsubscribe() {
			self.deferred_state
				.lock_ignore_poison()
				.defer_notification(SubscriberNotification::Unsubscribe);
		}

		self.try_apply_deferred();
	}
}

impl<Destination> TeardownCollection for SharedSubscriber<Destination>
where
	Destination: Subscriber + UpgradeableObserver + Send + Sync,
{
	fn add_teardown(&mut self, teardown: Teardown) {
		match self.shared_destination.try_lock() {
			Ok(mut subscriber) => {
				Self::apply_notification_queue(self.deferred_state.clone(), &mut subscriber);
				if subscriber.is_closed() || self.deferred_state.lock_ignore_poison().is_closed() {
					drop(subscriber);
					teardown.execute();
				} else {
					subscriber.add_teardown(teardown);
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
				let mut subscriber = poison_error.into_inner();
				if !subscriber.is_closed() {
					subscriber.unsubscribe();
				}
				drop(subscriber);
				teardown.execute();
			}
		}

		self.try_apply_deferred();
	}
}

impl<Destination> SharedDestination<Destination> for SharedSubscriber<Destination>
where
	Destination: 'static + Subscriber + Send + Sync,
{
	#[inline]
	fn access<F>(&mut self, accessor: F)
	where
		F: Fn(&Destination),
	{
		self.shared_destination.access(accessor);
	}

	#[inline]
	fn access_mut<F>(&mut self, accessor: F)
	where
		F: FnMut(&mut Destination),
	{
		self.shared_destination.access_mut(accessor);
	}
}

impl<Destination> Drop for SharedSubscriber<Destination>
where
	Destination: Subscriber + Send + Sync,
{
	fn drop(&mut self) {
		// Should not unsubscribe on drop as it's shared!
		self.try_apply_deferred();
	}
}
