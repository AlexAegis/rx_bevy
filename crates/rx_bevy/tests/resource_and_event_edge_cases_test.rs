use std::{
	panic::{AssertUnwindSafe, catch_unwind},
	sync::{Arc, Mutex},
};

use bevy::prelude::*;
use bevy_ecs::system::SystemState;
use rx_bevy::prelude::*;
use rx_core_common::{SharedSubscription, SubscriberNotification};
use rx_core_testing::prelude::*;

#[path = "./common/warn_capture.rs"]
mod warn_capture;

use warn_capture::capture_warnings;

#[derive(Resource, Debug, PartialEq, Default)]
struct EdgeTestResource {
	value: usize,
}

#[derive(EntityEvent, Clone, Debug, PartialEq)]
struct EdgeTestEvent {
	entity: Entity,
	value: usize,
}

fn create_test_app() -> App {
	let mut app = App::new();
	app.add_plugins((RxPlugin, RxSchedulerPlugin::<Update, Virtual>::default()));
	app
}

fn scheduler_handle(app: &mut App) -> SchedulerHandle<RxBevyScheduler> {
	SystemState::<RxSchedule<Update, Virtual>>::new(app.world_mut())
		.get(app.world())
		.unwrap()
		.handle()
}

#[test]
fn resource_observable_should_emit_first_tick_mutation_of_pre_existing_resource() {
	let mut app = create_test_app();
	app.init_resource::<EdgeTestResource>();
	app.update();

	let scheduler = scheduler_handle(&mut app);
	let mut observable = ResourceObservable::<EdgeTestResource, _, usize>::new(
		|resource: &EdgeTestResource| resource.value,
		ResourceObservableOptions {
			trigger_on_is_added: false,
			trigger_on_is_changed: true,
		},
		scheduler,
	);

	let destination = MockObserver::<usize, Never>::default();
	let collector = destination.get_notification_collector();
	let mut subscription = observable.subscribe(destination);

	app.world_mut().resource_mut::<EdgeTestResource>().value = 42;
	app.update();
	app.update();

	subscription.unsubscribe();
	app.update();

	collector.lock().assert_notifications(
		"resource_observable - first tick mutation of pre-existing resource",
		0,
		[
			SubscriberNotification::Next(42),
			SubscriberNotification::Unsubscribe,
		],
		true,
	);
}

#[test]
fn resource_observable_should_emit_same_frame_remove_and_reinsert_when_observing_additions() {
	let mut app = create_test_app();
	app.init_resource::<EdgeTestResource>();

	let scheduler = scheduler_handle(&mut app);
	let mut observable = ResourceObservable::<EdgeTestResource, _, usize>::new(
		|resource: &EdgeTestResource| resource.value,
		ResourceObservableOptions {
			trigger_on_is_added: true,
			trigger_on_is_changed: false,
		},
		scheduler,
	);

	let destination = MockObserver::<usize, Never>::default();
	let collector = destination.get_notification_collector();
	let mut subscription = observable.subscribe(destination);

	app.update();

	app.world_mut().resource_mut::<EdgeTestResource>().value = 1;
	app.update();

	app.world_mut().remove_resource::<EdgeTestResource>();
	app.world_mut()
		.insert_resource(EdgeTestResource { value: 99 });
	app.update();
	app.update();

	subscription.unsubscribe();
	app.update();

	collector.lock().assert_notifications(
		"resource_observable - same-frame remove and reinsert",
		0,
		[
			SubscriberNotification::Next(0),
			SubscriberNotification::Next(99),
			SubscriberNotification::Unsubscribe,
		],
		true,
	);
}

#[test]
fn resource_observable_should_not_emit_pre_existing_resource_when_observing_only_additions() {
	let mut app = create_test_app();
	app.init_resource::<EdgeTestResource>();
	app.update();

	let scheduler = scheduler_handle(&mut app);
	let mut observable = ResourceObservable::<EdgeTestResource, _, usize>::new(
		|resource: &EdgeTestResource| resource.value,
		ResourceObservableOptions {
			trigger_on_is_added: true,
			trigger_on_is_changed: false,
		},
		scheduler,
	);

	let destination = MockObserver::<usize, Never>::default();
	let collector = destination.get_notification_collector();
	let mut subscription = observable.subscribe(destination);

	app.update();
	app.update();

	collector
		.lock()
		.assert_is_empty("resource_observable - pre-existing resource with added-only");

	subscription.unsubscribe();
	app.update();
}

#[test]
fn resource_destination_should_warn_when_resource_is_missing() {
	let mut app = create_test_app();
	let scheduler = scheduler_handle(&mut app);

	let mut destination_err = ResourceDestination::<usize, MockError, EdgeTestResource, _, _>::new(
		|mut resource, notification| {
			if let ObserverNotification::Next(value) = notification {
				resource.value = value;
			}
		},
		scheduler.clone(),
	)
	.upgrade();

	let mut destination_complete =
		ResourceDestination::<usize, MockError, EdgeTestResource, _, _>::new(
			|mut resource, notification| {
				if let ObserverNotification::Next(value) = notification {
					resource.value = value;
				}
			},
			scheduler,
		)
		.upgrade();

	destination_err.next(1);
	destination_err.error(MockError);
	destination_complete.complete();

	let ((), warnings) = capture_warnings(|| {
		app.update();
	});

	assert_eq!(
		warnings.len(),
		3,
		"expected warnings for Next, Error and Complete on missing resource, got {warnings:?}",
	);
	assert!(
		warnings
			.iter()
			.all(|msg| msg.contains("ResourceDestination<EdgeTestResource> resource is missing")),
		"unexpected missing-resource warnings: {warnings:?}",
	);
	assert!(destination_err.is_closed());
	assert!(destination_complete.is_closed());
	assert!(
		app.world()
			.resource::<RxBevyExecutor<Update, Virtual>>()
			.is_empty(),
	);
}

#[test]
fn resource_destination_should_warn_when_writer_lock_is_poisoned() {
	let mut app = create_test_app();
	app.init_resource::<EdgeTestResource>();
	let scheduler = scheduler_handle(&mut app);

	let mut destination = ResourceDestination::<usize, MockError, EdgeTestResource, _, _>::new(
		|mut resource, notification| {
			if let ObserverNotification::Next(value) = notification {
				assert_ne!(value, 0, "intentional panic to poison writer lock");
				resource.value = value;
			}
		},
		scheduler,
	)
	.upgrade();

	destination.next(0);
	let panic_result = catch_unwind(AssertUnwindSafe(|| {
		rx_executor::<Update, Virtual>(app.world_mut());
	}));
	assert!(panic_result.is_err());

	destination.next(7);
	destination.error(MockError);

	let ((), warnings) = capture_warnings(|| {
		app.update();
	});

	assert_eq!(
		warnings.len(),
		2,
		"expected warnings for Next and Error on poisoned writer lock, got {warnings:?}",
	);
	assert!(
		warnings.iter().all(|msg| {
			msg.contains("ResourceDestination<EdgeTestResource> writer lock is poisoned")
		}),
		"unexpected poisoned-lock warnings: {warnings:?}",
	);
	assert_eq!(app.world().resource::<EdgeTestResource>().value, 0);
	assert!(destination.is_closed());
	assert!(
		app.world()
			.resource::<RxBevyExecutor<Update, Virtual>>()
			.is_empty(),
	);
}

#[test]
fn entity_event_subscription_should_despawn_satellite_in_same_update_when_target_is_missing() {
	let mut app = create_test_app();
	let scheduler = scheduler_handle(&mut app);

	let event_target = app.world_mut().spawn_empty().id();
	app.update();
	let entity_count_before_subscribe = app.world().entity_count();

	let mut observable = EventObservable::<EdgeTestEvent>::new(event_target, scheduler);
	let destination = MockObserver::<EdgeTestEvent, Never>::default();
	let collector = destination.get_notification_collector();

	let mut subscription = observable.subscribe(destination);
	let tracked_teardown = subscription.add_tracked_teardown("event_observable_missing_target");

	app.world_mut().despawn(event_target);
	app.update();

	collector.lock().assert_notifications(
		"event_observable - missing target same-update cleanup",
		0,
		[SubscriberNotification::Complete],
		true,
	);
	tracked_teardown.assert_was_torn_down();
	assert!(subscription.is_closed());
	assert_eq!(
		app.world().entity_count(),
		entity_count_before_subscribe - 1,
		"observer satellite should be despawned in the same update when target is missing",
	);
	assert!(
		app.world()
			.resource::<RxBevyExecutor<Update, Virtual>>()
			.is_empty(),
		"invoked despawn work should be cancelled and leave no pending executor work",
	);
}

#[test]
fn entity_event_subscription_should_despawn_satellite_immediately_when_closed_before_command_applies()
 {
	let mut app = create_test_app();
	let scheduler = scheduler_handle(&mut app);

	let event_target = app.world_mut().spawn_empty().id();
	app.update();
	let entity_count_before_subscribe = app.world().entity_count();

	let mut observable = EventObservable::<EdgeTestEvent>::new(event_target, scheduler.clone());
	let destination = MockObserver::<EdgeTestEvent, Never>::default();
	let collector = destination.get_notification_collector();

	let shared_subscription = observable.subscribe(destination).into_shared();
	let mut subscription_to_close = shared_subscription.clone();

	{
		let mut scheduler_lock = scheduler.lock();
		let cancellation_id = scheduler_lock.generate_cancellation_id();
		scheduler_lock.schedule_immediate_work(
			move |_, _| {
				subscription_to_close.unsubscribe();
			},
			cancellation_id,
		);
	}

	app.update();

	assert!(shared_subscription.is_closed());
	assert_eq!(
		app.world().entity_count(),
		entity_count_before_subscribe,
		"observer satellite should be despawned in the same update when closed before command applies",
	);
	assert!(
		app.world()
			.get::<SubscriptionSatellites>(event_target)
			.is_none(),
		"no SubscriptionSatellite should attach to a closed event subscription",
	);

	app.world_mut().trigger(EdgeTestEvent {
		entity: event_target,
		value: 123,
	});
	app.update();

	collector.lock().assert_notifications(
		"event_observable - closed before command applies",
		0,
		[SubscriberNotification::Unsubscribe],
		true,
	);
	assert!(
		app.world()
			.resource::<RxBevyExecutor<Update, Virtual>>()
			.is_empty(),
	);
}

#[test]
fn entity_event_subscription_should_skip_spawning_satellite_when_closed_before_work_runs() {
	let mut app = create_test_app();
	let scheduler = scheduler_handle(&mut app);

	let event_target = app.world_mut().spawn_empty().id();
	app.update();
	let entity_count_before_subscribe = app.world().entity_count();

	let subscription_slot: Arc<Mutex<Option<SharedSubscription>>> = Arc::new(Mutex::new(None));
	let slot_for_work = subscription_slot.clone();
	{
		let mut scheduler_lock = scheduler.lock();
		let cancellation_id = scheduler_lock.generate_cancellation_id();
		scheduler_lock.schedule_immediate_work(
			move |_, _| {
				if let Some(mut sub) = slot_for_work.lock().unwrap().take() {
					sub.unsubscribe();
				}
			},
			cancellation_id,
		);
	}

	let mut observable = EventObservable::<EdgeTestEvent>::new(event_target, scheduler);
	let destination = MockObserver::<EdgeTestEvent, Never>::default();
	let collector = destination.get_notification_collector();
	let shared_subscription = observable.subscribe(destination).into_shared();
	*subscription_slot.lock().unwrap() = Some(shared_subscription.clone());

	app.update();

	assert!(shared_subscription.is_closed());
	assert_eq!(app.world().entity_count(), entity_count_before_subscribe);
	let probe = app.world_mut().spawn_empty().id();
	assert_eq!(probe.generation(), event_target.generation());
	assert!(
		app.world()
			.get::<SubscriptionSatellites>(event_target)
			.is_none(),
	);

	app.world_mut().trigger(EdgeTestEvent {
		entity: event_target,
		value: 456,
	});
	app.update();

	collector.lock().assert_notifications(
		"event_observable - closed before immediate work runs",
		0,
		[SubscriberNotification::Unsubscribe],
		true,
	);
	assert!(
		app.world()
			.resource::<RxBevyExecutor<Update, Virtual>>()
			.is_empty(),
	);
}
