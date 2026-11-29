use std::{iter::Peekable, marker::PhantomData};

use rx_core_common::{
	Never, PhantomInvariant, RxObserver, Scheduler, SchedulerHandle,
	SchedulerScheduleWorkExtension, SharedSubscriber, Signal, Subscriber, SubscriptionLike,
	Teardown, WorkCancellationId, WorkResult,
};
use rx_core_macro_subscription_derive::RxSubscription;

use crate::observable::OnTickObservableOptions;

struct OnTickIteratorState<Destination, Iterator>
where
	Destination: 'static + Subscriber<In = Iterator::Item, InError = Never>,
	Iterator: IntoIterator,
	Iterator::Item: Signal,
{
	observed_ticks: usize,
	emit_at_every_nth_tick: usize,
	destination: SharedSubscriber<Destination>,
	peekable_iterator: Peekable<Iterator::IntoIter>,
}

#[derive(RxSubscription)]
#[rx_delegate_teardown_collection]
pub struct OnTickIteratorSubscription<Destination, Iterator, S>
where
	Destination: 'static + Subscriber<In = Iterator::Item, InError = Never>,
	Iterator: IntoIterator,
	Iterator::Item: Signal,
	S: Scheduler,
{
	scheduler: SchedulerHandle<S>,
	#[destination]
	destination: SharedSubscriber<Destination>,
	owner_id: Option<WorkCancellationId>,
	_phantom_data: PhantomInvariant<Iterator>,
}

impl<Destination, Iterator, S> OnTickIteratorSubscription<Destination, Iterator, S>
where
	Destination: 'static + Subscriber<In = Iterator::Item, InError = Never>,
	Iterator: IntoIterator,
	Iterator::Item: Signal,
	Iterator::IntoIter: 'static + Send + Sync,
	S: 'static + Scheduler,
{
	pub fn new(
		mut destination: Destination,
		iterator: Iterator::IntoIter,
		options: OnTickObservableOptions,
		scheduler: SchedulerHandle<S>,
	) -> Self {
		let mut peekable_iterator = iterator.peekable();

		if options.emit_at_every_nth_tick == 0 || destination.is_closed() {
			return OnTickIteratorSubscription {
				destination: SharedSubscriber::new(destination),
				owner_id: None,
				scheduler,
				_phantom_data: PhantomData,
			};
		}

		if options.start_on_subscribe
			&& let Some(next) = peekable_iterator.next()
		{
			destination.next(next);
		}

		if peekable_iterator.peek().is_none() {
			if !destination.is_closed() {
				destination.complete();
			}
			return OnTickIteratorSubscription {
				destination: SharedSubscriber::new(destination),
				owner_id: None,
				scheduler,
				_phantom_data: PhantomData,
			};
		}

		if destination.is_closed() {
			return OnTickIteratorSubscription {
				destination: SharedSubscriber::new(destination),
				owner_id: None,
				scheduler,
				_phantom_data: PhantomData,
			};
		}

		let owner_id = scheduler.lock().generate_cancellation_id();
		destination.add_teardown(Teardown::new_work_cancellation(owner_id, scheduler.clone()));
		let destination = SharedSubscriber::new(destination);

		{
			let mut scheduler_lock = scheduler.lock();

			let mut state = OnTickIteratorState::<Destination, Iterator> {
				observed_ticks: 0,
				emit_at_every_nth_tick: options.emit_at_every_nth_tick,
				peekable_iterator,
				destination: destination.clone(),
			};

			scheduler_lock.schedule_continuous_work(
				move |_, _context| {
					state.observed_ticks += 1;

					if state.destination.is_closed() {
						return WorkResult::Done;
					}

					if state
						.observed_ticks
						.is_multiple_of(state.emit_at_every_nth_tick)
					{
						state.observed_ticks = 0;
						if let Some(value) = state.peekable_iterator.next() {
							state.destination.next(value);
							if state.destination.is_closed() {
								WorkResult::Done
							} else if state.peekable_iterator.peek().is_none() {
								state.destination.complete();
								WorkResult::Done
							} else {
								WorkResult::Pending
							}
						} else {
							state.destination.complete();
							WorkResult::Done
						}
					} else {
						WorkResult::Pending
					}
				},
				owner_id,
			);
		}

		OnTickIteratorSubscription {
			destination,
			scheduler,
			owner_id: Some(owner_id),
			_phantom_data: PhantomData,
		}
	}
}

impl<Destination, Iterator, S> SubscriptionLike
	for OnTickIteratorSubscription<Destination, Iterator, S>
where
	Destination: 'static + Subscriber<In = Iterator::Item, InError = Never>,
	Iterator: IntoIterator,
	Iterator::Item: Signal,
	S: Scheduler,
{
	fn is_closed(&self) -> bool {
		self.destination.is_closed()
	}

	fn unsubscribe(&mut self) {
		if let Some(owner_id) = self.owner_id.take() {
			self.scheduler.lock().cancel(owner_id);
		}
		self.destination.unsubscribe();
	}
}
