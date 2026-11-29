use std::sync::{Arc, Mutex};

use bevy::prelude::*;
use bevy_ecs::system::SystemState;
use rx_bevy::prelude::*;
use rx_core_common::{SharedSubscription, SubscriberNotification};
use rx_core_testing::prelude::*;

#[derive(Message, Clone, Debug, PartialEq)]
struct ReentrantTestMessage {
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
fn keyboard_observable_should_stop_immediately_on_reentrant_unsubscribe_in_tap_next() {
	let mut app = create_test_app();
	app.init_resource::<ButtonInput<KeyCode>>();
	let scheduler = scheduler_handle(&mut app);

	let subscription_slot: Arc<Mutex<Option<SharedSubscription>>> = Arc::new(Mutex::new(None));
	let subscription_slot_tap = subscription_slot.clone();
	let first_key_seen: Arc<Mutex<Option<KeyCode>>> = Arc::new(Mutex::new(None));
	let first_key_tap = first_key_seen.clone();

	let mut observable = KeyboardObservable::new(
		KeyboardObservableOptions {
			emit: KeyboardObservableEmit::JustPressed,
		},
		scheduler,
	)
	.tap_next(move |key| {
		first_key_tap.lock().unwrap().get_or_insert(*key);
		if let Some(mut sub) = subscription_slot_tap.lock().unwrap().take() {
			sub.unsubscribe();
		}
	});

	let destination = MockObserver::<KeyCode, Never>::default();
	let collector = destination.get_notification_collector();
	let subscription = observable.subscribe(destination).into_shared();
	*subscription_slot.lock().unwrap() = Some(subscription.clone());

	{
		let mut input = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
		input.press(KeyCode::KeyA);
		input.press(KeyCode::KeyB);
	}
	app.update();

	{
		let mut input = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
		input.clear_just_pressed(KeyCode::KeyA);
		input.clear_just_pressed(KeyCode::KeyB);
		input.press(KeyCode::KeyC);
	}
	app.update();

	let first_key = first_key_seen
		.lock()
		.unwrap()
		.expect("first pressed key should have been observed");
	assert!(first_key == KeyCode::KeyA || first_key == KeyCode::KeyB);
	assert!(subscription.is_closed());
	collector.lock().assert_notifications(
		"keyboard_observable - reentrant unsubscribe in tap_next",
		0,
		[
			SubscriberNotification::Next(first_key),
			SubscriberNotification::Unsubscribe,
		],
		true,
	);
	assert!(
		app.world()
			.resource::<RxBevyExecutor<Update, Virtual>>()
			.is_empty(),
		"continuous work must be removed from executor after reentrant unsubscribe",
	);
}

#[test]
fn message_observable_should_stop_immediately_on_reentrant_unsubscribe_in_tap_next() {
	let mut app = create_test_app();
	app.add_message::<ReentrantTestMessage>();
	let scheduler = scheduler_handle(&mut app);

	let subscription_slot: Arc<Mutex<Option<SharedSubscription>>> = Arc::new(Mutex::new(None));
	let subscription_slot_tap = subscription_slot.clone();

	let mut observable =
		MessageObservable::<ReentrantTestMessage>::new(scheduler).tap_next(move |_| {
			if let Some(mut sub) = subscription_slot_tap.lock().unwrap().take() {
				sub.unsubscribe();
			}
		});

	let destination = MockObserver::<ReentrantTestMessage, Never>::default();
	let collector = destination.get_notification_collector();
	let subscription = observable.subscribe(destination).into_shared();
	*subscription_slot.lock().unwrap() = Some(subscription.clone());

	app.world_mut()
		.write_message(ReentrantTestMessage { value: 1 });
	app.world_mut()
		.write_message(ReentrantTestMessage { value: 2 });
	app.update();

	app.world_mut()
		.write_message(ReentrantTestMessage { value: 3 });
	app.update();

	assert!(subscription.is_closed());
	collector.lock().assert_notifications(
		"message_observable - reentrant unsubscribe in tap_next",
		0,
		[
			SubscriberNotification::Next(ReentrantTestMessage { value: 1 }),
			SubscriberNotification::Unsubscribe,
		],
		true,
	);
	assert!(
		app.world()
			.resource::<RxBevyExecutor<Update, Virtual>>()
			.is_empty(),
		"continuous work must be removed from executor after reentrant unsubscribe",
	);
}
