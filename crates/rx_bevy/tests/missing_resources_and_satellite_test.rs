use std::{
	sync::{
		Arc,
		atomic::{AtomicBool, AtomicUsize, Ordering},
	},
	time::Duration,
};

use bevy::prelude::*;
use bevy_ecs::system::SystemState;
use rx_bevy::prelude::*;
use rx_core_common::{SharedSubscription, SubscriberNotification};
use rx_core_testing::prelude::*;

#[path = "./common/warn_capture.rs"]
mod warn_capture;

use warn_capture::capture_warnings;

#[derive(Message, Clone, Debug, PartialEq)]
struct GuardTestMessage {
	value: usize,
}

#[test]
fn rx_plugin_should_update_without_manually_initializing_time() {
	let mut app = App::new();
	app.add_plugins(RxPlugin);

	app.update();

	assert!(app.world().contains_resource::<Time<Virtual>>());
}

#[test]
fn rx_scheduler_plugin_should_preserve_pre_inserted_time_resource() {
	let mut app = App::new();
	let mut custom_time = Time::<Virtual>::default();
	custom_time.advance_by(Duration::from_secs(5));
	app.insert_resource(custom_time);
	app.add_plugins((RxPlugin, RxSchedulerPlugin::<Update, Virtual>::default()));

	app.update();

	assert_eq!(
		app.world().resource::<Time<Virtual>>().elapsed(),
		Duration::from_secs(5),
	);
}

#[test]
fn rx_scheduler_plugin_should_initialize_its_clock_and_skip_tick_if_time_removed() {
	let mut app = App::new();
	app.add_plugins((RxPlugin, RxSchedulerPlugin::<Update, Real>::default()));

	app.update();
	assert!(app.world().contains_resource::<Time<Real>>());

	app.world_mut().remove_resource::<Time<Real>>();
	app.world_mut().remove_resource::<Time<Virtual>>();

	let ((), warnings) = capture_warnings(|| {
		app.update();
	});

	assert!(
		warnings
			.iter()
			.any(|msg| msg.contains("Time<Real>") && msg.contains("missing")),
		"expected warning for missing Time<Real>, got {warnings:?}",
	);
	assert!(
		warnings
			.iter()
			.any(|msg| msg.contains("Time<Virtual>") && msg.contains("missing")),
		"expected warning for missing Time<Virtual>, got {warnings:?}",
	);
}

#[test]
fn rx_executor_should_skip_tick_without_panicking_when_executor_resource_is_removed() {
	let mut app = App::new();
	app.add_plugins((RxPlugin, RxSchedulerPlugin::<Update, Virtual>::default()));

	app.world_mut()
		.remove_resource::<RxBevyExecutor<Update, Virtual>>();

	app.update();
}

#[test]
fn keyboard_observable_should_not_panic_when_button_input_resource_is_absent() {
	let mut app = App::new();
	app.add_plugins((RxPlugin, RxSchedulerPlugin::<Update, Virtual>::default()));

	let scheduler = SystemState::<RxSchedule<Update, Virtual>>::new(app.world_mut())
		.get(app.world())
		.unwrap()
		.handle();

	let destination = MockObserver::<KeyCode, Never>::default();
	let collector = destination.get_notification_collector();

	let mut observable = KeyboardObservable::new(
		KeyboardObservableOptions {
			emit: KeyboardObservableEmit::JustPressed,
		},
		scheduler,
	);

	let mut subscription = observable.subscribe(destination);

	app.update();
	app.update();

	collector
		.lock()
		.assert_is_empty("keyboard_observable - missing ButtonInput<KeyCode>");

	app.init_resource::<ButtonInput<KeyCode>>();
	app.world_mut()
		.resource_mut::<ButtonInput<KeyCode>>()
		.press(KeyCode::Space);
	app.update();

	subscription.unsubscribe();
	app.world_mut().remove_resource::<ButtonInput<KeyCode>>();
	app.update();

	collector.lock().assert_notifications(
		"keyboard_observable - recovers after resource insertion",
		0,
		[
			SubscriberNotification::Next(KeyCode::Space),
			SubscriberNotification::Unsubscribe,
		],
		true,
	);
	assert!(
		app.world()
			.resource::<RxBevyExecutor<Update, Virtual>>()
			.is_empty(),
	);
}

#[test]
fn message_observable_should_not_panic_when_messages_resource_is_absent() {
	let mut app = App::new();
	app.add_plugins((RxPlugin, RxSchedulerPlugin::<Update, Virtual>::default()));

	let scheduler = SystemState::<RxSchedule<Update, Virtual>>::new(app.world_mut())
		.get(app.world())
		.unwrap()
		.handle();

	let destination = MockObserver::<GuardTestMessage, Never>::default();
	let collector = destination.get_notification_collector();

	let mut observable = MessageObservable::<GuardTestMessage>::new(scheduler);
	let mut subscription = observable.subscribe(destination);

	app.update();
	app.update();

	collector
		.lock()
		.assert_is_empty("message_observable - missing Messages<M>");

	app.add_message::<GuardTestMessage>();
	app.world_mut().write_message(GuardTestMessage { value: 5 });
	app.update();

	subscription.unsubscribe();
	app.world_mut()
		.remove_resource::<Messages<GuardTestMessage>>();
	app.update();

	collector.lock().assert_notifications(
		"message_observable - recovers after add_message",
		0,
		[
			SubscriberNotification::Next(GuardTestMessage { value: 5 }),
			SubscriberNotification::Unsubscribe,
		],
		true,
	);
	assert!(
		app.world()
			.resource::<RxBevyExecutor<Update, Virtual>>()
			.is_empty(),
	);
}

#[test]
fn subscription_satellite_should_not_panic_when_subscription_component_is_removed_first() {
	let mut app = App::new();
	app.add_plugins((RxPlugin, RxSchedulerPlugin::<Update, Virtual>::default()));

	let host_entity = app.world_mut().spawn_empty().id();
	let subscription = SharedSubscription::default();
	let subscription_clone = subscription.clone();

	let satellite_entity = app
		.world_mut()
		.spawn(SubscriptionSatellite::new(host_entity, subscription))
		.id();
	app.update();

	app.world_mut()
		.entity_mut(satellite_entity)
		.remove::<SubscriptionComponent>();
	assert!(subscription_clone.is_closed());

	app.world_mut()
		.entity_mut(satellite_entity)
		.remove::<SubscriptionSatelliteOf>();
	app.update();

	assert!(app.world().get_entity(satellite_entity).is_ok());

	let satellite_to_despawn = app
		.world_mut()
		.spawn(SubscriptionSatellite::new(
			host_entity,
			SharedSubscription::default(),
		))
		.id();
	app.update();

	app.world_mut()
		.entity_mut(satellite_to_despawn)
		.remove::<SubscriptionComponent>();
	app.world_mut().despawn(satellite_to_despawn);
	app.update();

	assert!(app.world().get_entity(satellite_to_despawn).is_err());
}

#[test]
fn rx_schedule_should_compile_as_read_only_system_param_on_shared_world() {
	let mut app = App::new();
	app.add_plugins((RxPlugin, RxSchedulerPlugin::<Update, Virtual>::default()));

	let mut update_state = SystemState::<RxSchedule<Update, Virtual>>::new(app.world_mut());
	let mut despawn_state = SystemState::<RxScheduleDespawn>::new(app.world_mut());

	let shared_world: &World = app.world();
	let update_handle = update_state.get(shared_world).unwrap().handle();
	let _despawn_handle = despawn_state.get(shared_world).unwrap().handle();

	let executed = Arc::new(AtomicBool::new(false));
	let executed_work = executed.clone();
	{
		let mut scheduler = update_handle.lock();
		let cancellation_id = scheduler.generate_cancellation_id();
		scheduler.schedule_immediate_work(
			move |_, _| {
				executed_work.store(true, Ordering::Relaxed);
			},
			cancellation_id,
		);
	}

	let system_runs = Arc::new(AtomicUsize::new(0));
	let runs_a = system_runs.clone();
	let runs_b = system_runs.clone();
	app.add_systems(
		Update,
		(
			move |_schedule: RxSchedule<Update, Virtual>,
			      _executor: Res<RxBevyExecutor<Update, Virtual>>| {
				runs_a.fetch_add(1, Ordering::Relaxed);
			},
			move |_schedule_a: RxSchedule<Update, Virtual>,
			      _schedule_b: RxSchedule<Update, Virtual>| {
				runs_b.fetch_add(1, Ordering::Relaxed);
			},
		),
	);

	app.update();

	assert!(executed.load(Ordering::Relaxed));
	assert_eq!(system_runs.load(Ordering::Relaxed), 2);
}
