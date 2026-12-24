use rx_core::prelude::*;
use rx_core_testing::prelude::*;

type Source = PublishSubject<usize, &'static str>;

fn act_on_source_inside_next<Action>(
	source: &Source,
	mut action: Action,
) -> impl SubscriptionLike + use<Action>
where
	Action: 'static + FnMut(&mut Source) + Send + Sync,
{
	let mut source_in_next = source.clone();
	source.clone().subscribe(FnObserver::new(
		move |_: usize| action(&mut source_in_next),
		|_: &'static str| {},
		|| {},
	))
}

fn merge_inner(
	source: &Source,
	inner: &Source,
	destination: MockObserver<usize, &'static str>,
) -> impl SubscriptionWithTeardown + use<> {
	let inner = inner.clone();
	source
		.clone()
		.merge_map(move |_| inner.clone(), usize::MAX, |error| error)
		.subscribe(destination)
}

#[test]
fn should_keep_inner_subscriptions_when_completed_inside_next() {
	let mut source = Source::default();
	let mut inner = Source::default();
	let destination = MockObserver::default();
	let notifications = destination.get_notification_collector();

	let _merged = merge_inner(&source, &inner, destination);
	let _completing = act_on_source_inside_next(&source, |source| source.complete());

	source.next(0);
	inner.next(1);
	inner.next(2);
	inner.complete();

	notifications.lock().assert_notifications(
		"merge_map",
		0,
		[
			SubscriberNotification::Next(1),
			SubscriberNotification::Next(2),
			SubscriberNotification::Complete,
		],
		true,
	);
}

#[test]
fn should_keep_the_replacement_of_catch_when_errored_inside_next() {
	let mut source = Source::default();
	let mut replacement = Source::default();
	let replacement_for_catch = replacement.clone();
	let destination = MockObserver::default();
	let notifications = destination.get_notification_collector();

	let _caught = source
		.clone()
		.catch(move |_| replacement_for_catch)
		.subscribe(destination);
	let _erroring = act_on_source_inside_next(&source, |source| source.error("error"));

	source.next(0);
	replacement.next(1);
	replacement.complete();

	notifications.lock().assert_notifications(
		"catch",
		0,
		[
			SubscriberNotification::Next(0),
			SubscriberNotification::Next(1),
			SubscriberNotification::Complete,
		],
		true,
	);
}

#[test]
fn should_unsubscribe_open_subscribers_when_completed_then_unsubscribed_inside_next() {
	let mut source = Source::default();
	let mut inner = Source::default();
	let destination = MockObserver::default();
	let notifications = destination.get_notification_collector();

	let _merged = merge_inner(&source, &inner, destination);
	let _closing = act_on_source_inside_next(&source, |source| {
		source.complete();
		source.unsubscribe();
	});

	source.next(0);
	inner.next(1);

	notifications.lock().assert_notifications(
		"merge_map",
		0,
		[SubscriberNotification::Unsubscribe],
		true,
	);
}

#[test]
fn should_unsubscribe_one_open_subscriber_after_completing_inside_next() {
	let mut source = Source::default();
	let mut inner = Source::default();
	let destination = MockObserver::default();
	let notifications = destination.get_notification_collector();

	let mut merged = merge_inner(&source, &inner, destination);
	let _closing = act_on_source_inside_next(&source, move |source| {
		source.complete();
		merged.unsubscribe();
	});

	source.next(0);
	inner.next(1);

	notifications.lock().assert_notifications(
		"merge_map",
		0,
		[SubscriberNotification::Unsubscribe],
		true,
	);
}

#[test]
fn should_unsubscribe_open_subscribers_from_a_teardown_after_completing_inside_next() {
	let mut source = Source::default();
	let mut inner = Source::default();
	let destination = MockObserver::default();
	let notifications = destination.get_notification_collector();

	let mut first = merge_inner(&source, &inner, MockObserver::default());
	let _second = merge_inner(&source, &inner, destination);
	let _completing = act_on_source_inside_next(&source, |source| source.complete());
	let mut source_in_teardown = source.clone();
	first.add_fn(move || source_in_teardown.unsubscribe());

	source.next(0);
	first.unsubscribe();
	inner.next(1);

	notifications.lock().assert_notifications(
		"merge_map",
		0,
		[SubscriberNotification::Unsubscribe],
		true,
	);
}

#[test]
fn should_unsubscribe_one_open_subscriber_from_a_teardown_after_completing_inside_next() {
	let mut source = Source::default();
	let mut inner = Source::default();
	let destination = MockObserver::default();
	let notifications = destination.get_notification_collector();

	let mut first = merge_inner(&source, &inner, MockObserver::default());
	let mut second = merge_inner(&source, &inner, destination);
	let _completing = act_on_source_inside_next(&source, |source| source.complete());
	first.add_fn(move || second.unsubscribe());

	source.next(0);
	first.unsubscribe();
	inner.next(1);

	notifications.lock().assert_notifications(
		"merge_map",
		0,
		[SubscriberNotification::Unsubscribe],
		true,
	);
}
