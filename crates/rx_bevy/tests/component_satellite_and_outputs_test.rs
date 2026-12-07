use bevy::prelude::*;
use bevy_ecs::system::SystemState;
use rx_bevy::prelude::*;
use rx_core_testing::prelude::*;

fn create_test_app() -> App {
	let mut app = App::new();
	app.add_plugins((RxPlugin, RxSchedulerPlugin::<Update, Virtual>::default()));
	app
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
fn should_not_panic_or_leak_satellites_when_observable_component_despawns_or_removes_in_same_flush()
{
	let mut app = create_test_app();

	{
		let mut commands = app.world_mut().commands();
		let entity = commands
			.spawn(JustObservable::new(1_usize).into_component())
			.id();
		commands.entity(entity).despawn();
	}
	app.update();

	assert_eq!(
		count_subscribe_satellites::<JustObservable<usize>>(app.world_mut()),
		0,
		"same-flush spawn and despawn should leave zero observable satellites",
	);

	app.add_observer(
		|add: On<Add<ObservableComponent<JustObservable<usize>>>>, mut commands: Commands| {
			commands.entity(add.entity).despawn();
		},
	);

	let despawned_in_add = app
		.world_mut()
		.spawn(JustObservable::new(2_usize).into_component())
		.id();
	app.update();

	assert!(app.world().get_entity(despawned_in_add).is_err());
	assert_eq!(
		count_subscribe_satellites::<JustObservable<usize>>(app.world_mut()),
		0,
		"entity despawned before deferred satellite spawn should leave zero satellites",
	);

	let mut remove_app = create_test_app();
	remove_app.add_observer(
		|add: On<Add<ObservableComponent<JustObservable<usize>>>>, mut commands: Commands| {
			commands
				.entity(add.entity)
				.remove::<ObservableComponent<JustObservable<usize>>>();
		},
	);

	let stripped_entity = remove_app
		.world_mut()
		.spawn(JustObservable::new(3_usize).into_component())
		.id();
	remove_app.update();

	assert!(remove_app.world().get_entity(stripped_entity).is_ok());
	assert_eq!(
		count_subscribe_satellites::<JustObservable<usize>>(remove_app.world_mut()),
		0,
		"component removed before deferred satellite spawn should leave zero satellites",
	);
	assert!(
		remove_app
			.world()
			.get::<ObservableOutputs<usize, Never>>(stripped_entity)
			.is_none(),
	);
}

#[test]
fn should_not_panic_or_leak_satellites_when_subject_component_despawns_in_same_flush() {
	let mut app = create_test_app();

	{
		let mut commands = app.world_mut().commands();
		let entity = commands
			.spawn(SubjectComponent::new(PublishSubject::<usize>::default()))
			.id();
		commands.entity(entity).despawn();
	}
	app.update();

	assert_eq!(
		count_subscribe_satellites::<PublishSubject<usize>>(app.world_mut()),
		0,
	);
	assert_eq!(
		count_signal_satellites::<PublishSubject<usize>>(app.world_mut()),
		0,
	);

	app.add_observer(
		|add: On<Add<SubjectComponent<PublishSubject<usize>>>>, mut commands: Commands| {
			commands.entity(add.entity).despawn();
		},
	);

	let subject = PublishSubject::<usize>::default();
	let despawned_in_add = app
		.world_mut()
		.spawn(SubjectComponent::new(subject.clone()))
		.id();
	app.update();

	assert!(app.world().get_entity(despawned_in_add).is_err());
	assert!(subject.is_closed());
	assert_eq!(
		count_subscribe_satellites::<PublishSubject<usize>>(app.world_mut()),
		0,
	);
	assert_eq!(
		count_signal_satellites::<PublishSubject<usize>>(app.world_mut()),
		0,
	);
}

#[test]
fn should_preserve_observable_outputs_while_sibling_observable_with_same_outputs_remains() {
	let mut app = create_test_app();

	let mut subject = PublishSubject::<usize>::default();
	let entity = app
		.world_mut()
		.spawn((
			JustObservable::new(1_usize).into_component(),
			SubjectComponent::new(subject.clone()),
		))
		.id();
	app.update();

	assert_eq!(
		app.world()
			.get::<ErasedSubscribeObservers<usize, Never>>(entity)
			.map(|observers| observers.len()),
		Some(2),
	);

	app.world_mut()
		.entity_mut(entity)
		.remove::<ObservableComponent<JustObservable<usize>>>();
	app.update();

	assert!(
		app.world()
			.get::<ObservableOutputs<usize, Never>>(entity)
			.is_some(),
		"ObservableOutputs should remain while another matching observable is still on the entity",
	);
	assert_eq!(
		app.world()
			.get::<ErasedSubscribeObservers<usize, Never>>(entity)
			.map(|observers| observers.len()),
		Some(1),
	);

	let destination = MockObserver::<usize>::default();
	let collector = destination.get_notification_collector();

	let mut query_state =
		SystemState::<ObservableQuery<'_, '_, usize, Never>>::new(app.world_mut());
	let mut observable_query = query_state.get_mut(app.world_mut()).unwrap();
	let subscription_entity = observable_query
		.try_subscribe_to(entity, destination)
		.expect("ObservableQuery should still subscribe to the remaining sibling observable");
	query_state.apply(app.world_mut());
	app.update();

	assert!(app.world().get_entity(subscription_entity).is_ok());

	subject.next(77);
	app.update();

	collector.lock().assert_notifications(
		"observable_query - sibling remains",
		0,
		[SubscriberNotification::Next(77)],
		true,
	);

	app.world_mut()
		.entity_mut(entity)
		.remove::<SubjectComponent<PublishSubject<usize>>>();
	app.update();

	assert!(
		app.world()
			.get::<ObservableOutputs<usize, Never>>(entity)
			.is_none(),
		"ObservableOutputs should be removed once the last matching observable is removed",
	);

	let mut observable_query = query_state.get_mut(app.world_mut()).unwrap();
	let result = observable_query.try_subscribe_to(entity, MockObserver::<usize>::default());
	query_state.apply(app.world_mut());

	assert!(matches!(
		result,
		Err(SubscribeError::NotAnObservable(_, target)) if target == entity
	));
}

#[test]
fn should_keep_observable_outputs_when_sibling_removed_in_on_add_observer() {
	let mut app = create_test_app();
	app.add_observer(
		|add: On<Add<ObservableComponent<JustObservable<usize>>>>, mut commands: Commands| {
			commands
				.entity(add.entity)
				.remove::<ObservableComponent<JustObservable<usize>>>();
		},
	);

	let mut subject = PublishSubject::<usize>::default();
	let entity = app
		.world_mut()
		.spawn((
			JustObservable::new(1_usize).into_component(),
			SubjectComponent::new(subject.clone()),
		))
		.id();
	app.update();

	assert_eq!(
		count_subscribe_satellites::<JustObservable<usize>>(app.world_mut()),
		0,
	);
	assert!(
		app.world()
			.get::<ObservableOutputs<usize, Never>>(entity)
			.is_some(),
		"ObservableOutputs must remain for the surviving sibling SubjectComponent",
	);

	let destination = MockObserver::<usize>::default();
	let collector = destination.get_notification_collector();
	let mut query_state =
		SystemState::<ObservableQuery<'_, '_, usize, Never>>::new(app.world_mut());
	let mut observable_query = query_state.get_mut(app.world_mut()).unwrap();
	let subscription_entity = observable_query
		.try_subscribe_to(entity, destination)
		.expect("ObservableQuery should subscribe to surviving SubjectComponent");
	query_state.apply(app.world_mut());
	app.update();

	assert!(app.world().get_entity(subscription_entity).is_ok());

	subject.next(91);
	app.update();

	collector.lock().assert_notifications(
		"observable_query - sibling removed in On<Add>",
		0,
		[SubscriberNotification::Next(91)],
		true,
	);
}

#[test]
fn should_keep_observable_outputs_when_subject_sibling_removed_in_on_add_observer() {
	let mut app = create_test_app();
	app.add_observer(
		|add: On<Add<SubjectComponent<PublishSubject<usize>>>>, mut commands: Commands| {
			commands
				.entity(add.entity)
				.remove::<SubjectComponent<PublishSubject<usize>>>();
		},
	);

	let entity = app
		.world_mut()
		.spawn((
			SubjectComponent::new(PublishSubject::<usize>::default()),
			JustObservable::new(42_usize).into_component(),
		))
		.id();
	app.update();

	assert_eq!(
		count_subscribe_satellites::<PublishSubject<usize>>(app.world_mut()),
		0,
	);
	assert_eq!(
		count_subscribe_satellites::<JustObservable<usize>>(app.world_mut()),
		1,
	);
	assert!(
		app.world()
			.get::<ObservableOutputs<usize, Never>>(entity)
			.is_some(),
		"ObservableOutputs must remain for the surviving sibling ObservableComponent",
	);

	let destination = MockObserver::<usize>::default();
	let collector = destination.get_notification_collector();
	let mut query_state =
		SystemState::<ObservableQuery<'_, '_, usize, Never>>::new(app.world_mut());
	let mut observable_query = query_state.get_mut(app.world_mut()).unwrap();
	let _subscription = observable_query
		.try_subscribe_to(entity, destination)
		.expect("ObservableQuery should subscribe to surviving ObservableComponent");
	query_state.apply(app.world_mut());
	app.update();

	collector.lock().assert_notifications(
		"observable_query - subject sibling removed in On<Add>",
		0,
		[
			SubscriberNotification::Next(42),
			SubscriberNotification::Complete,
		],
		true,
	);
}
