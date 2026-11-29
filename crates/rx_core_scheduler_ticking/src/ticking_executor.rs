use std::{
	collections::{HashMap, HashSet},
	time::Duration,
};

use indexmap::IndexMap;
use rx_core_common::{
	ScheduledWork, ScheduledWorkAction, Scheduler, SchedulerHandle, WorkCancellationId,
	WorkContextProvider, WorkInvokeId, WorkResult, WorkTick,
};
use rx_core_macro_executor_derive::RxExecutor;

use crate::{Tick, WorkId, WorkIdGenerator};

const MAX_RECURSION_DEPTH: &str = "Recursive work exceeding `max_single_tick_recursion_depth`!";

pub trait SchedulerForTickingExecutor: Scheduler {
	fn update_tick(&mut self, tick: Tick);

	fn drain_actions(
		&mut self,
	) -> std::vec::Drain<'_, ScheduledWorkAction<Tick, Self::WorkContextProvider>>;

	/// Returns true if there are work actions queued.
	fn has_actions(&self) -> bool;
}

#[derive(RxExecutor)]
#[rx_context(C)]
#[rx_tick(Tick)]
#[rx_scheduler(S)]
pub struct TickingSchedulerExecutor<S, C>
where
	S: Scheduler<Tick = Tick, WorkContextProvider = C>,
	C: 'static + WorkContextProvider + Send + Sync,
{
	#[scheduler_handle]
	scheduler: SchedulerHandle<S>,
	current_tick: Tick,
	work_id_generator: WorkIdGenerator,
	active_work: IndexMap<
		WorkId,
		(
			WorkCancellationId,
			Box<dyn ScheduledWork<Tick = Tick, WorkContextProvider = C> + Send + Sync>,
		),
	>,
	cancellation_map: HashMap<WorkCancellationId, Vec<WorkId>>,
	invocable_work: HashMap<
		WorkInvokeId,
		Box<dyn ScheduledWork<Tick = Tick, WorkContextProvider = C> + Send + Sync>,
	>,
	invoked: Vec<WorkInvokeId>,
	already_ticked: HashSet<WorkId>,
	max_single_tick_recursion_depth: usize,
}

impl<S, C> TickingSchedulerExecutor<S, C>
where
	S: SchedulerForTickingExecutor<Tick = Tick, WorkContextProvider = C>,
	C: 'static + WorkContextProvider + Send + Sync,
{
	pub fn new(scheduler: S) -> Self {
		Self {
			current_tick: Tick::default(),
			active_work: IndexMap::default(),
			work_id_generator: WorkIdGenerator::default(),
			cancellation_map: HashMap::default(),
			invocable_work: HashMap::new(),
			invoked: Vec::new(),
			scheduler: SchedulerHandle::new(scheduler),
			already_ticked: HashSet::new(),
			max_single_tick_recursion_depth: 100,
		}
	}

	/// Used mainly for testing! (To be able to reach the limit sooner)
	///
	/// Default value: 100
	///
	/// Definitely do not lower this below 10.
	///
	/// This depth can be reached by recursively scheduling work
	/// that is then immediately scheduling work that can also be immediately
	/// executed and so on.
	///
	/// > Nested delayed work above a delay of 0 is safe, and cannot reach
	/// > this limit ever! Such work scheduled from a scheduled task can only
	/// > start from the next tick, as the "scheduled_on" time of the next
	/// > task is the already elapsed time of the current task. And the delay
	/// > accounts for that time too.
	pub fn with_max_single_tick_recursion_depth(
		self,
		max_single_tick_recursion_depth: usize,
	) -> Self {
		Self {
			max_single_tick_recursion_depth,
			..self
		}
	}

	#[inline]
	pub fn now(&self) -> Duration {
		self.current_tick.now()
	}

	/// Returns `true` when there is no active work in the executor.
	pub fn is_empty(&self) -> bool {
		self.active_work.is_empty() && self.invocable_work.is_empty()
	}

	pub fn get_current_tick(&self) -> Tick {
		self.current_tick
	}

	pub fn tick_to(&mut self, tick: Tick, context: &mut C::Item<'_>) {
		self.current_tick.update(tick);
		self.already_ticked.clear();

		// It should almost always finish in 1-2 loops, but in case something
		// causes an infinitely scheduling recursive work, it should be loud.
		for i in 0..=self.max_single_tick_recursion_depth {
			let had_actions = self.drain_scheduler_queue(tick);
			let no_work_ticked = self.tick_scheduled(tick, context);
			self.execute_invoked(tick, context);

			if no_work_ticked && !had_actions {
				break;
			}

			if i == self.max_single_tick_recursion_depth {
				panic!("{}", MAX_RECURSION_DEPTH);
			}
		}
	}

	pub fn tick(&mut self, delta: Duration, context: &mut C::Item<'_>) {
		let next_tick = self.get_current_tick() + delta;
		self.tick_to(next_tick, context);
	}

	fn execute_invoked(&mut self, tick: Tick, context: &mut C::Item<'_>) {
		for invoked_id in self.invoked.drain(..) {
			if let Some(invoked_work) = self.invocable_work.get_mut(&invoked_id) {
				let invoke_result = invoked_work.tick(tick, context);
				if matches!(invoke_result, WorkResult::Done) {
					self.invocable_work.remove(&invoked_id);
				}
			}
		}
	}

	fn drain_scheduler_queue(&mut self, tick: Tick) -> bool {
		let mut had_actions = false;

		for _ in 0..=self.max_single_tick_recursion_depth {
			let actions: Vec<_> = {
				let mut scheduler = self.scheduler.lock();
				scheduler.update_tick(tick);
				scheduler.drain_actions().collect()
			};

			if actions.is_empty() {
				break;
			}
			had_actions = true;
			for action in actions {
				match action {
					ScheduledWorkAction::<Tick, C>::Activate((cancellation_id, work)) => {
						let work_id = self.work_id_generator.get_next();
						self.active_work.insert(work_id, (cancellation_id, work));
						self.cancellation_map
							.entry(cancellation_id)
							.or_default()
							.push(work_id);
					}
					ScheduledWorkAction::AddInvoked((invoke_id, work)) => {
						self.invocable_work.insert(invoke_id, work);
					}
					ScheduledWorkAction::Invoke(invoke_id) => {
						self.invoked.push(invoke_id);
					}
					ScheduledWorkAction::CancelInvoked(cancelled_invocation_id) => {
						self.invocable_work.remove(&cancelled_invocation_id);
						self.invoked
							.retain(|invoked_id| invoked_id != &cancelled_invocation_id);
					}
					ScheduledWorkAction::Cancel(cancelled_id) => {
						if let Some(work_ids) = self.cancellation_map.remove(&cancelled_id) {
							for work_id in work_ids {
								self.active_work.shift_remove(&work_id);
							}
						}
					}
				}
			}
		}

		had_actions
	}

	fn remove_active_work(&mut self, work_id: WorkId) {
		if let Some((cancellation_id, _)) = self.active_work.shift_remove(&work_id)
			&& let Some(work_ids) = self.cancellation_map.get_mut(&cancellation_id)
		{
			work_ids.retain(|id| id != &work_id);
			if work_ids.is_empty() {
				self.cancellation_map.remove(&cancellation_id);
			}
		}
	}

	fn tick_scheduled(&mut self, tick: Tick, context: &mut C::Item<'_>) -> bool {
		if self.active_work.is_empty() {
			return true;
		}

		let work_ids_to_tick: Vec<WorkId> = self
			.active_work
			.keys()
			.copied()
			.filter(|key| !self.already_ticked.contains(key))
			.collect();

		let mut any_work_ticked = false;

		for work_id in work_ids_to_tick {
			let work_result = match self.active_work.get_mut(&work_id) {
				Some((_, work)) => {
					any_work_ticked = true;
					self.already_ticked.insert(work_id);
					work.tick(tick, context)
				}
				None => continue,
			};

			if matches!(work_result, WorkResult::Done) {
				self.remove_active_work(work_id);
			}

			self.drain_scheduler_queue(tick);
		}

		!any_work_ticked
	}
}

#[cfg(test)]
mod test {
	use std::sync::{
		Arc,
		atomic::{AtomicUsize, Ordering},
	};

	use rx_core_common::{SchedulerScheduleWorkExtension, WorkContext, WorkExecutor};

	use super::*;
	use crate::TickingScheduler;

	struct TestContextProvider;

	impl WorkContextProvider for TestContextProvider {
		type Item<'c> = TestContext;
	}

	struct TestContext;

	impl WorkContext<'_> for TestContext {}

	type TestExecutor =
		TickingSchedulerExecutor<TickingScheduler<TestContextProvider>, TestContextProvider>;

	fn tracked_work_ids(executor: &TestExecutor, cancellation_id: WorkCancellationId) -> &[WorkId] {
		executor
			.cancellation_map
			.get(&cancellation_id)
			.map_or(&[], Vec::as_slice)
	}

	#[test]
	fn should_forget_the_finished_work_of_a_shared_cancellation_id() {
		let mut executor = TestExecutor::new(TickingScheduler::default());
		let mut context = TestContext;

		let scheduler = executor.get_scheduler_handle();
		let cancellation_id = scheduler.lock().generate_cancellation_id();

		for _ in 0..10 {
			scheduler
				.lock()
				.schedule_immediate_work(|_, _| {}, cancellation_id);
			executor.tick(Duration::from_millis(1), &mut context);
		}

		assert!(executor.active_work.is_empty());
		assert!(tracked_work_ids(&executor, cancellation_id).is_empty());
		assert!(!executor.cancellation_map.contains_key(&cancellation_id));
		assert!(executor.cancellation_map.is_empty());
	}

	#[test]
	fn should_skip_work_cancelled_mid_tick_by_an_earlier_task() {
		let mut executor = TestExecutor::new(TickingScheduler::default());
		let mut context = TestContext;

		let scheduler = executor.get_scheduler_handle();
		let cancel_id_a = scheduler.lock().generate_cancellation_id();
		let cancel_id_b = scheduler.lock().generate_cancellation_id();

		let b_ran = Arc::new(AtomicUsize::new(0));
		let b_ran_clone = b_ran.clone();
		let scheduler_for_a = scheduler.clone();

		{
			let mut locked = scheduler.lock();
			locked.schedule_immediate_work(
				move |_, _| {
					scheduler_for_a.lock().cancel(cancel_id_b);
				},
				cancel_id_a,
			);
			locked.schedule_immediate_work(
				move |_, _| {
					b_ran_clone.fetch_add(1, Ordering::Relaxed);
				},
				cancel_id_b,
			);
		}

		executor.tick(Duration::from_millis(1), &mut context);

		assert_eq!(b_ran.load(Ordering::Relaxed), 0);
		assert!(executor.is_empty());
		assert!(executor.cancellation_map.is_empty());
	}

	#[test]
	fn should_skip_sibling_work_cancelled_mid_tick_under_same_cancellation_id() {
		let mut executor = TestExecutor::new(TickingScheduler::default());
		let mut context = TestContext;

		let scheduler = executor.get_scheduler_handle();
		let shared_cancel_id = scheduler.lock().generate_cancellation_id();

		let b_ran = Arc::new(AtomicUsize::new(0));
		let b_ran_clone = b_ran.clone();
		let scheduler_for_a = scheduler.clone();

		{
			let mut locked = scheduler.lock();
			locked.schedule_immediate_work(
				move |_, _| {
					scheduler_for_a.lock().cancel(shared_cancel_id);
				},
				shared_cancel_id,
			);
			locked.schedule_immediate_work(
				move |_, _| {
					b_ran_clone.fetch_add(1, Ordering::Relaxed);
				},
				shared_cancel_id,
			);
		}

		executor.tick(Duration::from_millis(1), &mut context);

		assert_eq!(b_ran.load(Ordering::Relaxed), 0);
		assert!(executor.is_empty());
		assert!(executor.cancellation_map.is_empty());
	}

	#[test]
	fn should_keep_tracking_the_unfinished_work_of_a_shared_cancellation_id() {
		let mut executor = TestExecutor::new(TickingScheduler::default());
		let mut context = TestContext;

		let scheduler = executor.get_scheduler_handle();
		let cancellation_id = scheduler.lock().generate_cancellation_id();

		scheduler
			.lock()
			.schedule_immediate_work(|_, _| {}, cancellation_id);

		let continuous_ticks = Arc::new(AtomicUsize::new(0));
		let counter = continuous_ticks.clone();
		scheduler.lock().schedule_continuous_work(
			move |_, _| {
				counter.fetch_add(1, Ordering::Relaxed);
				WorkResult::Pending
			},
			cancellation_id,
		);
		scheduler
			.lock()
			.schedule_immediate_work(|_, _| {}, cancellation_id);

		executor.tick(Duration::from_millis(1), &mut context);
		assert_eq!(
			tracked_work_ids(&executor, cancellation_id),
			executor.active_work.keys().copied().collect::<Vec<_>>()
		);
		let ticked_before_cancel = continuous_ticks.load(Ordering::Relaxed);
		assert_eq!(ticked_before_cancel, 1);

		scheduler.lock().cancel(cancellation_id);
		executor.tick(Duration::from_millis(1), &mut context);

		assert_eq!(
			continuous_ticks.load(Ordering::Relaxed),
			ticked_before_cancel
		);
		assert!(executor.active_work.is_empty());
	}
}
