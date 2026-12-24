use crate::{Signal, SubscriberNotification, SubscriptionClosedFlag, Teardown};

pub(super) const SUBSCRIBER_MAX_RECURSION_DEPTH: usize = 10;

#[derive(Debug)]
pub(crate) struct SubscriberNextLockError<In>
where
	In: Signal,
{
	pub(crate) next: In,
}

#[derive(Debug)]
pub(crate) struct SubscriberErrorLockError<InError>
where
	InError: Signal,
{
	pub(crate) error: InError,
}

#[derive(Debug)]
pub(crate) struct SubscriberCompleteLockError;

#[derive(Debug)]
pub(crate) struct SubscriberUnsubscribeLockError;

#[derive(Debug)]
pub(super) struct SubscriberDeferredState<In, InError>
where
	In: Signal,
	InError: Signal,
{
	pub(crate) deferred_notifications_queue: Vec<SubscriberNotification<In, InError>>,
	pub(crate) deferred_teardowns: Vec<Teardown>,

	/// Separate close flag for the real, applied closedness, as non-deferred
	/// signals only have to respect this.
	pub(crate) closed_flag: SubscriptionClosedFlag,
	/// This flag is only meant to block incoming notifications, if an unsubscribe
	/// had already observed, to not accept more.
	pub(crate) observed_unsubscribe: bool,
	/// Signals if Completion has been observed or not
	pub(crate) observed_completion: bool,
	/// Signals if an error was observed or not
	pub(crate) observed_error: bool,
}

impl<In, InError> SubscriberDeferredState<In, InError>
where
	In: Signal,
	InError: Signal,
{
	/// Unsubscribes are never dropped, because a terminal signal can leave the
	/// destination open.
	pub(crate) fn defer_notification(&mut self, notification: SubscriberNotification<In, InError>) {
		if *self.closed_flag && !matches!(notification, SubscriberNotification::Unsubscribe) {
			return;
		}

		self.deferred_notifications_queue.push(notification);
	}

	pub(crate) fn defer_teardown(&mut self, teardown: Teardown) {
		self.deferred_teardowns.push(teardown);
	}

	pub(crate) fn take_notification_queue(&mut self) -> Vec<SubscriberNotification<In, InError>> {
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
		self.is_closed_ignoring_deferred()
			|| self.observed_completion
			|| self.observed_unsubscribe
			|| self.observed_error
	}

	/// Is actually closed, ignoring currently deferred notifications
	pub(crate) fn is_closed_ignoring_deferred(&self) -> bool {
		*self.closed_flag
	}
}

impl<In, InError> Drop for SubscriberDeferredState<In, InError>
where
	In: Signal,
	InError: Signal,
{
	fn drop(&mut self) {
		// The flag might not be closed on drop
		self.closed_flag.close();

		if !std::thread::panicking() {
			debug_assert!(
				!self.is_dirty(),
				"SubscriberDeferredState was dropped dirty!"
			);
		}
	}
}

impl<In, InError> Default for SubscriberDeferredState<In, InError>
where
	In: Signal,
	InError: Signal,
{
	fn default() -> Self {
		Self {
			closed_flag: false.into(),
			observed_completion: false,
			observed_unsubscribe: false,
			observed_error: false,
			deferred_notifications_queue: Vec::default(),
			deferred_teardowns: Vec::default(),
		}
	}
}

#[cfg(test)]
mod test {
	use crate::SubscriberNotification;

	use super::SubscriberDeferredState;

	#[test]
	fn should_drop_all_but_unsubscribes_when_closed() {
		let mut deferred_state = SubscriberDeferredState::<usize, &'static str>::default();
		deferred_state.closed_flag.close();

		deferred_state.defer_notification(SubscriberNotification::Next(1));
		deferred_state.defer_notification(SubscriberNotification::Error("error"));
		deferred_state.defer_notification(SubscriberNotification::Complete);
		assert!(!deferred_state.is_dirty());

		deferred_state.defer_notification(SubscriberNotification::Unsubscribe);
		assert_eq!(
			deferred_state.take_notification_queue(),
			[SubscriberNotification::Unsubscribe]
		);
	}
}
