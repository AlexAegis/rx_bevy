use bevy_ecs::{
	component::Component,
	entity::Entity,
	lifecycle::HookContext,
	world::{DeferredWorld, World},
};
use rx_core_common::Observable;
use rx_core_macro_observable_derive::RxObservable;
use thiserror::Error;

use crate::{
	ObservableOutputs, ObservableSubscriptions, SubscribeEventObserverSatelliteBundle,
	SubscribeObserverRef, remove_observable_outputs_if_unused,
};

#[derive(Component, RxObservable)]
#[rx_out(O::Out)]
#[rx_out_error(O::OutError)]
#[component(
	on_insert = observable_on_insert::<O>,
	on_discard = observable_on_discard::<O>,
	on_remove = observable_on_remove::<O>,
)]
#[require(ObservableSubscriptions::<O>, ObservableOutputs::<O::Out, O::OutError>)]
pub struct ObservableComponent<O>
where
	O: Observable + Send + Sync,
{
	observable: O,
}

impl<O> ObservableComponent<O>
where
	O: Observable + Send + Sync,
{
	pub fn new(observable: O) -> Self {
		Self { observable }
	}
}

impl<O> Observable for ObservableComponent<O>
where
	O: Observable + Send + Sync,
{
	type Subscription<Destination>
		= O::Subscription<Destination>
	where
		Destination: 'static + rx_core_common::Subscriber<In = Self::Out, InError = Self::OutError>;

	#[inline]
	fn subscribe<Destination>(
		&mut self,
		destination: Destination,
	) -> Self::Subscription<Destination::Upgraded>
	where
		Destination: 'static
			+ rx_core_common::UpgradeableObserver<In = Self::Out, InError = Self::OutError>
			+ Send
			+ Sync,
	{
		self.observable.subscribe(destination)
	}
}

fn ensure_observable_satellite<O>(world: &mut World, entity: Entity)
where
	O: 'static + Observable + Send + Sync,
{
	if world.get_entity(entity).is_ok_and(|entity_ref| {
		entity_ref.contains::<ObservableComponent<O>>()
			&& !entity_ref.contains::<ObservableOutputs<O::Out, O::OutError>>()
	}) && let Ok(mut entity_mut) = world.get_entity_mut(entity)
	{
		entity_mut.insert(ObservableOutputs::<O::Out, O::OutError>::default());
	}

	if world.get_entity(entity).is_ok_and(|entity_ref| {
		entity_ref.contains::<ObservableComponent<O>>()
			&& !entity_ref.contains::<SubscribeObserverRef<O>>()
	}) {
		world.spawn(SubscribeEventObserverSatelliteBundle::<O>::new::<
			ObservableComponent<O>,
		>(entity));
	}
}

fn observable_on_insert<O>(mut deferred_world: DeferredWorld, hook_context: HookContext)
where
	O: 'static + Observable + Send + Sync,
{
	let entity = hook_context.entity;
	deferred_world
		.commands()
		.queue(move |world: &mut World| ensure_observable_satellite::<O>(world, entity));
}

fn observable_on_discard<O>(mut deferred_world: DeferredWorld, hook_context: HookContext)
where
	O: 'static + Observable + Send + Sync,
{
	let entity = hook_context.entity;
	let subscribe_observer_ref = deferred_world
		.get::<SubscribeObserverRef<O>>(entity)
		.map(|observer_ref| **observer_ref);

	if let Some(subscribe_observer_entity) = subscribe_observer_ref {
		deferred_world.commands().queue(move |world: &mut World| {
			if let Ok(observer_mut) = world.get_entity_mut(subscribe_observer_entity) {
				observer_mut.despawn();
			}

			ensure_observable_satellite::<O>(world, entity);
		});
	}
}

/// Remove related components along with the observable
fn observable_on_remove<O>(mut deferred_world: DeferredWorld, hook_context: HookContext)
where
	O: 'static + Observable + Send + Sync,
{
	let entity = hook_context.entity;
	deferred_world.commands().queue(move |world: &mut World| {
		let Ok(mut entity_mut) = world.get_entity_mut(entity) else {
			return;
		};

		if entity_mut.contains::<ObservableComponent<O>>() {
			return;
		}

		entity_mut.remove::<(ObservableSubscriptions<O>, SubscribeObserverRef<O>)>();

		if let Ok(mut entity_mut) = world.get_entity_mut(entity) {
			remove_observable_outputs_if_unused::<O::Out, O::OutError>(&mut entity_mut);
		}
	});
}

/// Errors that can happen during a `Subscribe` event.
#[derive(Error, Debug)]
pub enum SubscribeError {
	#[error("Tried to subscribe to {0}. But it does not exist on entity {1}.")]
	NotAnObservable(String, Entity),
	#[error(
		"Tried to subscribe to {0} on {1}. But the Subscribe event already had its destination consumed!"
	)]
	EventAlreadyConsumed(String, Entity),
}
