use core::marker::PhantomData;
use std::{
	sync::{Arc, Mutex},
	time::Duration,
};

use rx_core_common::{
	LockWithPoisonBehavior, PhantomInvariant, RxObserver, ScheduledWork, Scheduler,
	SchedulerHandle, SharedSubscriber, Subscriber, SubscriberState, SubscriptionLike, Teardown,
	WithWorkContextProvider, WithWorkInputOutput, WorkCancellationId, WorkContextProvider,
	WorkResult, WorkTick,
};
use rx_core_macro_subscriber_derive::RxSubscriber;

use crate::ThrottleTimeOptions;

enum ThrottleWindowState {
	Idle,
	Active { deadline: Option<Duration> },
	Cooldown,
}

struct ThrottleTimeState<In> {
	last_value: Option<In>,
	last_tick_time: Duration,
	window: ThrottleWindowState,
	upstream_state: SubscriberState,
}

impl<In> ThrottleTimeState<In> {
	fn clear_throttle(&mut self) {
		self.window = ThrottleWindowState::Idle;
		self.last_value = None;
	}

	fn has_pending_trailing(&self, options: ThrottleTimeOptions) -> bool {
		options.output_behavior.emits_trailing() && self.last_value.is_some()
	}
}

struct ThrottleTimeWork<Destination, S>
where
	Destination: 'static + Subscriber,
	S: 'static + Scheduler,
{
	state: Arc<Mutex<ThrottleTimeState<Destination::In>>>,
	options: ThrottleTimeOptions,
	destination: SharedSubscriber<Destination>,
	_scheduler: PhantomInvariant<S>,
}

impl<Destination, S> WithWorkInputOutput for ThrottleTimeWork<Destination, S>
where
	Destination: 'static + Subscriber,
	S: 'static + Scheduler,
{
	type Tick = S::Tick;
}

impl<Destination, S> WithWorkContextProvider for ThrottleTimeWork<Destination, S>
where
	Destination: 'static + Subscriber,
	S: 'static + Scheduler,
{
	type WorkContextProvider = S::WorkContextProvider;
}

impl<Destination, S> ScheduledWork for ThrottleTimeWork<Destination, S>
where
	Destination: 'static + Subscriber,
	S: 'static + Scheduler + Send + Sync,
{
	fn on_scheduled_hook(&mut self, tick_input: Self::Tick) {
		let now = tick_input.now();
		let mut state = self.state.lock_ignore_poison();
		state.last_tick_time = now;
		if let ThrottleWindowState::Active { deadline: None } = state.window {
			state.window = ThrottleWindowState::Active {
				deadline: Some(now.saturating_add(self.options.duration)),
			};
		}
	}

	fn tick(
		&mut self,
		tick: Self::Tick,
		_context: &mut <Self::WorkContextProvider as WorkContextProvider>::Item<'_>,
	) -> WorkResult {
		let now = tick.now();
		let (continue_work, emit_value, should_complete, should_unsubscribe) = {
			let mut state = self.state.lock_ignore_poison();
			state.last_tick_time = now;

			match state.window {
				ThrottleWindowState::Idle => return WorkResult::Done,
				ThrottleWindowState::Cooldown => {
					state.window = ThrottleWindowState::Idle;
					(
						false,
						None,
						state.upstream_state.is_completed(),
						state.upstream_state.is_closed_but_not_completed(),
					)
				}
				ThrottleWindowState::Active { deadline } => {
					let deadline = deadline.unwrap_or_else(|| {
						let anchored = now.saturating_add(self.options.duration);
						state.window = ThrottleWindowState::Active {
							deadline: Some(anchored),
						};
						anchored
					});

					if now < deadline {
						return WorkResult::Pending;
					}

					let emit_value = if self.options.output_behavior.emits_trailing() {
						state.last_value.take()
					} else {
						state.last_value = None;
						None
					};

					let upstream_completed = state.upstream_state.is_completed();
					let upstream_unsubscribed = state.upstream_state.is_closed_but_not_completed();
					let continue_for_cooldown =
						emit_value.is_some() && !upstream_completed && !upstream_unsubscribed;

					state.window = if continue_for_cooldown {
						ThrottleWindowState::Cooldown
					} else {
						ThrottleWindowState::Idle
					};

					(
						continue_for_cooldown,
						emit_value,
						upstream_completed,
						upstream_unsubscribed,
					)
				}
			}
		};

		if let Some(value) = emit_value {
			self.destination.next(value);
			if self.destination.is_closed() {
				self.state.lock_ignore_poison().clear_throttle();
				return WorkResult::Done;
			}
		}

		if should_complete {
			self.destination.complete();
			return WorkResult::Done;
		}

		if should_unsubscribe {
			self.destination.unsubscribe();
			return WorkResult::Done;
		}

		if continue_work {
			WorkResult::Pending
		} else {
			WorkResult::Done
		}
	}
}

#[derive(RxSubscriber)]
#[rx_in(Destination::In)]
#[rx_in_error(Destination::InError)]
#[rx_delegate_teardown_collection]
#[rx_skip_unsubscribe_on_drop_impl]
pub struct ThrottleTimeSubscriber<Destination, S>
where
	Destination: 'static + Subscriber,
	S: 'static + Scheduler,
{
	#[destination]
	destination: SharedSubscriber<Destination>,
	options: ThrottleTimeOptions,
	scheduler: SchedulerHandle<S>,
	cancellation_id: WorkCancellationId,
	state: Arc<Mutex<ThrottleTimeState<Destination::In>>>,
}

impl<Destination, S> ThrottleTimeSubscriber<Destination, S>
where
	Destination: 'static + Subscriber,
	S: Scheduler,
{
	pub fn new(
		mut destination: Destination,
		options: ThrottleTimeOptions,
		scheduler: SchedulerHandle<S>,
	) -> Self {
		let cancellation_id = scheduler.lock().generate_cancellation_id();
		destination.add_teardown(Teardown::new_work_cancellation(
			cancellation_id,
			scheduler.clone(),
		));
		Self {
			destination: SharedSubscriber::new(destination),
			options,
			scheduler,
			cancellation_id,
			state: Arc::new(Mutex::new(ThrottleTimeState {
				last_value: None,
				last_tick_time: Duration::ZERO,
				window: ThrottleWindowState::Idle,
				upstream_state: SubscriberState::default(),
			})),
		}
	}

	fn schedule_throttle_work(&self) {
		self.scheduler.lock().schedule_work(
			ThrottleTimeWork::<Destination, S> {
				state: self.state.clone(),
				options: self.options,
				destination: self.destination.clone(),
				_scheduler: PhantomData,
			},
			self.cancellation_id,
		);
	}
}

impl<Destination, S> RxObserver for ThrottleTimeSubscriber<Destination, S>
where
	Destination: 'static + Subscriber,
	S: 'static + Scheduler + Send + Sync,
{
	#[inline]
	fn next(&mut self, next: Self::In) {
		if self.is_closed() {
			return;
		}

		let (should_schedule, leading_value) = {
			let mut state = self.state.lock_ignore_poison();
			if state.upstream_state.is_closed() {
				return;
			}
			match state.window {
				ThrottleWindowState::Idle => {
					state.window = ThrottleWindowState::Active { deadline: None };
					let leading_value = if self.options.output_behavior.emits_leading() {
						Some(next)
					} else {
						if self.options.output_behavior.emits_trailing() {
							state.last_value = Some(next);
						}
						None
					};
					(true, leading_value)
				}
				ThrottleWindowState::Active { .. } => {
					if self.options.output_behavior.emits_trailing() {
						state.last_value = Some(next);
					}
					(false, None)
				}
				ThrottleWindowState::Cooldown => {
					state.window = ThrottleWindowState::Active {
						deadline: Some(state.last_tick_time.saturating_add(self.options.duration)),
					};
					if self.options.output_behavior.emits_trailing() {
						state.last_value = Some(next);
					}
					(false, None)
				}
			}
		};

		if should_schedule {
			self.schedule_throttle_work();
			let should_cancel = {
				let mut state = self.state.lock_ignore_poison();
				if self.destination.is_closed() {
					state.clear_throttle();
					true
				} else {
					state.upstream_state.is_errored()
						|| (matches!(state.window, ThrottleWindowState::Idle)
							&& state.upstream_state.is_closed())
				}
			};
			if should_cancel {
				self.scheduler.lock().cancel(self.cancellation_id);
				return;
			}
		}

		if let Some(leading_value) = leading_value {
			self.destination.next(leading_value);
			if self.destination.is_closed() {
				self.state.lock_ignore_poison().clear_throttle();
				self.scheduler.lock().cancel(self.cancellation_id);
			}
		}
	}

	#[inline]
	fn error(&mut self, error: Self::InError) {
		if self.is_closed() {
			return;
		}

		{
			let mut state = self.state.lock_ignore_poison();
			if state.upstream_state.is_closed() {
				return;
			}
			state.upstream_state.error();
			state.clear_throttle();
		}
		self.scheduler.lock().cancel(self.cancellation_id);
		self.destination.error(error);
	}

	#[inline]
	fn complete(&mut self) {
		if self.is_closed() {
			return;
		}

		let should_complete_immediately = {
			let mut state = self.state.lock_ignore_poison();
			if state.upstream_state.is_closed() {
				return;
			}
			state.upstream_state.complete();

			if matches!(state.window, ThrottleWindowState::Idle)
				|| !state.has_pending_trailing(self.options)
			{
				state.clear_throttle();
				true
			} else {
				false
			}
		};

		if should_complete_immediately {
			self.scheduler.lock().cancel(self.cancellation_id);
			self.destination.complete();
		}
	}
}

impl<Destination, S> SubscriptionLike for ThrottleTimeSubscriber<Destination, S>
where
	Destination: 'static + Subscriber,
	S: 'static + Scheduler + Send + Sync,
{
	#[inline]
	fn is_closed(&self) -> bool {
		if self.destination.is_closed() {
			return true;
		}
		let state = self.state.lock_ignore_poison();
		state.upstream_state.is_closed()
	}

	fn unsubscribe(&mut self) {
		if self.is_closed() {
			return;
		}

		let should_unsubscribe_immediately = {
			let mut state = self.state.lock_ignore_poison();
			if state.upstream_state.is_closed() {
				return;
			}
			state.upstream_state.unsubscribe();

			if matches!(state.window, ThrottleWindowState::Idle)
				|| !state.has_pending_trailing(self.options)
			{
				state.clear_throttle();
				true
			} else {
				false
			}
		};

		if should_unsubscribe_immediately {
			self.scheduler.lock().cancel(self.cancellation_id);
			self.destination.unsubscribe();
		}
	}
}

impl<Destination, S> Drop for ThrottleTimeSubscriber<Destination, S>
where
	Destination: 'static + Subscriber,
	S: 'static + Scheduler + Send + Sync,
{
	fn drop(&mut self) {
		self.unsubscribe();
	}
}
