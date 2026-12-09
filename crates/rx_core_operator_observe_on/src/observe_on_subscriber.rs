use std::sync::{Arc, Mutex};

use rx_core_common::{
	LockWithPoisonBehavior, RxObserver, Scheduler, SchedulerHandle, SchedulerScheduleWorkExtension,
	SharedSubscriber, Subscriber, SubscriptionLike, Teardown, WorkCancellationId,
};
use rx_core_macro_subscriber_derive::RxSubscriber;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum UpstreamStatus {
	#[default]
	Open,
	Completed,
	Errored,
	Unsubscribed,
}

#[derive(Default)]
struct ObserveOnState {
	upstream_status: UpstreamStatus,
	scheduled_work_counter: usize,
}

#[derive(RxSubscriber)]
#[rx_in(Destination::In)]
#[rx_in_error(Destination::InError)]
#[rx_delegate_teardown_collection]
#[rx_skip_unsubscribe_on_drop_impl]
pub struct ObserveOnSubscriber<Destination, S>
where
	Destination: 'static + Subscriber,
	S: 'static + Scheduler,
{
	#[destination]
	destination: SharedSubscriber<Destination>,
	scheduler: SchedulerHandle<S>,
	cancellation_id: WorkCancellationId,
	state: Arc<Mutex<ObserveOnState>>,
}

impl<Destination, S> ObserveOnSubscriber<Destination, S>
where
	Destination: 'static + Subscriber,
	S: Scheduler,
{
	pub fn new(mut destination: Destination, scheduler: SchedulerHandle<S>) -> Self {
		let cancellation_id = scheduler.lock().generate_cancellation_id();
		destination.add_teardown(Teardown::new_work_cancellation(
			cancellation_id,
			scheduler.clone(),
		));
		Self {
			destination: SharedSubscriber::new(destination),
			scheduler,
			cancellation_id,
			state: Arc::new(Mutex::new(ObserveOnState::default())),
		}
	}
}

impl<Destination, S> RxObserver for ObserveOnSubscriber<Destination, S>
where
	Destination: 'static + Subscriber,
	S: 'static + Scheduler + Send + Sync,
{
	#[inline]
	fn next(&mut self, next: Self::In) {
		if self.destination.is_closed() {
			return;
		}

		{
			let mut state = self.state.lock_ignore_poison();
			if state.upstream_status != UpstreamStatus::Open {
				return;
			}
			state.scheduled_work_counter += 1;
		}

		let mut destination = self.destination.clone();
		let state = self.state.clone();
		self.scheduler.lock().schedule_immediate_work(
			move |_, _| {
				let should_emit =
					state.lock_ignore_poison().upstream_status != UpstreamStatus::Errored;
				if should_emit && !destination.is_closed() {
					destination.next(next);
				}

				let terminal_action = {
					let mut state = state.lock_ignore_poison();
					state.scheduled_work_counter = state.scheduled_work_counter.saturating_sub(1);
					if state.scheduled_work_counter == 0 {
						state.upstream_status
					} else {
						UpstreamStatus::Open
					}
				};

				match terminal_action {
					UpstreamStatus::Completed if !destination.is_closed() => {
						destination.complete();
					}
					UpstreamStatus::Unsubscribed if !destination.is_closed() => {
						destination.unsubscribe();
					}
					UpstreamStatus::Open
					| UpstreamStatus::Errored
					| UpstreamStatus::Completed
					| UpstreamStatus::Unsubscribed => {}
				}
			},
			self.cancellation_id,
		);

		let should_cancel = self.destination.is_closed()
			|| self.state.lock_ignore_poison().upstream_status == UpstreamStatus::Errored;
		if should_cancel {
			self.scheduler.lock().cancel(self.cancellation_id);
		}
	}

	#[inline]
	fn error(&mut self, error: Self::InError) {
		if self.destination.is_closed() {
			return;
		}

		{
			let mut state = self.state.lock_ignore_poison();
			if state.upstream_status != UpstreamStatus::Open {
				return;
			}
			state.upstream_status = UpstreamStatus::Errored;
			state.scheduled_work_counter = 0;
		}

		self.scheduler.lock().cancel(self.cancellation_id);
		self.destination.error(error);
	}

	#[inline]
	fn complete(&mut self) {
		if self.destination.is_closed() {
			return;
		}

		let should_complete_immediately = {
			let mut state = self.state.lock_ignore_poison();
			if state.upstream_status != UpstreamStatus::Open {
				return;
			}
			state.upstream_status = UpstreamStatus::Completed;
			state.scheduled_work_counter == 0
		};

		if should_complete_immediately {
			self.destination.complete();
		}
	}
}

impl<Destination, S> SubscriptionLike for ObserveOnSubscriber<Destination, S>
where
	Destination: 'static + Subscriber,
	S: 'static + Scheduler + Send + Sync,
{
	#[inline]
	fn is_closed(&self) -> bool {
		self.destination.is_closed()
			|| self.state.lock_ignore_poison().upstream_status != UpstreamStatus::Open
	}

	fn unsubscribe(&mut self) {
		if self.destination.is_closed() {
			return;
		}

		let should_unsubscribe_immediately = {
			let mut state = self.state.lock_ignore_poison();
			if state.upstream_status != UpstreamStatus::Open {
				return;
			}
			state.upstream_status = UpstreamStatus::Unsubscribed;
			state.scheduled_work_counter == 0
		};

		if should_unsubscribe_immediately {
			self.destination.unsubscribe();
		}
	}
}

impl<Destination, S> Drop for ObserveOnSubscriber<Destination, S>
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
	use std::time::Duration;

	use rx_core_common::{
		LockWithPoisonBehavior, RxObserver, SubscriberNotification, SubscriptionLike, WorkExecutor,
	};
	use rx_core_testing::{MockExecutor, MockObserver};

	use super::{ObserveOnSubscriber, UpstreamStatus};

	#[test]
	fn should_keep_scheduled_work_counter_at_zero_after_next_complete_and_tick() {
		let mut executor = MockExecutor::default();
		let scheduler = executor.get_scheduler_handle();
		let destination = MockObserver::<usize, &'static str>::default();
		let notifications = destination.get_notification_collector();

		let mut subscriber = ObserveOnSubscriber::new(destination, scheduler);
		subscriber.next(1);
		subscriber.complete();
		assert!(subscriber.is_closed());
		subscriber.next(2);

		executor.tick(Duration::ZERO);

		assert_eq!(
			subscriber.state.lock_ignore_poison().scheduled_work_counter,
			0,
			"scheduled_work_counter must remain 0 and never underflow"
		);
		assert!(executor.is_empty());
		notifications.lock().assert_notifications(
			"observe_on - counter",
			0,
			[
				SubscriberNotification::Next(1),
				SubscriberNotification::Complete,
			],
			true,
		);
	}

	#[test]
	fn should_keep_upstream_status_open_when_complete_or_unsubscribe_runs_on_closed_destination() {
		let executor = MockExecutor::default();
		let scheduler = executor.get_scheduler_handle();

		let mut complete_dest = MockObserver::<usize, &'static str>::default();
		complete_dest.unsubscribe();
		let mut complete_sub = ObserveOnSubscriber::new(complete_dest, scheduler.clone());
		complete_sub.complete();
		assert!(complete_sub.state.lock_ignore_poison().upstream_status == UpstreamStatus::Open);

		let mut unsub_dest = MockObserver::<usize, &'static str>::default();
		unsub_dest.unsubscribe();
		let mut unsub_sub = ObserveOnSubscriber::new(unsub_dest, scheduler);
		unsub_sub.unsubscribe();
		assert!(unsub_sub.state.lock_ignore_poison().upstream_status == UpstreamStatus::Open);
	}
}
