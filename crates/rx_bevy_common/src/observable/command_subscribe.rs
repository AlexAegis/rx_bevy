use std::marker::PhantomData;

use bevy_ecs::{
	entity::Entity,
	error::BevyError,
	system::{Command, Commands},
};
use bevy_log::debug;
use derive_where::derive_where;
use disqualified::ShortName;
use rx_core_common::{PhantomInvariant, Signal, UpgradeableObserver};
use thiserror::Error;

use crate::{ErasedSubscribeObservers, PendingSubscribeRetry, Subscribe, SubscribesToRetry};

pub const SUBSCRIBE_COMMAND_MAX_RETRIES: usize = 3;

pub struct SubscribeCommand<Out, OutError>
where
	Out: Signal,
	OutError: Signal,
{
	retries_remaining: usize,
	event: Subscribe<Out, OutError>,
}

impl<Out, OutError> SubscribeCommand<Out, OutError>
where
	Out: Signal,
	OutError: Signal,
{
	pub(crate) fn new(event: Subscribe<Out, OutError>) -> Self {
		Self {
			event,
			retries_remaining: SUBSCRIBE_COMMAND_MAX_RETRIES,
		}
	}

	pub(crate) fn retry(self) -> Result<Self, SubscribeCommandMissed<Out, OutError>> {
		if self.retries_remaining > 0 {
			Ok(Self {
				event: self.event,
				retries_remaining: self.retries_remaining - 1,
			})
		} else {
			Err(SubscribeCommandMissed::<Out, OutError>::new(
				self.event.observable_entity,
			))
		}
	}
}

#[derive(Error)]
#[derive_where(Debug)]
#[error(
	"Subscribe command have failed subscribing to {observable_entity} because
	it had no observable component on it with output types {} {}!",
	ShortName::of::<Out>(),
	ShortName::of::<OutError>()
)]
pub struct SubscribeCommandMissed<Out, OutError> {
	observable_entity: Entity,
	_phantom_data: PhantomInvariant<(Out, OutError)>,
}

impl<Out, OutError> SubscribeCommandMissed<Out, OutError> {
	fn new(observable_entity: Entity) -> Self {
		Self {
			observable_entity,
			_phantom_data: PhantomData,
		}
	}
}

impl<Out, OutError> Command for SubscribeCommand<Out, OutError>
where
	Out: Signal,
	OutError: Signal,
{
	type Out = Result<(), BevyError>;

	fn apply(mut self, world: &mut bevy_ecs::world::World) -> Result<(), BevyError> {
		let observable_entity = self.event.observable_entity;
		let subscription_entity = self.event.subscription_entity;

		if world.get_entity(subscription_entity).is_err() {
			if let Some(mut destination) = self.event.try_consume_destination()
				&& !destination.is_closed()
			{
				destination.unsubscribe();
			}
			return Ok(());
		}

		let has_matching_subscribe_observer = world
			.get::<ErasedSubscribeObservers<Out, OutError>>(observable_entity)
			.is_some();

		let remaining_retries = self.retries_remaining;

		if has_matching_subscribe_observer {
			if let Ok(mut entity) = world.get_entity_mut(subscription_entity) {
				entity.remove::<PendingSubscribeRetry>();
			}
			world.trigger(self.event);
			Ok(())
		} else if world.contains_resource::<SubscribesToRetry>() {
			match self.retry() {
				Ok(command_to_retry) => {
					if let Ok(mut entity) = world.get_entity_mut(subscription_entity) {
						entity.insert(PendingSubscribeRetry);
					}
					debug!(
						"Retrying {} {}...",
						ShortName::of::<Self>(),
						remaining_retries
					);
					world
						.resource_mut::<SubscribesToRetry>()
						.push(command_to_retry);
					Ok(())
				}
				Err(missed) => {
					let _ = world.try_despawn(subscription_entity);
					Err(missed.into())
				}
			}
		} else {
			let _ = world.try_despawn(subscription_entity);
			Err(SubscribeCommandMissed::<Out, OutError>::new(observable_entity).into())
		}
	}
}

/// Provides functions to create subscriptions between two commands
pub trait CommandSubscribeExtension {
	#[must_use = "It is advised to save the subscriptions entity reference somewhere to be able to unsubscribe from it at will."]
	fn subscribe<Destination>(
		&mut self,
		observable_entity: Entity,
		destination: Destination,
	) -> Entity
	where
		Destination: 'static + UpgradeableObserver;

	/// This is just a `try_despawn` alias.
	fn unsubscribe(&mut self, subscription_entity: Entity);
}

impl<'w, 's> CommandSubscribeExtension for Commands<'w, 's> {
	fn subscribe<Destination>(
		&mut self,
		observable_entity: Entity,
		destination: Destination,
	) -> Entity
	where
		Destination: 'static + UpgradeableObserver,
	{
		let (subscribe_event, subscription_entity) = Subscribe::<
			Destination::In,
			Destination::InError,
		>::new::<Destination>(
			observable_entity, destination, self
		);

		self.queue(SubscribeCommand::new(subscribe_event));

		subscription_entity
	}

	fn unsubscribe(&mut self, subscription_entity: Entity) {
		self.entity(subscription_entity).try_despawn();
	}
}
