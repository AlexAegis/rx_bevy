use std::{collections::VecDeque, ops::Deref};

use derive_where::derive_where;
use rx_core_common::{Never, Signal, SubscriberNotification, SubscriberState};

use crate::{QueueOverflowBehavior, QueueOverflowOptions};

/// Stores a list of notifications from an upstream source to be used later,
/// along with its state reflecting the front of the queue.
/// Errors jump the queue and mark the entire queue as errored immediately
/// regardless of what's in the queue!
#[derive_where(Debug)]
pub struct NotificationQueue<In, InError = Never>
where
	In: Signal,
	InError: Signal,
{
	/// Only stores the Next, Complete and Unsubscribe variants
	#[derive_where(skip)]
	queue: VecDeque<SubscriberNotification<In, InError>>,
	/// Errors "jump" to the front of the queue and once one observed even if
	/// there is something in the queue, they instantly apply and error the
	/// state.
	#[derive_where(skip)]
	error: Option<InError>,
	state: SubscriberState,
	options: QueueOverflowOptions,
}

impl<In, InError> NotificationQueue<In, InError>
where
	In: Signal,
	InError: Signal,
{
	pub fn new(options: QueueOverflowOptions) -> Self {
		Self {
			queue: VecDeque::with_capacity(2.min(options.max_queue_length)),
			error: None,
			state: SubscriberState::default(),
			options,
		}
	}
}

impl<In, InError> Default for NotificationQueue<In, InError>
where
	In: Signal,
	InError: Signal,
{
	#[inline]
	fn default() -> Self {
		Self {
			queue: VecDeque::with_capacity(2),
			error: None,
			state: SubscriberState::default(),
			options: QueueOverflowOptions::default(),
		}
	}
}

/// Deref is implemented to expose the immutable only api of [SubscriberState]
impl<In, InError> Deref for NotificationQueue<In, InError>
where
	In: Signal,
	InError: Signal,
{
	type Target = SubscriberState;

	fn deref(&self) -> &Self::Target {
		&self.state
	}
}

impl<In, InError> NotificationQueue<In, InError>
where
	In: Signal,
	InError: Signal,
{
	/// Pushes a new notification onto the queue using `push_back`.
	/// Updates the queue's state to reflect the front of the queue.
	pub fn push(&mut self, notification: SubscriberNotification<In, InError>) {
		if matches!(notification, SubscriberNotification::Next(_)) {
			if self.options.max_queue_length == 0 {
				return;
			}
			if self.count_nexts() >= self.options.max_queue_length {
				match self.options.overflow_behavior {
					QueueOverflowBehavior::DropOldest => self.drop_oldest(),
					QueueOverflowBehavior::IgnoreNext => return,
				}
			}
		}

		if let SubscriberNotification::Error(error) = notification {
			if !self.state.is_closed() {
				self.error = Some(error);
				self.state.error();
			}
		} else {
			self.queue.push_back(notification);
			self.update_with_front_notification();
		}
	}

	fn drop_oldest(&mut self) {
		if let Some(oldest_next_index) = self
			.queue
			.iter()
			.position(|notification| matches!(notification, SubscriberNotification::Next(_)))
		{
			self.queue.remove(oldest_next_index);
			if oldest_next_index == 0 {
				self.update_with_front_notification();
			}
		}
	}

	pub fn pop_next_if_in_front(&mut self) -> Option<In> {
		if self.queue.front().is_some_and(|front_notification| {
			matches!(front_notification, SubscriberNotification::Next(_))
		}) {
			let front = self.queue.pop_front();
			self.update_with_front_notification();
			match front {
				Some(SubscriberNotification::Next(next)) => Some(next),
				_ => unreachable!(),
			}
		} else {
			None
		}
	}

	#[inline]
	pub fn get_front(&self) -> Option<&SubscriberNotification<In, InError>> {
		self.queue.front()
	}

	#[inline]
	pub fn len(&self) -> usize {
		self.queue.len()
	}

	pub fn count_nexts(&self) -> usize {
		self.queue
			.iter()
			.filter(|notification| matches!(notification, SubscriberNotification::Next(_)))
			.count()
	}

	pub fn has_next(&self) -> bool {
		self.queue
			.iter()
			.any(|notification| matches!(notification, SubscriberNotification::Next(_)))
	}

	#[inline]
	pub fn is_empty(&self) -> bool {
		self.queue.is_empty()
	}

	fn update_with_front_notification(&mut self) {
		for notification in &self.queue {
			match notification {
				SubscriberNotification::Next(_) => {
					if !self.state.is_closed() {
						self.state.next();
					}
					break;
				}
				SubscriberNotification::Complete => {
					if !self.state.is_closed() {
						self.state.complete();
					}
				}
				SubscriberNotification::Unsubscribe => {
					if !self.state.is_unsubscribed() {
						self.state.unsubscribe();
					}
				}
				SubscriberNotification::Error(_) => {
					if !self.state.is_closed() {
						self.state.error();
					}
				}
			}
		}
	}

	#[inline]
	pub fn take_error(&mut self) -> Option<InError> {
		self.error.take()
	}

	#[inline]
	pub fn complete(&mut self) {
		self.push(SubscriberNotification::Complete);
	}

	#[inline]
	pub fn error(&mut self, error: InError) {
		self.push(SubscriberNotification::Error(error));
	}

	#[inline]
	pub fn unsubscribe(&mut self) {
		self.push(SubscriberNotification::Unsubscribe);
	}
}
