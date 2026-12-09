use std::cell::Cell;

use bevy::prelude::*;
use bevy_ecs::error::{BevyError, ErrorContext};
use rx_bevy::prelude::*;
use rx_core_testing::prelude::*;

thread_local! {
	static MISSED_SUBSCRIBE_COUNT: Cell<usize> = const { Cell::new(0) };
}

fn record_missed_subscribe(error: BevyError, _ctx: ErrorContext) {
	if error
		.downcast_ref::<SubscribeCommandMissed<usize, Never>>()
		.is_some()
	{
		MISSED_SUBSCRIBE_COUNT.with(|count| count.set(count.get() + 1));
	}
}

#[test]
fn should_cancel_pending_retry_cleanly_when_subscription_entity_is_manually_despawned() {
	MISSED_SUBSCRIBE_COUNT.with(|count| count.set(0));

	let destination = MockObserver::<usize>::default();
	let notifications = destination.get_notification_collector();

	let mut app = App::new();
	app.set_error_handler(record_missed_subscribe);
	app.init_resource::<Time<Virtual>>();
	app.add_plugins((RxPlugin, RxSchedulerPlugin::<Update, Virtual>::default()));

	let entity = app.world_mut().spawn_empty().id();
	let subscription_entity = app.world_mut().commands().subscribe(entity, destination);

	app.update();
	assert!(
		app.world().get_entity(subscription_entity).is_ok(),
		"subscription entity should remain alive while retry is pending"
	);

	app.world_mut().despawn(subscription_entity);

	let mut subject = PublishSubject::<usize>::default();
	app.world_mut()
		.entity_mut(entity)
		.insert(subject.clone().into_component());

	app.update();
	subject.next(99);

	notifications.lock().assert_notifications(
		"manual despawn before retry",
		0,
		[SubscriberNotification::Unsubscribe],
		true,
	);
	assert_eq!(MISSED_SUBSCRIBE_COUNT.with(Cell::get), 0);
}

#[test]
fn should_despawn_and_report_missed_immediately_when_retry_plugin_is_absent() {
	MISSED_SUBSCRIBE_COUNT.with(|count| count.set(0));

	let destination = MockObserver::<usize>::default();
	let notifications = destination.get_notification_collector();

	let mut app = App::new();
	app.set_error_handler(record_missed_subscribe);

	let entity = app.world_mut().spawn_empty().id();
	let subscription_entity = app.world_mut().commands().subscribe(entity, destination);

	app.update();

	assert!(
		app.world().get_entity(subscription_entity).is_err(),
		"subscription entity should be despawned immediately when SubscribesToRetry is missing"
	);
	assert_eq!(MISSED_SUBSCRIBE_COUNT.with(Cell::get), 1);
	notifications.lock().assert_notifications(
		"missing retry plugin",
		0,
		[SubscriberNotification::Unsubscribe],
		true,
	);
}

#[test]
fn should_deliver_signals_when_subscribed_in_update_and_observable_inserted_next_frame() {
	let destination = MockObserver::<usize>::default();
	let notifications = destination.get_notification_collector();

	let mut app = App::new();
	app.init_resource::<Time<Virtual>>();
	app.add_plugins((RxPlugin, RxSchedulerPlugin::<Update, Virtual>::default()));

	let entity = app.world_mut().spawn_empty().id();
	let destination_slot = std::sync::Mutex::new(Some(destination));
	let subscription_slot = std::sync::Arc::new(std::sync::Mutex::new(None));
	let subscription_slot_in_system = subscription_slot.clone();

	app.add_systems(Update, move |mut commands: Commands| {
		if let Some(dest) = destination_slot.lock().unwrap().take() {
			let sub_entity = commands.subscribe(entity, dest);
			*subscription_slot_in_system.lock().unwrap() = Some(sub_entity);
		}
	});

	app.update();
	let subscription_entity = subscription_slot
		.lock()
		.unwrap()
		.expect("system should have subscribed on frame 0");
	assert!(app.world().get_entity(subscription_entity).is_ok());
	assert!(
		app.world()
			.get::<SubscriptionComponent>(subscription_entity)
			.is_none()
	);

	let mut subject = PublishSubject::<usize>::default();
	app.world_mut()
		.entity_mut(entity)
		.insert(subject.clone().into_component());

	app.update();

	assert!(
		app.world()
			.get::<SubscriptionComponent>(subscription_entity)
			.is_some(),
		"SubscriptionComponent should be populated after retry succeeds"
	);
	assert!(
		app.world()
			.get::<UnfinishedSubscription>(subscription_entity)
			.is_none(),
		"UnfinishedSubscription should be removed after retry succeeds"
	);

	subject.next(123);
	notifications.lock().assert_notifications(
		"subscribe in Update then insert next frame",
		0,
		[SubscriberNotification::Next(123)],
		true,
	);
}

#[test]
fn should_despawn_and_report_missed_after_exhausting_retries() {
	MISSED_SUBSCRIBE_COUNT.with(|count| count.set(0));

	let destination = MockObserver::<usize>::default();
	let notifications = destination.get_notification_collector();

	let mut app = App::new();
	app.set_error_handler(record_missed_subscribe);
	app.init_resource::<Time<Virtual>>();
	app.add_plugins((RxPlugin, RxSchedulerPlugin::<Update, Virtual>::default()));

	let entity = app.world_mut().spawn_empty().id();
	let subscription_entity = app.world_mut().commands().subscribe(entity, destination);

	app.update();
	assert!(
		app.world().get_entity(subscription_entity).is_ok(),
		"subscription entity should remain alive while retries remain"
	);
	assert_eq!(MISSED_SUBSCRIBE_COUNT.with(Cell::get), 0);

	for _ in 0..SUBSCRIBE_COMMAND_MAX_RETRIES {
		app.update();
	}

	assert!(
		app.world().get_entity(subscription_entity).is_err(),
		"subscription entity should be despawned once retries exhaust"
	);
	assert!(app.world().get_entity(entity).is_ok());
	assert_eq!(MISSED_SUBSCRIBE_COUNT.with(Cell::get), 1);
	notifications.lock().assert_notifications(
		"exhausted retries",
		0,
		[SubscriberNotification::Unsubscribe],
		true,
	);
}

#[test]
fn should_not_double_unsubscribe_already_closed_destination_when_subscription_entity_is_despawned()
{
	MISSED_SUBSCRIBE_COUNT.with(|count| count.set(0));

	let mut destination = MockObserver::<usize>::default();
	let notifications = destination.get_notification_collector();
	destination.unsubscribe();

	let mut app = App::new();
	app.set_error_handler(record_missed_subscribe);
	app.init_resource::<Time<Virtual>>();
	app.add_plugins((RxPlugin, RxSchedulerPlugin::<Update, Virtual>::default()));

	let entity = app.world_mut().spawn_empty().id();
	let subscription_entity = app.world_mut().commands().subscribe(entity, destination);
	app.update();
	assert!(app.world().get_entity(subscription_entity).is_ok());

	app.world_mut().despawn(subscription_entity);
	app.update();

	notifications.lock().assert_notifications(
		"despawned subscription entity with already closed destination",
		0,
		[SubscriberNotification::Unsubscribe],
		true,
	);
	assert_eq!(MISSED_SUBSCRIBE_COUNT.with(Cell::get), 0);
}

#[test]
fn should_despawn_abandoned_unfinished_subscription_without_pending_retry() {
	let mut app = App::new();
	app.init_resource::<Time<Virtual>>();
	app.add_plugins((RxPlugin, RxSchedulerPlugin::<Update, Virtual>::default()));

	let subscription_entity = app.world_mut().spawn(UnfinishedSubscription).id();

	app.update();

	assert!(
		app.world().get_entity(subscription_entity).is_err(),
		"abandoned UnfinishedSubscription without PendingSubscribeRetry should be despawned in Last"
	);
}
