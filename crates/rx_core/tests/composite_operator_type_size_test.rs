use rx_core::prelude::*;
use rx_core_testing::prelude::*;

fn subscriber_type_name<Op>(
	op: &mut Op,
	destination: MockObserver<Op::Out, Op::OutError>,
) -> &'static str
where
	Op: ComposableOperator,
{
	let subscriber = op.operator_subscribe(destination);
	let name = std::any::type_name_of_val(&subscriber);
	drop(subscriber);
	name
}

#[test]
fn should_compose_linear_subscriber_types_without_composite_subscriber_wrapper() {
	let mut op_3 = compose_operator::<usize, Never>()
		.map(|v| v + 1)
		.map(|v| v + 2)
		.map(|v| v + 3);

	let mut op_6 = compose_operator::<usize, Never>()
		.map(|v| v + 1)
		.map(|v| v + 2)
		.map(|v| v + 3)
		.map(|v| v + 4)
		.map(|v| v + 5)
		.map(|v| v + 6);

	let name_3 = subscriber_type_name(&mut op_3, MockObserver::default());
	let name_6 = subscriber_type_name(&mut op_6, MockObserver::default());

	assert!(
		!name_3.contains("CompositeSubscriber"),
		"found wrapper in {name_3}"
	);
	assert!(
		!name_6.contains("CompositeSubscriber"),
		"found wrapper in {name_6}"
	);
	assert!(
		name_6.len() < name_3.len() * 3,
		"expected linear type growth, got len(3)={} len(6)={}",
		name_3.len(),
		name_6.len()
	);
}

#[test]
fn should_not_wrap_nested_composite_or_filter_map_subscribers() {
	let inner_a = compose_operator::<usize, Never>()
		.map(|v| v + 1)
		.filter_map(|v| Some(v * 2));
	let inner_b = compose_operator::<usize, Never>()
		.map(|v| v + 3)
		.filter_map(|v| Some(v * 4));
	let mut nested = inner_a.compose_with(inner_b);

	let name = subscriber_type_name(&mut nested, MockObserver::default());
	assert!(
		!name.contains("CompositeSubscriber"),
		"found wrapper in nested composite subscriber: {name}"
	);

	let destination = MockObserver::<usize>::default();
	let collector = destination.get_notification_collector();
	let _s = just(2usize).pipe(nested).subscribe(destination);
	collector.lock().assert_notifications(
		"nested composite",
		0,
		[
			SubscriberNotification::Next(((2 + 1) * 2 + 3) * 4),
			SubscriberNotification::Complete,
		],
		true,
	);
}
