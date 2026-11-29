use std::sync::{
	Arc,
	atomic::{AtomicBool, Ordering},
};

use bevy::prelude::*;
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
fn observable_component_reinserted_in_on_discard_keeps_tracking_components_and_satellites() {
	let mut app = create_test_app();
	let reinserted = Arc::new(AtomicBool::new(false));
	let reinserted_flag = reinserted.clone();
	let mut subject_2 = PublishSubject::<usize>::default();
	let replacement = subject_2.clone();

	app.add_observer(
		move |discard: On<Discard<ObservableComponent<PublishSubject<usize>>>>,
		      mut commands: Commands| {
			if !reinserted_flag.swap(true, Ordering::Relaxed) {
				commands
					.entity(discard.entity)
					.insert(ObservableComponent::new(replacement.clone()));
			}
		},
	);

	let entity = app
		.world_mut()
		.spawn(ObservableComponent::new(PublishSubject::<usize>::default()))
		.id();
	app.update();

	let old_satellite = **app
		.world()
		.get::<SubscribeObserverRef<PublishSubject<usize>>>(entity)
		.expect("initial observable component should have a subscribe satellite");

	app.world_mut()
		.entity_mut(entity)
		.remove::<ObservableComponent<PublishSubject<usize>>>();
	app.update();

	assert!(reinserted.load(Ordering::Relaxed));
	assert!(app.world().get_entity(old_satellite).is_err());
	assert!(
		app.world()
			.get::<SubscribeObserverRef<PublishSubject<usize>>>(entity)
			.is_some(),
		"reinserted ObservableComponent must have an active SubscribeObserverRef",
	);
	assert!(
		app.world()
			.get::<ObservableSubscriptions<PublishSubject<usize>>>(entity)
			.is_some(),
		"reinserted ObservableComponent must keep ObservableSubscriptions",
	);
	assert!(
		app.world()
			.get::<ObservableOutputs<usize, Never>>(entity)
			.is_some(),
		"reinserted ObservableComponent must keep ObservableOutputs",
	);
	assert_eq!(
		count_subscribe_satellites::<PublishSubject<usize>>(app.world_mut()),
		1,
	);

	let destination = MockObserver::<usize>::default();
	let collector = destination.get_notification_collector();
	let _subscription = app.world_mut().commands().subscribe(entity, destination);
	app.update();

	subject_2.next(66);
	app.update();

	collector.lock().assert_notifications(
		"observable_component - reinserted in On<Discard>",
		0,
		[SubscriberNotification::Next(66)],
		true,
	);

	app.world_mut()
		.entity_mut(entity)
		.remove::<ObservableComponent<PublishSubject<usize>>>();
	app.update();

	assert_eq!(
		count_subscribe_satellites::<PublishSubject<usize>>(app.world_mut()),
		0,
		"removing the reinserted ObservableComponent must leave zero satellites",
	);
}

#[test]
fn subject_component_reinserted_in_on_discard_keeps_tracking_components_and_satellites() {
	let mut app = create_test_app();
	let reinserted = Arc::new(AtomicBool::new(false));
	let reinserted_flag = reinserted.clone();
	let subject_1 = PublishSubject::<usize>::default();
	let subject_2 = PublishSubject::<usize>::default();
	let replacement = subject_2.clone();

	app.add_observer(
		move |discard: On<Discard<SubjectComponent<PublishSubject<usize>>>>,
		      mut commands: Commands| {
			if !reinserted_flag.swap(true, Ordering::Relaxed) {
				commands
					.entity(discard.entity)
					.insert(SubjectComponent::new(replacement.clone()));
			}
		},
	);

	let entity = app
		.world_mut()
		.spawn(SubjectComponent::new(subject_1.clone()))
		.id();
	app.update();

	let old_sub_satellite = **app
		.world()
		.get::<SubscribeObserverRef<PublishSubject<usize>>>(entity)
		.expect("initial subject component should have a subscribe satellite");
	let old_sig_satellite = **app
		.world()
		.get::<SignalObserverRef<PublishSubject<usize>>>(entity)
		.expect("initial subject component should have a signal satellite");

	app.world_mut()
		.entity_mut(entity)
		.remove::<SubjectComponent<PublishSubject<usize>>>();
	app.update();

	assert!(reinserted.load(Ordering::Relaxed));
	assert!(subject_1.is_closed());
	assert!(!subject_2.is_closed());
	assert!(app.world().get_entity(old_sub_satellite).is_err());
	assert!(app.world().get_entity(old_sig_satellite).is_err());
	assert!(
		app.world()
			.get::<SubscribeObserverRef<PublishSubject<usize>>>(entity)
			.is_some(),
		"reinserted SubjectComponent must have an active SubscribeObserverRef",
	);
	assert!(
		app.world()
			.get::<SignalObserverRef<PublishSubject<usize>>>(entity)
			.is_some(),
		"reinserted SubjectComponent must have an active SignalObserverRef",
	);
	assert!(
		app.world()
			.get::<ObservableSubscriptions<PublishSubject<usize>>>(entity)
			.is_some(),
		"reinserted SubjectComponent must keep ObservableSubscriptions",
	);
	assert!(
		app.world()
			.get::<ObservableOutputs<usize, Never>>(entity)
			.is_some(),
		"reinserted SubjectComponent must keep ObservableOutputs",
	);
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
	let _subscription = app.world_mut().commands().subscribe(entity, destination);
	app.update();

	app.world_mut()
		.commands()
		.entity(entity)
		.trigger(|target| RxSignal::<usize, Never>::new_next(99, target));
	app.update();

	collector.lock().assert_notifications(
		"subject_component - reinserted in On<Discard>",
		0,
		[SubscriberNotification::Next(99)],
		true,
	);

	app.world_mut()
		.entity_mut(entity)
		.remove::<SubjectComponent<PublishSubject<usize>>>();
	app.update();

	assert!(subject_2.is_closed());
	assert_eq!(
		count_subscribe_satellites::<PublishSubject<usize>>(app.world_mut()),
		0,
	);
	assert_eq!(
		count_signal_satellites::<PublishSubject<usize>>(app.world_mut()),
		0,
	);
}
