use rx_core::prelude::*;
use rx_core_testing::prelude::*;

fn complete_then_unsubscribe_on<Destination>(
	mut trigger: PublishSubject<()>,
	mut shared: SharedSubscriber<Destination>,
) -> impl SubscriptionLike
where
	Destination: 'static + Subscriber,
{
	trigger.subscribe(FnObserver::new(
		move |()| {
			shared.complete();
			shared.unsubscribe();
		},
		|_: Never| {},
		|| {},
	))
}

#[test]
fn should_unsubscribe_a_destination_that_a_deferred_complete_left_open() {
	let mut inner = PublishSubject::<usize>::default();
	let inner_for_mapper = inner.clone();
	let destination = MockObserver::<usize>::default();
	let notifications = destination.get_notification_collector();

	let trigger = PublishSubject::<()>::default();
	let mut trigger_in_next = trigger.clone();
	let mut shared = SharedSubscriber::new(
		MergeMapOperator::new(
			move |_: usize| {
				trigger_in_next.next(());
				inner_for_mapper.clone()
			},
			|error: Never| error,
			usize::MAX,
		)
		.operator_subscribe(destination),
	);
	let _closing = complete_then_unsubscribe_on(trigger, shared.clone());

	shared.next(0);
	inner.next(1);

	notifications.lock().assert_notifications(
		"merge_map",
		0,
		[SubscriberNotification::Unsubscribe],
		true,
	);
}

#[test]
fn should_not_unsubscribe_a_destination_that_a_deferred_complete_closed() {
	let destination = MockObserver::<usize>::default();
	let notifications = destination.get_notification_collector();

	let trigger = PublishSubject::<()>::default();
	let mut trigger_in_next = trigger.clone();
	let mut shared = SharedSubscriber::new(
		TapNextOperator::new(move |_: &usize| trigger_in_next.next(()))
			.operator_subscribe(destination),
	);
	let _closing = complete_then_unsubscribe_on(trigger, shared.clone());

	shared.next(0);

	notifications.lock().assert_notifications(
		"tap_next",
		0,
		[
			SubscriberNotification::Next(0),
			SubscriberNotification::Complete,
		],
		true,
	);
}
