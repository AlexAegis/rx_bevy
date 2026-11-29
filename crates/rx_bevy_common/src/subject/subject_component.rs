use bevy_ecs::{
	component::Component,
	entity::Entity,
	lifecycle::HookContext,
	world::{DeferredWorld, World},
};
use rx_core_common::{
	Observable, RxObserver, SubjectLike, Subscriber, SubscriptionLike, UpgradeableObserver,
};
use rx_core_macro_subject_derive::RxSubject;

use crate::{
	ObservableOutputs, ObservableSubscriptions, SignalObserverRef, SignalObserverSatelliteBundle,
	SubscribeEventObserverSatelliteBundle, SubscribeObserverRef,
	remove_observable_outputs_if_unused,
};

/// # [SubjectComponent]
///
/// On top of acting like an [ObservableComponent][crate::ObservableComponent]
/// it also automatically pushes all observed [RxSignal][crate::RxSignal]
/// events into the subject contained in it. Can be used to broadcast events
/// from the ECS.
///
/// It can act as the destination of a subscription!
///
/// ## See Also
///
/// - [`PublishSubject`](https://github.com/AlexAegis/rx_bevy/tree/master/crates/rx_core_subject_publish) -
///   The basic multicasting primitive, signals pushed into it will be received
///   by all active subscribers!
/// - [`BehaviorSubject`](https://github.com/AlexAegis/rx_bevy/tree/master/crates/rx_core_subject_behavior) -
///   A subject that always has a stored value that is instantly replayed for
///   new subscribers.
/// - [`ReplaySubject`](https://github.com/AlexAegis/rx_bevy/tree/master/crates/rx_core_subject_replay) -
///   A subject that can replay the `n` last observed values back to new
///   subscribers.
/// - [`AsyncSubject`](https://github.com/AlexAegis/rx_bevy/tree/master/crates/rx_core_subject_async) -
///   A subject that only emits one value, once it's completed. All observed
///   values are reduced into a single value until a completion is triggered.
/// - [`ProvenanceSubject`](https://github.com/AlexAegis/rx_bevy/tree/master/crates/rx_core_subject_provenance) -
///   A BehaviorSubject that tracks where the stores an additional "Provenance"
///   value signaling where the value originated from. It offers filters to
///   only receive events from certain origins, or from all.
#[derive(Component, RxSubject)]
#[rx_in(Subject::In)]
#[rx_in_error(Subject::InError)]
#[rx_out(Subject::Out)]
#[rx_out_error(Subject::OutError)]
#[rx_delegate_subscription_like_to_destination]
#[component(
	on_insert = subject_on_insert::<Subject>,
	on_discard = subject_on_discard::<Subject>,
	on_remove = subject_on_remove::<Subject>,
)]
#[require(ObservableSubscriptions::<Subject>, ObservableOutputs::<Subject::Out, Subject::OutError>)]
pub struct SubjectComponent<Subject>
where
	Subject: SubjectLike + Send + Sync,
{
	#[destination]
	subject: Subject,
}

impl<Subject> SubjectComponent<Subject>
where
	Subject: SubjectLike + Send + Sync,
{
	pub fn new(subject: Subject) -> Self {
		Self { subject }
	}
}

impl<Subject> Observable for SubjectComponent<Subject>
where
	Subject: SubjectLike + Send + Sync,
{
	type Subscription<Destination>
		= Subject::Subscription<Destination>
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
		self.subject.subscribe(destination)
	}
}

impl<Subject> RxObserver for SubjectComponent<Subject>
where
	Subject: SubjectLike + Send + Sync,
{
	#[inline]
	fn next(&mut self, next: Self::In) {
		self.subject.next(next);
	}

	#[inline]
	fn error(&mut self, error: Self::InError) {
		self.subject.error(error);
	}

	#[inline]
	fn complete(&mut self) {
		self.subject.complete();
	}
}

fn ensure_subject_satellites<Subject>(world: &mut World, entity: Entity)
where
	Subject: 'static + SubjectLike + Send + Sync,
{
	if world.get_entity(entity).is_ok_and(|entity_ref| {
		entity_ref.contains::<SubjectComponent<Subject>>()
			&& !entity_ref.contains::<ObservableOutputs<Subject::Out, Subject::OutError>>()
	}) && let Ok(mut entity_mut) = world.get_entity_mut(entity)
	{
		entity_mut.insert(ObservableOutputs::<Subject::Out, Subject::OutError>::default());
	}

	if world.get_entity(entity).is_ok_and(|entity_ref| {
		entity_ref.contains::<SubjectComponent<Subject>>()
			&& !entity_ref.contains::<SubscribeObserverRef<Subject>>()
	}) {
		world.spawn(SubscribeEventObserverSatelliteBundle::<Subject>::new::<
			SubjectComponent<Subject>,
		>(entity));
	}

	if world.get_entity(entity).is_ok_and(|entity_ref| {
		entity_ref.contains::<SubjectComponent<Subject>>()
			&& !entity_ref.contains::<SignalObserverRef<Subject>>()
	}) {
		world.spawn(SignalObserverSatelliteBundle::<Subject>::new::<
			SubjectComponent<Subject>,
		>(entity));
	}
}

fn subject_on_insert<Subject>(mut deferred_world: DeferredWorld, hook_context: HookContext)
where
	Subject: 'static + SubjectLike + Send + Sync,
{
	let entity = hook_context.entity;
	deferred_world
		.commands()
		.queue(move |world: &mut World| ensure_subject_satellites::<Subject>(world, entity));
}

fn subject_on_discard<Subject>(mut deferred_world: DeferredWorld, hook_context: HookContext)
where
	Subject: 'static + SubjectLike + Send + Sync,
{
	let entity = hook_context.entity;
	let subscribe_observer_ref = deferred_world
		.get::<SubscribeObserverRef<Subject>>(entity)
		.map(|observer_ref| **observer_ref);

	let signal_observer_ref = deferred_world
		.get::<SignalObserverRef<Subject>>(entity)
		.map(|observer_ref| **observer_ref);

	if subscribe_observer_ref.is_some() || signal_observer_ref.is_some() {
		deferred_world.commands().queue(move |world: &mut World| {
			if let Some(subscribe_observer_entity) = subscribe_observer_ref
				&& let Ok(observer_mut) = world.get_entity_mut(subscribe_observer_entity)
			{
				observer_mut.despawn();
			}

			if let Some(signal_observer_entity) = signal_observer_ref
				&& let Ok(observer_mut) = world.get_entity_mut(signal_observer_entity)
			{
				observer_mut.despawn();
			}

			ensure_subject_satellites::<Subject>(world, entity);
		});
	}

	if let Some(mut subject_component) = deferred_world.get_mut::<SubjectComponent<Subject>>(entity)
	{
		subject_component.unsubscribe();
	}
}

/// Remove related components along with the subject
fn subject_on_remove<Subject>(mut deferred_world: DeferredWorld, hook_context: HookContext)
where
	Subject: 'static + SubjectLike + Send + Sync,
{
	let entity = hook_context.entity;
	deferred_world.commands().queue(move |world: &mut World| {
		let Ok(mut entity_mut) = world.get_entity_mut(entity) else {
			return;
		};

		if entity_mut.contains::<SubjectComponent<Subject>>() {
			return;
		}

		entity_mut.remove::<(
			ObservableSubscriptions<Subject>,
			SubscribeObserverRef<Subject>,
			SignalObserverRef<Subject>,
		)>();

		if let Ok(mut entity_mut) = world.get_entity_mut(entity) {
			remove_observable_outputs_if_unused::<Subject::Out, Subject::OutError>(&mut entity_mut);
		}
	});
}
