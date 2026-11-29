use core::marker::PhantomData;
use std::sync::{Arc, Mutex};

use rx_core_common::{
	PhantomInvariant, RxObserver, Scheduler, SchedulerHandle, SchedulerScheduleWorkExtension,
	SharedSubscriber, Signal, Subscriber, SubscriptionLike, Teardown, WorkCancellationId,
	WorkContextProvider, WorkResult,
};
use rx_core_macro_subscriber_derive::RxSubscriber;

struct FallbackWhenSilentSubscriberState<In> {
	next_observed_this_tick: Option<In>,
}

#[derive(RxSubscriber)]
#[rx_in(In)]
#[rx_in_error(InError)]
#[rx_delegate_teardown_collection]
pub struct FallbackWhenSilentSubscriber<In, InError, Fallback, Destination, S>
where
	In: Signal,
	InError: Signal,
	Fallback: 'static
		+ Fn(S::Tick, &mut <S::WorkContextProvider as WorkContextProvider>::Item<'_>, usize) -> In
		+ Send
		+ Sync,
	Destination: 'static + Subscriber<In = In, InError = InError>,
	S: Scheduler,
{
	#[destination]
	shared_destination: SharedSubscriber<Destination>,
	state: Arc<Mutex<FallbackWhenSilentSubscriberState<In>>>,
	scheduler_handle: SchedulerHandle<S>,
	cancellation_id: Option<WorkCancellationId>,
	_phantom_data: PhantomInvariant<(In, InError, Fallback)>,
}

impl<In, InError, Fallback, Destination, S>
	FallbackWhenSilentSubscriber<In, InError, Fallback, Destination, S>
where
	In: Signal,
	InError: Signal,
	Fallback: 'static
		+ Fn(S::Tick, &mut <S::WorkContextProvider as WorkContextProvider>::Item<'_>, usize) -> In
		+ Send
		+ Sync,
	Destination: 'static + Subscriber<In = In, InError = InError>,
	S: 'static + Scheduler,
{
	pub fn new(
		mut destination: Destination,
		fallback: Fallback,
		scheduler_handle: SchedulerHandle<S>,
	) -> Self {
		let state = Arc::new(Mutex::new(FallbackWhenSilentSubscriberState {
			next_observed_this_tick: None,
		}));

		if destination.is_closed() {
			return Self {
				shared_destination: SharedSubscriber::new(destination),
				state,
				scheduler_handle,
				cancellation_id: None,
				_phantom_data: PhantomData,
			};
		}

		let cancellation_id = scheduler_handle.lock().generate_cancellation_id();
		destination.add_teardown(Teardown::new_work_cancellation(
			cancellation_id,
			scheduler_handle.clone(),
		));
		let shared_destination = SharedSubscriber::new(destination);

		{
			let shared_state_clone = state.clone();
			let mut shared_destination_clone = shared_destination.clone();
			let mut index = 0;
			scheduler_handle.lock().schedule_continuous_work(
				move |tick, context| {
					if shared_destination_clone.is_closed() {
						return WorkResult::Done;
					}

					let observed_next = {
						let mut state =
							shared_state_clone.lock().unwrap_or_else(|a| a.into_inner());
						state.next_observed_this_tick.take()
					};

					let next = observed_next.unwrap_or_else(|| fallback(tick, context, index));
					index += 1;
					shared_destination_clone.next(next);

					if shared_destination_clone.is_closed() {
						WorkResult::Done
					} else {
						WorkResult::Pending
					}
				},
				cancellation_id,
			);
		}

		Self {
			shared_destination,
			state,
			scheduler_handle,
			cancellation_id: Some(cancellation_id),
			_phantom_data: PhantomData,
		}
	}
}

impl<In, InError, Fallback, Destination, S> RxObserver
	for FallbackWhenSilentSubscriber<In, InError, Fallback, Destination, S>
where
	In: Signal,
	InError: Signal,
	Fallback: 'static
		+ Fn(S::Tick, &mut <S::WorkContextProvider as WorkContextProvider>::Item<'_>, usize) -> In
		+ Send
		+ Sync,
	Destination: Subscriber<In = In, InError = InError>,
	S: Scheduler,
{
	#[inline]
	fn next(&mut self, next: Self::In) {
		let mut scheduler_state = self
			.state
			.lock()
			.unwrap_or_else(|poison_error| poison_error.into_inner());
		scheduler_state.next_observed_this_tick = Some(next);
	}

	#[inline]
	fn error(&mut self, error: Self::InError) {
		self.shared_destination.error(error);
		self.unsubscribe();
	}

	#[inline]
	fn complete(&mut self) {
		self.shared_destination.complete();
		self.unsubscribe();
	}
}

impl<In, InError, Fallback, Destination, S> SubscriptionLike
	for FallbackWhenSilentSubscriber<In, InError, Fallback, Destination, S>
where
	In: Signal,
	InError: Signal,
	Fallback: 'static
		+ Fn(S::Tick, &mut <S::WorkContextProvider as WorkContextProvider>::Item<'_>, usize) -> In
		+ Send
		+ Sync,
	Destination: Subscriber<In = In, InError = InError>,
	S: Scheduler,
{
	#[inline]
	fn is_closed(&self) -> bool {
		self.shared_destination.is_closed()
	}

	fn unsubscribe(&mut self) {
		if let Some(cancellation_id) = self.cancellation_id.take() {
			self.scheduler_handle.lock().cancel(cancellation_id);
		}
		self.shared_destination.unsubscribe();
	}
}
