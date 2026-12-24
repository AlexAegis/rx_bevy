use std::sync::{Arc, Mutex};

use derive_where::derive_where;
use rx_core_common::{Signal, Subscriber};

use crate::internal::MulticastSubscriberId;

#[derive_where(Debug)]
pub(crate) enum MulticastNotification<In, InError>
where
	In: Signal,
	InError: Signal,
{
	#[derive_where(skip_inner(Debug))]
	Next(In),
	#[derive_where(skip_inner(Debug))]
	Error(InError),
	Complete,
	Unsubscribe,
	UnsubscribeById(MulticastSubscriberId),
	#[derive_where(skip_inner(Debug))]
	Add(
		MulticastSubscriberId,
		Arc<Mutex<dyn Subscriber<In = In, InError = InError>>>,
	),
}

impl<In, InError> MulticastNotification<In, InError>
where
	In: Signal,
	InError: Signal,
{
	/// Closes the multicast itself.
	pub(crate) fn is_closing(&self) -> bool {
		matches!(self, Self::Error(_) | Self::Complete | Self::Unsubscribe)
	}

	pub(crate) fn is_unsubscribing(&self) -> bool {
		matches!(self, Self::Unsubscribe | Self::UnsubscribeById(_))
	}
}
