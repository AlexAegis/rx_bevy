use bevy::prelude::*;
use bevy_ecs::system::SystemState;
use rx_bevy::prelude::*;
use rx_core_testing::prelude::*;

#[path = "./utilities.rs"]
mod utilities;

use utilities::*;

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

fn count_subscribe_satellites<O>(world: &mut World) -> usize
where
	O: 'static + Observable + Send + Sync,
{
	world.query::<&SubscribeObserverOf<O>>().iter(world).count()
}

fn count_signal_satellites<S>(world: &mut World) -> usize
where
	S: 'static + RxObserver + Send + Sync,
{
	world.query::<&SignalObserverOf<S>>().iter(world).count()
}

#[test]
fn should_replace_observable_component_without_leaking_satellites_or_errors() {
	let mut app = create_test_app();

	let mut subject_1 = PublishSubject::<usize>::default();
	let mut subject_2 = PublishSubject::<usize>::default();
	let mut subject_3 = PublishSubject::<usize>::default();

	let observable_entity = app
		.world_mut()
		.spawn(ObservableComponent::new(subject_1.clone()))
		.id();
	app.update();

	let satellite_1 = **app
		.world()
		.get::<SubscribeObserverRef<PublishSubject<usize>>>(observable_entity)
		.expect("initial observable component should attach a subscribe satellite");

	app.world_mut()
		.entity_mut(observable_entity)
		.insert(ObservableComponent::new(subject_2.clone()));
	app.update();

	assert!(app.world().get_entity(satellite_1).is_err());
	assert_eq!(
		count_subscribe_satellites::<PublishSubject<usize>>(app.world_mut()),
		1,
	);
	assert_eq!(
		app.world()
			.get::<ErasedSubscribeObservers<usize, Never>>(observable_entity)
			.map(|observers| observers.len()),
		Some(1),
	);

	let destination_2 = MockObserver::<usize>::default();
	let collector_2 = destination_2.get_notification_collector();
	let subscription_2 = app
		.world_mut()
		.commands()
		.subscribe(observable_entity, destination_2);
	app.update();

	assert!(app.world().get_entity(subscription_2).is_ok());

	subject_1.next(10);
	subject_2.next(20);
	app.update();

	collector_2.lock().assert_notifications(
		"observable_component - after replace",
		0,
		[SubscriberNotification::Next(20)],
		true,
	);

	let destination_3 = MockObserver::<usize>::default();
	let collector_3 = destination_3.get_notification_collector();
	{
		let mut commands = app.world_mut().commands();
		commands
			.entity(observable_entity)
			.insert(ObservableComponent::new(subject_3.clone()));
		let _ = commands.subscribe(observable_entity, destination_3);
	}
	app.update();

	assert_eq!(
		count_subscribe_satellites::<PublishSubject<usize>>(app.world_mut()),
		1,
	);

	subject_2.next(21);
	subject_3.next(30);
	app.update();

	collector_3.lock().assert_notifications(
		"observable_component - same-flush replace and subscribe",
		0,
		[SubscriberNotification::Next(30)],
		true,
	);
}

#[test]
fn should_replace_subject_component_unsubscribing_old_subject_and_replacing_satellites() {
	let mut app = create_test_app();
	let scheduler = scheduler_handle(&mut app);

	let mut subject_1 = PublishSubject::<usize>::default();
	let subject_2 = PublishSubject::<usize>::default();

	let subject_entity = app
		.world_mut()
		.spawn(SubjectComponent::new(subject_1.clone()))
		.id();
	app.update();

	let sub_satellite_1 = **app
		.world()
		.get::<SubscribeObserverRef<PublishSubject<usize>>>(subject_entity)
		.expect("initial subject component should attach a subscribe satellite");
	let sig_satellite_1 = **app
		.world()
		.get::<SignalObserverRef<PublishSubject<usize>>>(subject_entity)
		.expect("initial subject component should attach a signal satellite");

	let destination_1 = MockObserver::<usize>::default();
	let collector_1 = destination_1.get_notification_collector();
	let _subscription_1 = app
		.world_mut()
		.commands()
		.subscribe(subject_entity, destination_1);
	app.update();

	subject_1.next(1);
	app.update();

	app.world_mut()
		.entity_mut(subject_entity)
		.insert(SubjectComponent::new(subject_2.clone()));
	app.update();

	assert!(subject_1.is_closed());
	assert!(app.world().get_entity(sub_satellite_1).is_err());
	assert!(app.world().get_entity(sig_satellite_1).is_err());
	assert_eq!(
		count_subscribe_satellites::<PublishSubject<usize>>(app.world_mut()),
		1,
	);
	assert_eq!(
		count_signal_satellites::<PublishSubject<usize>>(app.world_mut()),
		1,
	);

	collector_1.lock().assert_notifications(
		"subject_component - old subject closed on replace",
		0,
		[
			SubscriberNotification::Next(1),
			SubscriberNotification::Unsubscribe,
		],
		true,
	);

	let notifications_2 = NotificationCollector::default();
	let destination_entity_2 = app
		.world_mut()
		.spawn_empty()
		.observe(collect_notifications_into::<usize, Never>(
			notifications_2.clone(),
		))
		.id();
	let destination_2 = EntityDestination::<usize>::new(destination_entity_2, scheduler);
	let subscription_2 = app
		.world_mut()
		.commands()
		.subscribe(subject_entity, destination_2);
	app.update();

	assert!(app.world().get_entity(subscription_2).is_ok());

	app.world_mut()
		.commands()
		.entity(subject_entity)
		.trigger(|entity| RxSignal::<usize, Never>::new_next(42, entity));
	app.update();

	notifications_2.lock().assert_notifications(
		"subject_component - single delivery after replace",
		0,
		[SubscriberNotification::Next(42)],
		true,
	);
}

#[test]
fn should_deduplicate_satellites_when_replaced_twice_before_initial_flush() {
	let mut app = create_test_app();

	let subject_1 = PublishSubject::<usize>::default();
	let subject_2 = PublishSubject::<usize>::default();
	let replacement = subject_2.clone();

	app.add_observer(
		move |add: On<Add<SubjectComponent<PublishSubject<usize>>>>, mut commands: Commands| {
			commands
				.entity(add.entity)
				.insert(SubjectComponent::new(replacement.clone()));
		},
	);

	let subject_entity = app
		.world_mut()
		.spawn(SubjectComponent::new(subject_1.clone()))
		.id();
	app.update();

	assert!(subject_1.is_closed());
	assert!(!subject_2.is_closed());
	assert_eq!(
		count_subscribe_satellites::<PublishSubject<usize>>(app.world_mut()),
		1,
	);
	assert_eq!(
		count_signal_satellites::<PublishSubject<usize>>(app.world_mut()),
		1,
	);

	let destination = MockObserver::<usize>::default();
	let collector = destination.get_notification_collector();
	let _subscription = app
		.world_mut()
		.commands()
		.subscribe(subject_entity, destination);
	app.update();

	app.world_mut()
		.commands()
		.entity(subject_entity)
		.trigger(|entity| RxSignal::<usize, Never>::new_next(9, entity));
	app.update();

	collector.lock().assert_notifications(
		"subject_component - double insert before initial flush",
		0,
		[SubscriberNotification::Next(9)],
		true,
	);
}
