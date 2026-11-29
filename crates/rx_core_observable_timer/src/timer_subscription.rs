use std::time::Duration;

use rx_core_common::{
	RxObserver, Scheduler, SchedulerHandle, SchedulerScheduleWorkExtension, SharedSubscriber,
	Subscriber, SubscriptionLike, Teardown, WorkCancellationId,
};
use rx_core_macro_subscription_derive::RxSubscription;

#[derive(RxSubscription)]
#[rx_delegate_teardown_collection]
pub struct TimerSubscription<Destination, S>
where
	Destination: 'static + Subscriber<In = ()>,
	S: Scheduler,
{
	#[destination]
	destination: SharedSubscriber<Destination>,
	scheduler: SchedulerHandle<S>,
	cancellation_id: Option<WorkCancellationId>,
}

impl<Destination, S> TimerSubscription<Destination, S>
where
	Destination: 'static + Subscriber<In = ()>,
	S: 'static + Scheduler,
{
	pub fn new(
		mut destination: Destination,
		duration: Duration,
		scheduler: SchedulerHandle<S>,
	) -> Self {
		if destination.is_closed() {
			return TimerSubscription {
				destination: SharedSubscriber::new(destination),
				scheduler,
				cancellation_id: None,
			};
		}

		let cancellation_id = scheduler.lock().generate_cancellation_id();
		destination.add_teardown(Teardown::new_work_cancellation(
			cancellation_id,
			scheduler.clone(),
		));
		let destination = SharedSubscriber::new(destination);

		{
			let mut scheduler_lock = scheduler.lock();
			let mut destination_clone = destination.clone();

			scheduler_lock.schedule_delayed_work(
				move |_, _| {
					if !destination_clone.is_closed() {
						destination_clone.next(());
					}
					if !destination_clone.is_closed() {
						destination_clone.complete();
					}
				},
				duration,
				cancellation_id,
			);
		}

		TimerSubscription {
			destination,
			scheduler,
			cancellation_id: Some(cancellation_id),
		}
	}
}

impl<Destination, S> SubscriptionLike for TimerSubscription<Destination, S>
where
	Destination: 'static + Subscriber<In = ()>,
	S: Scheduler,
{
	fn is_closed(&self) -> bool {
		self.destination.is_closed()
	}

	fn unsubscribe(&mut self) {
		if let Some(cancellation_id) = self.cancellation_id.take() {
			self.scheduler.lock().cancel(cancellation_id);
		}

		if !self.destination.is_closed() {
			self.destination.unsubscribe();
		}
	}
}
