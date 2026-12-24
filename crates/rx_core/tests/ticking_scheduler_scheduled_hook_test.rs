use std::{
	sync::{Arc, Mutex},
	time::Duration,
};

use rx_core::prelude::*;
use rx_core_scheduler_ticking::Tick;
use rx_core_testing::prelude::*;

#[derive(Debug, PartialEq)]
enum WorkEvent {
	Scheduled(Duration),
	Ticked(Duration),
}

struct RecordingWork {
	events: Arc<Mutex<Vec<WorkEvent>>>,
}

impl WithWorkInputOutput for RecordingWork {
	type Tick = Tick;
}

impl WithWorkContextProvider for RecordingWork {
	type WorkContextProvider = MockContextProvider;
}

impl ScheduledWork for RecordingWork {
	fn tick(&mut self, tick: Self::Tick, _context: &mut MockContext) -> WorkResult {
		self.events
			.lock()
			.unwrap()
			.push(WorkEvent::Ticked(tick.now()));
		WorkResult::Pending
	}

	fn on_scheduled_hook(&mut self, tick_input: Self::Tick) {
		self.events
			.lock()
			.unwrap()
			.push(WorkEvent::Scheduled(tick_input.now()));
	}
}

#[test]
fn should_call_the_scheduled_hook_once_with_the_current_tick_when_scheduling_work() {
	let mut executor = MockExecutor::default();
	let scheduler = executor.get_scheduler_handle();
	let events = Arc::new(Mutex::new(Vec::new()));
	executor.tick(Duration::from_millis(500));

	let cancellation_id = scheduler.lock().generate_cancellation_id();
	scheduler.lock().schedule_work(
		RecordingWork {
			events: events.clone(),
		},
		cancellation_id,
	);
	executor.tick(Duration::from_millis(100));
	executor.tick(Duration::from_millis(100));

	assert_eq!(
		*events.lock().unwrap(),
		[
			WorkEvent::Scheduled(Duration::from_millis(500)),
			WorkEvent::Ticked(Duration::from_millis(600)),
			WorkEvent::Ticked(Duration::from_millis(700)),
		]
	);
}

#[test]
fn should_call_the_scheduled_hook_when_scheduling_invoked_work_and_not_when_invoking_it() {
	let mut executor = MockExecutor::default();
	let scheduler = executor.get_scheduler_handle();
	let events = Arc::new(Mutex::new(Vec::new()));
	executor.tick(Duration::from_millis(500));

	let invoke_id = scheduler.lock().generate_invoke_id();
	scheduler.lock().schedule_invoked_work(
		RecordingWork {
			events: events.clone(),
		},
		invoke_id,
	);
	executor.tick(Duration::from_millis(100));
	scheduler.lock().invoke(invoke_id);
	executor.tick(Duration::from_millis(100));

	assert_eq!(
		*events.lock().unwrap(),
		[
			WorkEvent::Scheduled(Duration::from_millis(500)),
			WorkEvent::Ticked(Duration::from_millis(700)),
		]
	);
}
