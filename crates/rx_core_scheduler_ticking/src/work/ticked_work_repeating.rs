use core::{marker::PhantomData, num::NonZero, time::Duration};

use derive_where::derive_where;
use rx_core_common::{
	PhantomInvariant, RepeatedTaskFactory, ScheduledRepeatedWork, ScheduledWork,
	WorkContextProvider, WorkResult, WorkTick,
};
use rx_core_macro_work_derive::RxWork;

use crate::Tick;

pub struct TickedRepeatingWorkFactory<C>
where
	C: WorkContextProvider,
{
	_phantom_data: PhantomInvariant<C>,
}

impl<C> RepeatedTaskFactory<Tick, C> for TickedRepeatingWorkFactory<C>
where
	C: 'static + WorkContextProvider,
{
	type Item<Work>
		= TickedRepeatingWork<Work, C>
	where
		Work: ScheduledRepeatedWork<Tick, C>;

	fn new<Work>(
		work: Work,
		interval: Duration,
		start_immediately: bool,
		max_work_per_tick: NonZero<usize>,
	) -> Self::Item<Work>
	where
		Work: ScheduledRepeatedWork<Tick, C>,
	{
		TickedRepeatingWork {
			start_immediately,
			consumed_until: Tick::default(),
			current_tick: Tick::default(),
			interval,
			max_work_per_tick,
			work,
			_phantom_data: PhantomData,
		}
	}
}

#[derive(RxWork)]
#[rx_tick(Tick)]
#[rx_context(C)]
#[derive_where(Debug)]
pub struct TickedRepeatingWork<Work, C>
where
	Work: ScheduledRepeatedWork<Tick, C>,
	C: WorkContextProvider,
{
	/// The work will be executed on the first tick too, regardless if the timer
	/// had elapsed or not.
	start_immediately: bool,
	consumed_until: Tick,
	current_tick: Tick,
	interval: Duration,
	max_work_per_tick: NonZero<usize>,
	#[derive_where(skip(Debug))]
	work: Work,
	_phantom_data: PhantomInvariant<C>,
}

impl<Work, C> ScheduledWork for TickedRepeatingWork<Work, C>
where
	Work: ScheduledRepeatedWork<Tick, C>,
	C: WorkContextProvider,
{
	fn tick(&mut self, tick_input: Self::Tick, context: &mut C::Item<'_>) -> WorkResult {
		self.current_tick.update(tick_input);

		let mut work_result = WorkResult::Pending;
		let max_executions = self.max_work_per_tick.get();
		let mut executions: usize = 0;

		if self.start_immediately {
			self.start_immediately = false;
			work_result += (self.work)(tick_input, context);
			executions += 1;
			if self.interval.is_zero() || matches!(work_result, WorkResult::Done) {
				return work_result;
			}
		}

		if self.interval.is_zero() {
			if self.consumed_until <= self.current_tick {
				work_result += (self.work)(tick_input, context);
			}
			return work_result;
		}

		while executions < max_executions
			&& !matches!(work_result, WorkResult::Done)
			&& self
				.current_tick
				.now()
				.saturating_sub(self.consumed_until.now())
				>= self.interval
		{
			work_result += (self.work)(tick_input, context);
			self.consumed_until += self.interval;
			executions += 1;
		}

		if !matches!(work_result, WorkResult::Done) {
			let remaining = self
				.current_tick
				.now()
				.saturating_sub(self.consumed_until.now());
			let interval_nanos = self.interval.as_nanos();
			let skipped = remaining.as_nanos() / interval_nanos;
			if skipped > 0 {
				let advance_nanos = skipped * interval_nanos;
				let advance_secs = u64::try_from(advance_nanos / 1_000_000_000).unwrap_or(u64::MAX);
				let advance_subsec_nanos =
					u32::try_from(advance_nanos % 1_000_000_000).unwrap_or(0);
				self.consumed_until += Duration::new(advance_secs, advance_subsec_nanos);
			}
		}

		work_result
	}

	fn on_scheduled_hook(&mut self, tick_input: Self::Tick) {
		self.consumed_until.update(tick_input);
		self.current_tick.update(tick_input);
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use rx_core_common::WorkContext;
	use std::sync::{
		Arc,
		atomic::{AtomicUsize, Ordering},
	};

	struct TestContextProvider;

	impl WorkContextProvider for TestContextProvider {
		type Item<'c> = TestContext;
	}

	struct TestContext;

	impl WorkContext<'_> for TestContext {}

	#[test]
	fn should_skip_excess_intervals_in_constant_time_on_large_tick_delta() {
		let executions = Arc::new(AtomicUsize::new(0));
		let executions_clone = executions.clone();
		let mut work = TickedRepeatingWorkFactory::<TestContextProvider>::new(
			move |_, _| {
				executions_clone.fetch_add(1, Ordering::Relaxed);
				WorkResult::Pending
			},
			Duration::from_nanos(1),
			false,
			NonZero::<usize>::MIN,
		);
		let mut context = TestContext;

		let result = work.tick(Tick::new(Duration::from_secs(10)), &mut context);
		assert!(matches!(result, WorkResult::Pending));
		assert_eq!(executions.load(Ordering::Relaxed), 1);
		assert_eq!(work.consumed_until.now(), Duration::from_secs(10));

		let next_result = work.tick(
			Tick::new(Duration::from_secs(10) + Duration::from_nanos(1)),
			&mut context,
		);
		assert!(matches!(next_result, WorkResult::Pending));
		assert_eq!(executions.load(Ordering::Relaxed), 2);
		assert_eq!(
			work.consumed_until.now(),
			Duration::from_secs(10) + Duration::from_nanos(1)
		);
	}
}
