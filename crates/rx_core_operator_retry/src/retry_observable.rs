use std::marker::PhantomData;
use std::sync::{Arc, Mutex};

use derive_where::derive_where;
use rx_core_common::*;
use rx_core_macro_observable_derive::RxObservable;

use crate::internal::{RetryContext, RetryDispatchState, dispatch_retry_operation};

#[derive_where(Clone)]
#[derive(RxObservable)]
#[rx_out(Source::Out)]
#[rx_out_error(Source::OutError)]
pub struct RetryObservable<'o, Source>
where
	Source: 'o + Observable,
{
	source: Arc<Mutex<Source>>,
	dispatch_state: Arc<Mutex<RetryDispatchState<Source::Out, Source::OutError>>>,
	max_retries: usize,
	_phantom_data: PhantomInvariant<&'o Source>,
}

impl<'o, Source> RetryObservable<'o, Source>
where
	Source: 'o + Observable,
{
	pub fn new(source: Source, max_retries: usize) -> Self {
		Self {
			source: Arc::new(Mutex::new(source)),
			dispatch_state: Arc::new(Mutex::new(RetryDispatchState::default())),
			max_retries,
			_phantom_data: PhantomData,
		}
	}
}

impl<'o, Source> Observable for RetryObservable<'o, Source>
where
	Source: 'o + Observable + Send + Sync,
	'o: 'static,
{
	type Subscription<Destination>
		= SharedSubscription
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
		let mut shared_destination = SharedSubscriber::new(destination.upgrade());
		let mut context = RetryContext::new(self.max_retries);
		let mut destination_on_unsubscribe = shared_destination.clone();
		context.outer_subscription.add_fn(move || {
			if !destination_on_unsubscribe.is_closed() {
				destination_on_unsubscribe.unsubscribe();
			}
		});

		dispatch_retry_operation(
			&self.source,
			&self.dispatch_state,
			&mut shared_destination,
			&mut context,
			0,
			None,
		);

		context.outer_subscription
	}
}
