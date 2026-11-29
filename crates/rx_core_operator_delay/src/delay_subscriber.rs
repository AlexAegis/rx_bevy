use std::{
	sync::{Arc, Mutex},
	time::Duration,
};

use rx_core_common::{
	LockWithPoisonBehavior, RxObserver, Scheduler, SchedulerHandle, SchedulerScheduleWorkExtension,
	SharedSubscriber, Subscriber, SubscriptionLike, Teardown, WorkCancellationId,
};
use rx_core_macro_subscriber_derive::RxSubscriber;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum UpstreamState {
	#[default]
	Open,
	Completed,
	Unsubscribed,
	Errored,
}

impl UpstreamState {
	#[inline]
	fn is_closed(self) -> bool {
		!matches!(self, Self::Open)
	}
}

#[derive(Default)]
struct DelayState {
	upstream_state: UpstreamState,
	scheduled_work_counter: usize,
}

#[derive(RxSubscriber)]
#[rx_in(Destination::In)]
#[rx_in_error(Destination::InError)]
#[rx_delegate_teardown_collection]
#[rx_skip_unsubscribe_on_drop_impl]
pub struct DelaySubscriber<Destination, S>
where
	Destination: 'static + Subscriber,
	S: 'static + Scheduler,
{
	#[destination]
	destination: SharedSubscriber<Destination>,
	duration: Duration,
	scheduler: SchedulerHandle<S>,
	cancellation_id: WorkCancellationId,
	state: Arc<Mutex<DelayState>>,
}

impl<Destination, S> DelaySubscriber<Destination, S>
where
	Destination: 'static + Subscriber,
	S: Scheduler,
{
	pub fn new(
		mut destination: Destination,
		duration: Duration,
		scheduler: SchedulerHandle<S>,
	) -> Self {
		let cancellation_id = scheduler.lock().generate_cancellation_id();
		if !destination.is_closed() {
			destination.add_teardown(Teardown::new_work_cancellation(
				cancellation_id,
				scheduler.clone(),
			));
		}
		Self {
			destination: SharedSubscriber::new(destination),
			duration,
			scheduler,
			cancellation_id,
			state: Arc::new(Mutex::new(DelayState::default())),
		}
	}
}

impl<Destination, S> RxObserver for DelaySubscriber<Destination, S>
where
	Destination: 'static + Subscriber,
	S: 'static + Scheduler + Send + Sync,
{
	#[inline]
	fn next(&mut self, next: Self::In) {
		if self.is_closed() {
			return;
		}

		let mut destination = self.destination.clone();
		let state = self.state.clone();

		let mut scheduler = self.scheduler.lock();
		{
			let mut locked_state = self.state.lock_ignore_poison();
			if locked_state.upstream_state.is_closed() || self.destination.is_closed() {
				return;
			}
			locked_state.scheduled_work_counter += 1;
		}

		scheduler.schedule_delayed_work(
			move |_, _| {
				if !destination.is_closed() {
					destination.next(next);
				}

				let terminal_action = {
					let mut locked_state = state.lock_ignore_poison();
					locked_state.scheduled_work_counter =
						locked_state.scheduled_work_counter.saturating_sub(1);
					if locked_state.scheduled_work_counter == 0 {
						match locked_state.upstream_state {
							UpstreamState::Completed => Some(UpstreamState::Completed),
							UpstreamState::Unsubscribed => Some(UpstreamState::Unsubscribed),
							UpstreamState::Open | UpstreamState::Errored => None,
						}
					} else {
						None
					}
				};

				match terminal_action {
					Some(UpstreamState::Completed) if !destination.is_closed() => {
						destination.complete();
					}
					Some(UpstreamState::Unsubscribed) if !destination.is_closed() => {
						destination.unsubscribe();
					}
					_ => {}
				}
			},
			self.duration,
			self.cancellation_id,
		);
	}

	#[inline]
	fn error(&mut self, error: Self::InError) {
		let should_error = {
			let mut scheduler = self.scheduler.lock();
			let mut locked_state = self.state.lock_ignore_poison();
			if locked_state.upstream_state.is_closed() {
				false
			} else {
				locked_state.upstream_state = UpstreamState::Errored;
				locked_state.scheduled_work_counter = 0;
				scheduler.cancel(self.cancellation_id);
				true
			}
		};

		if should_error && !self.destination.is_closed() {
			self.destination.error(error);
		}
	}

	#[inline]
	fn complete(&mut self) {
		let should_complete_now = {
			let mut locked_state = self.state.lock_ignore_poison();
			if locked_state.upstream_state.is_closed() {
				false
			} else {
				locked_state.upstream_state = UpstreamState::Completed;
				locked_state.scheduled_work_counter == 0
			}
		};

		if should_complete_now && !self.destination.is_closed() {
			self.destination.complete();
		}
	}
}

impl<Destination, S> SubscriptionLike for DelaySubscriber<Destination, S>
where
	Destination: 'static + Subscriber,
	S: 'static + Scheduler + Send + Sync,
{
	#[inline]
	fn is_closed(&self) -> bool {
		self.destination.is_closed() || self.state.lock_ignore_poison().upstream_state.is_closed()
	}

	fn unsubscribe(&mut self) {
		let should_unsubscribe_now = {
			let mut locked_state = self.state.lock_ignore_poison();
			if locked_state.upstream_state.is_closed() {
				false
			} else {
				locked_state.upstream_state = UpstreamState::Unsubscribed;
				locked_state.scheduled_work_counter == 0
			}
		};

		if should_unsubscribe_now && !self.destination.is_closed() {
			self.destination.unsubscribe();
		}
	}
}

impl<Destination, S> Drop for DelaySubscriber<Destination, S>
where
	Destination: 'static + Subscriber,
	S: 'static + Scheduler + Send + Sync,
{
	fn drop(&mut self) {
		self.unsubscribe();
	}
}

#[cfg(test)]
mod test {
	use rx_core_common::{SubscriberNotification, WorkExecutor};
	use rx_core_testing::prelude::*;

	use super::*;

	#[test]
	fn should_not_unsubscribe_destination_when_upstream_errored_before_worker_finishes() {
		let mut executor = MockExecutor::default();
		let scheduler = executor.get_scheduler_handle();

		let dest = MockObserver::<usize, &'static str>::default();
		let collector = dest.get_notification_collector();
		let mut subscriber =
			DelaySubscriber::new(dest, Duration::from_millis(50), scheduler.clone());

		subscriber.next(1);
		subscriber.state.lock_ignore_poison().upstream_state = UpstreamState::Errored;

		executor.tick(Duration::from_millis(50));

		assert!(!subscriber.destination.is_closed());
		subscriber.destination.error("boom");
		collector.lock().assert_notifications(
			"delay worker after upstream error state",
			0,
			[
				SubscriberNotification::Next(1),
				SubscriberNotification::Error("boom"),
			],
			true,
		);
	}
}
