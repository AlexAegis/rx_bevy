use std::{
	collections::VecDeque,
	sync::{
		Arc, Mutex,
		atomic::{AtomicBool, Ordering},
	},
	thread::ThreadId,
};

use derive_where::derive_where;
use rx_core_common::{
	ErasedSubscriber, LockWithPoisonBehavior, Observable, RxObserver, SharedSubscriber,
	SharedSubscription, Signal, Subscriber, SubscriptionLike, TeardownCollectionExtension,
};

use crate::internal::RetrySubscriber;

#[derive(Default)]
pub(crate) struct LastSubscriptionSlot {
	closed: bool,
	subscription: Option<SharedSubscription>,
}

#[derive_where(Clone)]
pub(crate) struct RetryContext<OutError>
where
	OutError: Signal,
{
	pub(crate) outer_subscription: SharedSubscription,
	pub(crate) last_subscription: Arc<Mutex<LastSubscriptionSlot>>,
	pub(crate) caught_error: Arc<Mutex<Option<OutError>>>,
	pub(crate) in_subscribe: Arc<AtomicBool>,
	pub(crate) max_retries: usize,
}

impl<OutError> RetryContext<OutError>
where
	OutError: Signal,
{
	pub(crate) fn new(max_retries: usize) -> Self {
		let mut outer_subscription = SharedSubscription::default();
		let last_subscription = Arc::new(Mutex::new(LastSubscriptionSlot::default()));
		let last_subscription_on_unsubscribe = last_subscription.clone();
		outer_subscription.add_fn(move || {
			let to_unsubscribe = {
				let mut slot = last_subscription_on_unsubscribe.lock_ignore_poison();
				slot.closed = true;
				slot.subscription.take()
			};
			if let Some(mut sub) = to_unsubscribe
				&& !sub.is_closed()
			{
				sub.unsubscribe();
			}
		});
		Self {
			outer_subscription,
			last_subscription,
			caught_error: Arc::new(Mutex::new(None)),
			in_subscribe: Arc::new(AtomicBool::new(false)),
			max_retries,
		}
	}
}

pub(crate) struct PendingRetryOperation<Out, OutError>
where
	Out: Signal,
	OutError: Signal,
{
	destination: SharedSubscriber<ErasedSubscriber<Out, OutError>>,
	context: RetryContext<OutError>,
	initial_error: Option<OutError>,
	retries_used: usize,
}

#[derive_where(Default)]
pub(crate) struct RetryDispatchState<Out, OutError>
where
	Out: Signal,
	OutError: Signal,
{
	active_thread: Option<ThreadId>,
	pending: VecDeque<PendingRetryOperation<Out, OutError>>,
}

#[derive_where(Default)]
struct PendingRetryCleanupGuard<Out, OutError>
where
	Out: Signal,
	OutError: Signal,
{
	pending: VecDeque<PendingRetryOperation<Out, OutError>>,
}

impl<Out, OutError> Drop for PendingRetryCleanupGuard<Out, OutError>
where
	Out: Signal,
	OutError: Signal,
{
	fn drop(&mut self) {
		for mut op in self.pending.drain(..) {
			if !op.destination.is_closed() {
				op.destination.unsubscribe();
			}
			if !op.context.outer_subscription.is_closed() {
				op.context.outer_subscription.unsubscribe();
			}
		}
	}
}

struct ActiveThreadGuard<'a, Out, OutError>
where
	Out: Signal,
	OutError: Signal,
{
	dispatch_state: Arc<Mutex<RetryDispatchState<Out, OutError>>>,
	pending_cleanup: &'a mut PendingRetryCleanupGuard<Out, OutError>,
}

impl<Out, OutError> Drop for ActiveThreadGuard<'_, Out, OutError>
where
	Out: Signal,
	OutError: Signal,
{
	fn drop(&mut self) {
		let mut state = self.dispatch_state.lock_ignore_poison();
		state.active_thread = None;
		if std::thread::panicking() {
			self.pending_cleanup.pending = std::mem::take(&mut state.pending);
		}
	}
}

struct InSubscribeGuard {
	in_subscribe: Arc<AtomicBool>,
}

impl Drop for InSubscribeGuard {
	fn drop(&mut self) {
		self.in_subscribe.store(false, Ordering::Release);
	}
}

fn execute_attempts<Source, Destination>(
	source: &mut Source,
	source_arc: &Arc<Mutex<Source>>,
	dispatch_state: &Arc<Mutex<RetryDispatchState<Source::Out, Source::OutError>>>,
	shared_destination: &mut SharedSubscriber<Destination>,
	context: &mut RetryContext<Source::OutError>,
	mut retries_used: usize,
	mut pending_error: Option<Source::OutError>,
) where
	Source: 'static + Observable + Send + Sync,
	Destination: 'static + Subscriber<In = Source::Out, InError = Source::OutError>,
{
	loop {
		if pending_error.is_some() {
			if retries_used >= context.max_retries {
				if let Some(error) = pending_error.take() {
					shared_destination.error(error);
				}
				shared_destination.unsubscribe();
				context.outer_subscription.unsubscribe();
				break;
			}
			retries_used += 1;
		}

		if shared_destination.is_closed() || context.outer_subscription.is_closed() {
			if !shared_destination.is_closed() {
				shared_destination.unsubscribe();
			}
			if !context.outer_subscription.is_closed() {
				context.outer_subscription.unsubscribe();
			}
			break;
		}

		let previous = context
			.last_subscription
			.lock_ignore_poison()
			.subscription
			.take();
		if let Some(mut previous) = previous
			&& !previous.is_closed()
		{
			previous.unsubscribe();
		}
		context.caught_error.lock_ignore_poison().take();

		context.in_subscribe.store(true, Ordering::Release);
		let in_subscribe_guard = InSubscribeGuard {
			in_subscribe: context.in_subscribe.clone(),
		};

		let next_subscription = source.subscribe(RetrySubscriber::new(
			source_arc.clone(),
			dispatch_state.clone(),
			shared_destination.clone(),
			context.clone(),
			retries_used,
		));

		drop(in_subscribe_guard);

		if !next_subscription.is_closed() {
			let shared_next = SharedSubscription::new(next_subscription);
			let rejected = {
				let mut slot = context.last_subscription.lock_ignore_poison();
				if slot.closed
					|| context.outer_subscription.is_closed()
					|| shared_destination.is_closed()
				{
					Some(shared_next)
				} else {
					slot.subscription.replace(shared_next);
					None
				}
			};
			if let Some(mut rejected) = rejected
				&& !rejected.is_closed()
			{
				rejected.unsubscribe();
			}
		}

		if let Some(new_error) = context.caught_error.lock_ignore_poison().take() {
			let failed = context
				.last_subscription
				.lock_ignore_poison()
				.subscription
				.take();
			if let Some(mut failed) = failed
				&& !failed.is_closed()
			{
				failed.unsubscribe();
			}
			pending_error = Some(new_error);
			continue;
		}

		break;
	}
}

pub(crate) fn dispatch_retry_operation<Source, Destination>(
	source_arc: &Arc<Mutex<Source>>,
	dispatch_state: &Arc<Mutex<RetryDispatchState<Source::Out, Source::OutError>>>,
	shared_destination: &mut SharedSubscriber<Destination>,
	context: &mut RetryContext<Source::OutError>,
	retries_used: usize,
	initial_error: Option<Source::OutError>,
) where
	Source: 'static + Observable + Send + Sync,
	Destination: 'static + Subscriber<In = Source::Out, InError = Source::OutError>,
{
	let current_thread = std::thread::current().id();
	{
		let mut state = dispatch_state.lock_ignore_poison();
		if state.active_thread == Some(current_thread) {
			state.pending.push_back(PendingRetryOperation {
				destination: SharedSubscriber::new(ErasedSubscriber::new(
					shared_destination.clone(),
				)),
				context: context.clone(),
				initial_error,
				retries_used,
			});
			return;
		}
	}

	let mut pending_cleanup = PendingRetryCleanupGuard::default();

	let mut source_guard = source_arc.lock_ignore_poison();
	dispatch_state.lock_ignore_poison().active_thread = Some(current_thread);
	let _active_guard = ActiveThreadGuard {
		dispatch_state: dispatch_state.clone(),
		pending_cleanup: &mut pending_cleanup,
	};

	execute_attempts(
		&mut *source_guard,
		source_arc,
		dispatch_state,
		shared_destination,
		context,
		retries_used,
		initial_error,
	);

	while let Some(mut op) = dispatch_state.lock_ignore_poison().pending.pop_front() {
		execute_attempts(
			&mut *source_guard,
			source_arc,
			dispatch_state,
			&mut op.destination,
			&mut op.context,
			op.retries_used,
			op.initial_error,
		);
	}
}
