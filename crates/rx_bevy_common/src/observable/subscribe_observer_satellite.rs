use bevy_derive::Deref;
use bevy_ecs::{
	bundle::Bundle,
	component::{Component, Mutable},
	entity::{Entities, Entity},
	error::BevyError,
	name::Name,
	observer::{Observer, On},
	system::{Commands, Query},
};
use disqualified::ShortName;
use rx_core_common::{
	Observable, PhantomInvariant, SubscriptionLike, SubscriptionLikeExtensionIntoShared,
};

use core::marker::PhantomData;

use crate::{
	ErasedSubscribeObserverOf, RxScheduleDespawn, Subscribe, SubscribeError, SubscriptionComponent,
	SubscriptionOf, UnfinishedSubscription,
};

#[derive(Bundle)]
pub struct SubscribeEventObserverSatelliteBundle<O>
where
	O: 'static + Observable + Send + Sync,
{
	name: Name,
	relationship: SubscribeObserverOf<O>,
	erased_relationship: ErasedSubscribeObserverOf<O::Out, O::OutError>,
	subscribe_event_observer: Observer,
}

impl<O> SubscribeEventObserverSatelliteBundle<O>
where
	O: 'static + Observable + Send + Sync,
{
	pub fn new<C>(entity: Entity) -> Self
	where
		C: Component<Mutability = Mutable> + Observable<Out = O::Out, OutError = O::OutError>,
	{
		Self {
			name: Name::new(format!(
				"Subscribe Observer <Out = {}, OutError = {}> ({})",
				ShortName::of::<O::Out>(),
				ShortName::of::<O::OutError>(),
				ShortName::of::<O>()
			)),
			relationship: SubscribeObserverOf::<O>::new(entity),
			erased_relationship: ErasedSubscribeObserverOf::<O::Out, O::OutError>::new(entity),
			subscribe_event_observer: Observer::new(observable_subscribe_event_observer::<C>)
				.with_entity(entity)
				.with_error_handler(bevy_ecs::error::error),
		}
	}
}

pub(crate) fn observable_subscribe_event_observer<O>(
	mut on_subscribe: On<Subscribe<O::Out, O::OutError>>,
	mut commands: Commands,
	entities: &Entities,
	mut observable_query: Query<&mut O>,
	rx_schedule_despawn: RxScheduleDespawn,
) -> Result<(), BevyError>
where
	O: 'static + Observable + Component<Mutability = Mutable> + Send + Sync,
{
	let event = on_subscribe.event_mut();

	let Some(mut destination) = event.try_consume_destination() else {
		return Err(SubscribeError::EventAlreadyConsumed(
			ShortName::of::<O>().to_string(),
			event.observable_entity,
		)
		.into());
	};

	if !entities.contains(event.subscription_entity) {
		if !destination.is_closed() {
			destination.unsubscribe();
		}
		return Ok(());
	}

	let Ok(mut observable_component) = observable_query.get_mut(event.observable_entity) else {
		return Err(SubscribeError::NotAnObservable(
			ShortName::of::<O>().to_string(),
			event.observable_entity,
		)
		.into());
	};

	let mut subscription = observable_component.subscribe(destination);

	if let Ok(mut subscription_entity_commands) = commands.get_entity(event.subscription_entity) {
		if !subscription.is_closed() {
			// Instead of spawning a new entity here, a pre-spawned one is used that the user
			// already has access to.
			// It also already contains the [SubscriptionSchedule] component.
			subscription_entity_commands.try_insert((
				SubscriptionComponent::new_despawn_on_unsubscribe(
					subscription.into_shared(),
					event.subscription_entity,
					rx_schedule_despawn.handle(),
				),
				SubscriptionOf::<O>::new(event.observable_entity),
			));
		} else {
			// The subscription is already closed, despawn the pre-spawned subscription entity
			subscription_entity_commands.try_despawn();
		}

		// Marks the subscription entity as "finished".
		// An "unfinished" subscription entity would be immediately despawned.
		subscription_entity_commands.try_remove::<UnfinishedSubscription>();
	} else if !subscription.is_closed() {
		subscription.unsubscribe();
	}

	Ok(())
}

/// Stores the reference to the observer entity handling `Subscribe` events
/// for an `ObservableComponent` entity
#[derive(Component, Deref, Debug)]
#[relationship_target(relationship=SubscribeObserverOf::<O>)]
pub struct SubscribeObserverRef<O>
where
	O: 'static + Observable + Send + Sync,
{
	#[relationship]
	#[deref]
	subscribe_observer_entity: Entity,
	_phantom_data: PhantomInvariant<O>,
}

#[derive(Component, Deref)]
#[relationship(relationship_target=SubscribeObserverRef::<O>)]
pub struct SubscribeObserverOf<O>
where
	O: 'static + Observable + Send + Sync,
{
	#[relationship]
	#[deref]
	observable_entity: Entity,
	_phantom_data: PhantomInvariant<O>,
}

impl<O> SubscribeObserverOf<O>
where
	O: 'static + Observable + Send + Sync,
{
	pub fn new(observable_entity: Entity) -> Self {
		Self {
			observable_entity,
			_phantom_data: PhantomData,
		}
	}
}

#[cfg(test)]
mod test {
	use std::sync::{
		Arc,
		atomic::{AtomicUsize, Ordering},
	};

	use bevy_app::{App, Update};
	use bevy_time::{Time, Virtual};
	use rx_core_common::{
		Never, ObservableOutput, ObserverInput, PrimaryCategoryObservable,
		PrimaryCategorySubscriber, RxObserver, SubscriptionData, Teardown, TeardownCollection,
		UpgradeableObserver, WithPrimaryCategory,
	};

	use crate::{ObservableComponent, RxPlugin, RxSchedulerPlugin};

	use super::*;

	struct CountingObservable {
		subscribes: Arc<AtomicUsize>,
	}

	impl WithPrimaryCategory for CountingObservable {
		type PrimaryCategory = PrimaryCategoryObservable;
	}

	impl ObservableOutput for CountingObservable {
		type Out = usize;
		type OutError = Never;
	}

	impl Observable for CountingObservable {
		type Subscription<Destination>
			= SubscriptionData
		where
			Destination:
				'static + rx_core_common::Subscriber<In = Self::Out, InError = Self::OutError>;

		fn subscribe<Destination>(
			&mut self,
			_destination: Destination,
		) -> Self::Subscription<Destination::Upgraded>
		where
			Destination: 'static + UpgradeableObserver<In = Self::Out, InError = Self::OutError>,
		{
			self.subscribes.fetch_add(1, Ordering::Relaxed);
			SubscriptionData::default()
		}
	}

	struct CountingObserver {
		unsubscribes: Arc<AtomicUsize>,
		teardown: SubscriptionData,
	}

	impl WithPrimaryCategory for CountingObserver {
		type PrimaryCategory = PrimaryCategorySubscriber;
	}

	impl ObserverInput for CountingObserver {
		type In = usize;
		type InError = Never;
	}

	impl rx_core_common::ObserverUpgradesToSelf for CountingObserver {}

	impl RxObserver for CountingObserver {
		fn next(&mut self, _next: Self::In) {}

		fn error(&mut self, _error: Self::InError) {}

		fn complete(&mut self) {}
	}

	impl SubscriptionLike for CountingObserver {
		fn is_closed(&self) -> bool {
			self.teardown.is_closed()
		}

		fn unsubscribe(&mut self) {
			self.unsubscribes.fetch_add(1, Ordering::Relaxed);
			self.teardown.unsubscribe();
		}
	}

	impl TeardownCollection for CountingObserver {
		fn add_teardown(&mut self, teardown: Teardown) {
			self.teardown.add_teardown(teardown);
		}
	}

	#[test]
	fn should_unsubscribe_open_and_skip_closed_destination_when_subscription_entity_is_despawned() {
		let mut app = App::new();
		app.init_resource::<Time<Virtual>>();
		app.add_plugins((RxPlugin, RxSchedulerPlugin::<Update, Virtual>::default()));

		let subscribes = Arc::new(AtomicUsize::new(0));
		let observable_entity = app
			.world_mut()
			.spawn(ObservableComponent::new(CountingObservable {
				subscribes: subscribes.clone(),
			}))
			.id();
		app.update();

		let open_unsubscribes = Arc::new(AtomicUsize::new(0));
		let open_observer = CountingObserver {
			unsubscribes: open_unsubscribes.clone(),
			teardown: SubscriptionData::default(),
		};
		let (open_event, open_sub_entity) = {
			let mut commands = app.world_mut().commands();
			Subscribe::<usize, Never>::new(observable_entity, open_observer, &mut commands)
		};
		app.world_mut().flush();
		app.world_mut().despawn(open_sub_entity);
		app.world_mut().trigger(open_event);

		assert_eq!(open_unsubscribes.load(Ordering::Relaxed), 1);
		assert_eq!(subscribes.load(Ordering::Relaxed), 0);

		let closed_unsubscribes = Arc::new(AtomicUsize::new(0));
		let mut closed_observer = CountingObserver {
			unsubscribes: closed_unsubscribes.clone(),
			teardown: SubscriptionData::default(),
		};
		closed_observer.unsubscribe();
		let (closed_event, closed_sub_entity) = {
			let mut commands = app.world_mut().commands();
			Subscribe::<usize, Never>::new(observable_entity, closed_observer, &mut commands)
		};
		app.world_mut().flush();
		app.world_mut().despawn(closed_sub_entity);
		app.world_mut().trigger(closed_event);

		assert_eq!(closed_unsubscribes.load(Ordering::Relaxed), 1);
		assert_eq!(subscribes.load(Ordering::Relaxed), 0);
	}
}
