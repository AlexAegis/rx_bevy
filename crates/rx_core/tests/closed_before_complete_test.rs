use rx_core::prelude::*;
use rx_core_operator_first::FirstOperatorError;
use rx_core_testing::prelude::*;

struct UnsubscribeOnNextSubscriber<T, E>
where
	T: Signal,
	E: Signal,
{
	inner: MockObserver<T, E>,
}

impl<T, E> WithPrimaryCategory for UnsubscribeOnNextSubscriber<T, E>
where
	T: Signal,
	E: Signal,
{
	type PrimaryCategory = PrimaryCategorySubscriber;
}

impl<T, E> ObserverInput for UnsubscribeOnNextSubscriber<T, E>
where
	T: Signal,
	E: Signal,
{
	type In = T;
	type InError = E;
}

impl<T, E> ObserverUpgradesToSelf for UnsubscribeOnNextSubscriber<T, E>
where
	T: Signal,
	E: Signal,
{
}

impl<T, E> RxObserver for UnsubscribeOnNextSubscriber<T, E>
where
	T: Signal,
	E: Signal,
{
	fn next(&mut self, next: Self::In) {
		self.inner.next(next);
		self.inner.unsubscribe();
	}

	fn error(&mut self, error: Self::InError) {
		self.inner.error(error);
	}

	fn complete(&mut self) {
		self.inner.complete();
	}
}

impl<T, E> SubscriptionLike for UnsubscribeOnNextSubscriber<T, E>
where
	T: Signal,
	E: Signal,
{
	fn is_closed(&self) -> bool {
		self.inner.is_closed()
	}

	fn unsubscribe(&mut self) {
		self.inner.unsubscribe();
	}
}

impl<T, E> TeardownCollection for UnsubscribeOnNextSubscriber<T, E>
where
	T: Signal,
	E: Signal,
{
	fn add_teardown(&mut self, teardown: Teardown) {
		self.inner.add_teardown(teardown);
	}
}

fn make_unsubscribe_on_next_destination<T, E>() -> (
	NotificationCollector<T, E>,
	UnsubscribeOnNextSubscriber<T, E>,
)
where
	T: Signal,
	E: Signal,
{
	let mock = MockObserver::<T, E>::default();
	let collector = mock.get_notification_collector();
	(collector, UnsubscribeOnNextSubscriber { inner: mock })
}

fn assert_no_post_close_after_unsubscribe<T, E>(collector: &NotificationCollector<T, E>)
where
	T: Signal + PartialEq + std::fmt::Debug,
	E: Signal + PartialEq + std::fmt::Debug,
{
	let locked = collector.lock();
	assert_eq!(locked.len(), 2);
	assert!(matches!(
		locked.nth_notification(0),
		SubscriberNotification::Next(_)
	));
	assert_eq!(
		locked.nth_notification(1),
		&SubscriberNotification::Unsubscribe
	);
	assert!(locked.nothing_happened_after_closed());
	assert_eq!(locked.count_all_observed_completes(), 0);
}

fn assert_no_post_close_or_double_complete<T, E>(collector: &NotificationCollector<T, E>)
where
	T: Signal + PartialEq + std::fmt::Debug,
	E: Signal + PartialEq + std::fmt::Debug,
{
	let locked = collector.lock();
	assert!(locked.nothing_happened_after_closed());
	assert!(locked.count_all_observed_completes() <= 1);
}

#[test]
fn should_not_complete_after_closing_in_next_for_just() {
	let (collector, dest) = make_unsubscribe_on_next_destination::<usize, Never>();
	let _s = just(1).subscribe(dest);
	assert_no_post_close_after_unsubscribe(&collector);

	let mock = MockObserver::default();
	let take_collector = mock.get_notification_collector();
	let _s = just(1).take(1).subscribe(mock);
	assert_no_post_close_or_double_complete(&take_collector);
}

#[test]
fn should_not_complete_after_closing_in_next_for_join() {
	let (collector, dest) = make_unsubscribe_on_next_destination::<(usize, &'static str), Never>();
	let _s = join(just(1), just("a")).subscribe(dest);
	assert_no_post_close_after_unsubscribe(&collector);

	let mock = MockObserver::default();
	let take_collector = mock.get_notification_collector();
	let _s = join(just(1), just("a")).take(1).subscribe(mock);
	assert_no_post_close_or_double_complete(&take_collector);
}

#[test]
fn should_not_complete_after_closing_in_next_for_buffer_count() {
	let (collector, dest) = make_unsubscribe_on_next_destination::<Vec<usize>, Never>();
	let _s = just(1).buffer_count(2).subscribe(dest);
	assert_no_post_close_after_unsubscribe(&collector);

	let mock = MockObserver::default();
	let take_collector = mock.get_notification_collector();
	let _s = just(1).buffer_count(2).take(1).subscribe(mock);
	assert_no_post_close_or_double_complete(&take_collector);
}

#[test]
fn should_not_complete_after_closing_in_next_for_count() {
	let (collector, dest) = make_unsubscribe_on_next_destination::<usize, Never>();
	let _s = just(1).count().subscribe(dest);
	assert_no_post_close_after_unsubscribe(&collector);

	let mock = MockObserver::default();
	let take_collector = mock.get_notification_collector();
	let _s = just(1).count().take(1).subscribe(mock);
	assert_no_post_close_or_double_complete(&take_collector);
}

#[test]
fn should_not_complete_after_closing_in_next_for_element_at() {
	let (collector, dest) =
		make_unsubscribe_on_next_destination::<usize, ElementAtOperatorError<Never>>();
	let _s = just(1).element_at(0).subscribe(dest);
	assert_no_post_close_after_unsubscribe(&collector);

	let (default_collector, dest) =
		make_unsubscribe_on_next_destination::<usize, ElementAtOperatorError<Never>>();
	let _s = std::iter::empty::<usize>()
		.into_observable()
		.element_at_or_else(0, ProvideWithCloneOf(42))
		.subscribe(dest);
	assert_no_post_close_after_unsubscribe(&default_collector);

	let mock = MockObserver::default();
	let take_collector = mock.get_notification_collector();
	let _s = just(1).element_at(0).take(1).subscribe(mock);
	assert_no_post_close_or_double_complete(&take_collector);
}

#[test]
fn should_not_complete_after_closing_in_next_for_end_with() {
	let (collector, dest) = make_unsubscribe_on_next_destination::<usize, Never>();
	let _s = std::iter::empty::<usize>()
		.into_observable()
		.end_with(99)
		.subscribe(dest);
	assert_no_post_close_after_unsubscribe(&collector);

	let mock = MockObserver::default();
	let take_collector = mock.get_notification_collector();
	let _s = std::iter::empty::<usize>()
		.into_observable()
		.end_with(99)
		.take(1)
		.subscribe(mock);
	assert_no_post_close_or_double_complete(&take_collector);
}

#[test]
fn should_not_complete_after_closing_in_next_for_find_and_find_index() {
	let (find_collector, dest) =
		make_unsubscribe_on_next_destination::<usize, FindOperatorError<Never>>();
	let _s = just(1).find(|v| *v == 1).subscribe(dest);
	assert_no_post_close_after_unsubscribe(&find_collector);

	let (find_index_collector, dest) =
		make_unsubscribe_on_next_destination::<usize, FindIndexOperatorError<Never>>();
	let _s = just(1).find_index(|v| *v == 1).subscribe(dest);
	assert_no_post_close_after_unsubscribe(&find_index_collector);
}

#[test]
fn should_not_complete_after_closing_in_next_for_first() {
	let (collector, dest) =
		make_unsubscribe_on_next_destination::<usize, FirstOperatorError<Never>>();
	let _s = just(1).first().subscribe(dest);
	assert_no_post_close_after_unsubscribe(&collector);

	let mock = MockObserver::default();
	let take_collector = mock.get_notification_collector();
	let _s = just(1).first().take(1).subscribe(mock);
	assert_no_post_close_or_double_complete(&take_collector);
}

#[test]
fn should_not_complete_after_closing_in_next_for_materialize() {
	let (complete_collector, dest) =
		make_unsubscribe_on_next_destination::<ObserverNotification<usize, MockError>, Never>();
	let _s = std::iter::empty::<usize>()
		.into_observable()
		.map_error(|_: Never| MockError)
		.materialize()
		.subscribe(dest);
	assert_no_post_close_after_unsubscribe(&complete_collector);

	let (error_collector, dest) =
		make_unsubscribe_on_next_destination::<ObserverNotification<Never, MockError>, Never>();
	let _s = throw(MockError).materialize().subscribe(dest);
	assert_no_post_close_after_unsubscribe(&error_collector);
}

#[test]
fn should_not_complete_after_closing_in_next_for_reduce() {
	let (collector, dest) = make_unsubscribe_on_next_destination::<usize, Never>();
	let _s = just(1).reduce(|acc, v| acc + v, 0).subscribe(dest);
	assert_no_post_close_after_unsubscribe(&collector);

	let mock = MockObserver::default();
	let take_collector = mock.get_notification_collector();
	let _s = just(1).reduce(|acc, v| acc + v, 0).take(1).subscribe(mock);
	assert_no_post_close_or_double_complete(&take_collector);
}

#[test]
fn should_not_complete_after_closing_in_next_for_single_item_iterator_on_tick() {
	let mut executor = MockExecutor::default();
	let scheduler = executor.get_scheduler_handle();

	let (collector, dest) = make_unsubscribe_on_next_destination::<i32, Never>();
	let sub = (1..=1)
		.into_observable_on_every_nth_tick(
			OnTickObservableOptions {
				emit_at_every_nth_tick: 1,
				start_on_subscribe: true,
			},
			scheduler.clone(),
		)
		.subscribe(dest);

	assert!(sub.is_closed());
	assert!(!scheduler.lock().has_actions());
	executor.tick(std::time::Duration::from_millis(1));
	assert!(executor.is_empty());
	assert_no_post_close_after_unsubscribe(&collector);
}
