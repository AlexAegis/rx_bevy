#![expect(deprecated, reason = "deprecated compatibility wrapper")]

use core::marker::PhantomData;

use derive_where::derive_where;
use rx_core_common::{PhantomInvariant, RxObserver, Subscriber};
use rx_core_macro_subscriber_derive::RxSubscriber;

#[deprecated(
	note = "CompositeOperator composes subscriber types directly; CompositeSubscriber is no longer needed"
)]
#[derive(RxSubscriber)]
#[derive_where(Debug; Inner)]
#[rx_in(Inner::In)]
#[rx_in_error(Inner::InError)]
#[rx_delegate_observer_to_destination]
#[rx_delegate_subscription_like_to_destination]
#[rx_delegate_teardown_collection]
pub struct CompositeSubscriber<Inner, Destination>
where
	Inner: Subscriber,
	Destination: RxObserver,
{
	#[destination]
	subscriber: Inner,
	_phantom_data: PhantomInvariant<Destination>,
}

impl<Inner, Destination> CompositeSubscriber<Inner, Destination>
where
	Inner: Subscriber,
	Destination: RxObserver,
{
	pub fn new(subscriber: Inner) -> Self {
		Self {
			subscriber,
			_phantom_data: PhantomData,
		}
	}
}
