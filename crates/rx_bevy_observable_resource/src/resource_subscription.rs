use std::marker::PhantomData;

use bevy_ecs::{change_detection::DetectChanges, resource::Resource};
use rx_bevy_common::RxBevyScheduler;
use rx_core_common::{
	PhantomInvariant, RxObserver, Scheduler, SchedulerHandle, SchedulerScheduleWorkExtension,
	SharedSubscriber, Subscriber, SubscriptionLike, Teardown, TeardownCollectionExtension,
	WorkResult,
};
use rx_core_macro_subscription_derive::RxSubscription;

use crate::observable::ResourceObservableOptions;

#[derive(RxSubscription)]
#[rx_delegate_teardown_collection]
#[rx_delegate_subscription_like_to_destination]
pub struct ResourceSubscription<R, Reader, Destination>
where
	R: Resource,
	Reader: 'static + Fn(&R) -> Destination::In + Clone + Send + Sync,
	Destination: 'static + Subscriber,
{
	#[destination]
	shared_destination: SharedSubscriber<Destination>,
	_phantom_data: PhantomInvariant<(R, Reader)>,
}

impl<R, Reader, Destination> ResourceSubscription<R, Reader, Destination>
where
	R: Resource,
	Reader: 'static + Fn(&R) -> Destination::In + Clone + Send + Sync,
	Destination: 'static + Subscriber,
{
	pub fn new(
		destination: Destination,
		reader: Reader,
		options: ResourceObservableOptions,
		scheduler: SchedulerHandle<RxBevyScheduler>,
	) -> Self {
		let mut shared_destination = SharedSubscriber::new(destination);

		let cancellation_id = {
			let mut scheduler_lock = scheduler.lock();
			let cancellation_id = scheduler_lock.generate_cancellation_id();

			let mut shared_destination_clone = shared_destination.clone();
			scheduler_lock.schedule_continuous_work(
				move |_tick, context| {
					if shared_destination_clone.is_closed() {
						return WorkResult::Done;
					}

					let next =
						context
							.deferred_world
							.get_resource_ref::<R>()
							.and_then(|resource| {
								let is_added = resource.is_added();
								let is_changed = resource.is_changed();

								let is_changed_condition =
									options.trigger_on_is_changed && is_changed && !is_added;
								let is_added_condition = options.trigger_on_is_added && is_added;

								(is_changed_condition || is_added_condition)
									.then(|| (reader)(&resource))
							});

					if let Some(next) = next {
						shared_destination_clone.next(next);
					}

					if shared_destination_clone.is_closed() {
						WorkResult::Done
					} else {
						WorkResult::Pending
					}
				},
				cancellation_id,
			);

			cancellation_id
		};

		shared_destination.add(Teardown::new_work_cancellation(cancellation_id, scheduler));

		Self {
			shared_destination,
			_phantom_data: PhantomData,
		}
	}
}
