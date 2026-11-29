use crate::{
	Observable, ObservableOutput, OptionSubscription, SubscriptionLike, UpgradeableObserver,
	WithPrimaryCategory,
};

impl<O> ObservableOutput for Option<O>
where
	O: ObservableOutput,
{
	type Out = O::Out;
	type OutError = O::OutError;
}

impl<O> WithPrimaryCategory for Option<O>
where
	O: WithPrimaryCategory,
{
	type PrimaryCategory = O::PrimaryCategory;
}

impl<O> Observable for Option<O>
where
	O: Observable,
{
	type Subscription<Destination>
		= OptionSubscription<O::Subscription<<Destination as UpgradeableObserver>::Upgraded>>
	where
		Destination: 'static + crate::Subscriber<In = Self::Out, InError = Self::OutError>;

	fn subscribe<Destination>(
		&mut self,
		destination: Destination,
	) -> Self::Subscription<Destination::Upgraded>
	where
		Destination: 'static
			+ crate::UpgradeableObserver<In = Self::Out, InError = Self::OutError>
			+ Send
			+ Sync,
	{
		match self.as_mut() {
			Some(obs) => OptionSubscription::new(Some(obs.subscribe(destination))),
			None => {
				let mut destination = destination.upgrade();
				if !destination.is_closed() {
					destination.unsubscribe();
				}
				OptionSubscription::new(None)
			}
		}
	}
}
