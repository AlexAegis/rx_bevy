use std::sync::{Arc, Mutex, atomic::Ordering};

use rx_core_common::{
	LockWithPoisonBehavior, Observable, ObserverTerminalNotification, RxObserver, SharedSubscriber,
	Subscriber, SubscriptionLike,
};
use rx_core_macro_subscriber_derive::RxSubscriber;

use crate::internal::{RetryContext, RetryDispatchState, dispatch_retry_operation};

#[derive(RxSubscriber)]
#[rx_in(Destination::In)]
#[rx_in_error(Destination::InError)]
#[rx_delegate_teardown_collection]
pub(crate) struct RetrySubscriber<Source, Destination>
where
	Source: 'static + Observable + Send + Sync,
	Destination: 'static + Subscriber<In = Source::Out, InError = Source::OutError>,
{
	source: Arc<Mutex<Source>>,
	dispatch_state: Arc<Mutex<RetryDispatchState<Source::Out, Source::OutError>>>,
	retries: usize,
	handed_off: bool,
	finished_with: Option<ObserverTerminalNotification<Source::OutError>>,
	#[destination]
	destination: SharedSubscriber<Destination>,
	context: RetryContext<Source::OutError>,
}

impl<Source, Destination> RetrySubscriber<Source, Destination>
where
	Source: 'static + Observable + Send + Sync,
	Destination: 'static + Subscriber<In = Source::Out, InError = Source::OutError>,
{
	pub(crate) fn new(
		source: Arc<Mutex<Source>>,
		dispatch_state: Arc<Mutex<RetryDispatchState<Source::Out, Source::OutError>>>,
		destination: SharedSubscriber<Destination>,
		context: RetryContext<Source::OutError>,
		retries: usize,
	) -> Self {
		Self {
			source,
			dispatch_state,
			destination,
			context,
			handed_off: false,
			finished_with: None,
			retries,
		}
	}

	fn finish(&mut self) {
		match self.finished_with.take() {
			Some(ObserverTerminalNotification::Error(error)) => self.destination.error(error),
			Some(ObserverTerminalNotification::Complete) => self.destination.complete(),
			None => {}
		}

		self.context.outer_subscription.unsubscribe();
		self.destination.unsubscribe();
	}
}

impl<Source, Destination> RxObserver for RetrySubscriber<Source, Destination>
where
	Source: 'static + Observable + Send + Sync,
	Destination: 'static + Subscriber<In = Source::Out, InError = Source::OutError>,
{
	#[inline]
	fn next(&mut self, next: Self::In) {
		if self.is_closed() {
			return;
		}
		self.destination.next(next);

		if self.destination.is_closed() || self.context.outer_subscription.is_closed() {
			self.unsubscribe();
		}
	}

	fn error(&mut self, error: Self::InError) {
		if self.is_closed() {
			return;
		}

		if self.context.in_subscribe.load(Ordering::Acquire) {
			self.context
				.caught_error
				.lock_ignore_poison()
				.replace(error);
			self.handed_off = true;
			return;
		}

		self.handed_off = true;

		if self.retries >= self.context.max_retries {
			self.finished_with = Some(ObserverTerminalNotification::Error(error));
			self.finish();
			return;
		}

		dispatch_retry_operation(
			&self.source,
			&self.dispatch_state,
			&mut self.destination,
			&mut self.context,
			self.retries,
			Some(error),
		);
	}

	#[inline]
	fn complete(&mut self) {
		if self.is_closed() {
			return;
		}
		self.handed_off = true;
		self.finished_with = Some(ObserverTerminalNotification::Complete);
		self.finish();
	}
}

impl<Source, Destination> SubscriptionLike for RetrySubscriber<Source, Destination>
where
	Source: 'static + Observable + Send + Sync,
	Destination: 'static + Subscriber<In = Source::Out, InError = Source::OutError>,
{
	#[inline]
	fn is_closed(&self) -> bool {
		self.handed_off
			|| self.destination.is_closed()
			|| self.context.outer_subscription.is_closed()
	}

	fn unsubscribe(&mut self) {
		if !self.handed_off
			&& self.context.caught_error.lock_ignore_poison().is_none()
			&& self.finished_with.is_none()
		{
			self.handed_off = true;
			self.finish();
		}
	}
}
