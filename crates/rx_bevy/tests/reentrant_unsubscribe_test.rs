use std::sync::{
	Arc, Mutex,
	atomic::{AtomicUsize, Ordering},
};

use bevy::prelude::*;
use bevy_ecs::system::SystemState;
use rx_bevy::prelude::*;
use rx_core_common::{SharedSubscription, SubscriberNotification};
use rx_core_testing::prelude::*;

#[derive(Message, Clone, Debug, PartialEq)]
struct ReentrantTestMessage {
	value: usize,
}

#[derive(Resource)]
struct ClosedCheckResource(usize);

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

fn schedule_unsubscribe_slot(
	scheduler: &SchedulerHandle<RxBevyScheduler>,
) -> Arc<Mutex<Option<SharedSubscription>>> {
	let subscription_slot: Arc<Mutex<Option<SharedSubscription>>> = Arc::new(Mutex::new(None));
	let subscription_slot_work = subscription_slot.clone();
	let mut scheduler_lock = scheduler.lock();
	let cancel_id = scheduler_lock.generate_cancellation_id();
	scheduler_lock.schedule_immediate_work(
		move |_, _| {
			if let Some(mut sub) = subscription_slot_work.lock().unwrap().take() {
				sub.unsubscribe();
			}
		},
		cancel_id,
	);
	subscription_slot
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

#[test]
fn keyboard_observable_should_stop_work_when_unsubscribed_by_earlier_work_in_same_tick() {
	let mut app = create_test_app();
	app.init_resource::<ButtonInput<KeyCode>>();
	let scheduler = scheduler_handle(&mut app);
	let subscription_slot = schedule_unsubscribe_slot(&scheduler);

	let destination = MockObserver::<KeyCode, Never>::default();
	let collector = destination.get_notification_collector();

	let mut observable = KeyboardObservable::new(
		KeyboardObservableOptions {
			emit: KeyboardObservableEmit::JustPressed,
		},
		scheduler,
	);
	let subscription = observable.subscribe(destination).into_shared();
	*subscription_slot.lock().unwrap() = Some(subscription.clone());

	app.world_mut()
		.resource_mut::<ButtonInput<KeyCode>>()
		.press(KeyCode::Space);
	app.update();

	assert!(subscription.is_closed());
	collector.lock().assert_notifications(
		"keyboard_observable - unsubscribed earlier in same tick",
		0,
		[SubscriberNotification::Unsubscribe],
		true,
	);
	assert!(
		app.world()
			.resource::<RxBevyExecutor<Update, Virtual>>()
			.is_empty(),
		"continuous work must exit when unsubscribed earlier in same tick",
	);
}

#[test]
fn resource_observable_should_stop_work_when_unsubscribed_by_earlier_work_in_same_tick() {
	let mut app = create_test_app();
	app.insert_resource(ClosedCheckResource(1));
	let scheduler = scheduler_handle(&mut app);
	let subscription_slot = schedule_unsubscribe_slot(&scheduler);

	let reader_calls = Arc::new(AtomicUsize::new(0));
	let reader_calls_clone = reader_calls.clone();

	let destination = MockObserver::<usize, Never>::default();
	let collector = destination.get_notification_collector();

	let mut observable = ResourceObservable::new(
		move |res: &ClosedCheckResource| {
			reader_calls_clone.fetch_add(1, Ordering::Relaxed);
			res.0
		},
		ResourceObservableOptions {
			trigger_on_is_added: true,
			trigger_on_is_changed: true,
		},
		scheduler,
	);
	let subscription = observable.subscribe(destination).into_shared();
	*subscription_slot.lock().unwrap() = Some(subscription.clone());

	app.world_mut().resource_mut::<ClosedCheckResource>().0 = 2;
	app.update();

	assert!(subscription.is_closed());
	assert_eq!(
		reader_calls.load(Ordering::Relaxed),
		0,
		"reader must not be invoked after same-tick unsubscribe",
	);
	collector.lock().assert_notifications(
		"resource_observable - unsubscribed earlier in same tick",
		0,
		[SubscriberNotification::Unsubscribe],
		true,
	);
	assert!(
		app.world()
			.resource::<RxBevyExecutor<Update, Virtual>>()
			.is_empty(),
		"continuous work must exit when unsubscribed earlier in same tick",
	);
}
