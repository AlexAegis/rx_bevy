use std::{
	collections::VecDeque,
	sync::{Arc, Mutex, MutexGuard, PoisonError},
	thread::{self, ThreadId},
};

use rx_core_common::{ObserverNotification, RxObserver, Signal};

const MAX_DEFERRED_DRAIN_ROUNDS: usize = 64;

fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
	mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

struct TapReentrancy<In, InError>
where
	In: Signal,
	InError: Signal,
{
	owner: Option<ThreadId>,
	deferred: VecDeque<ObserverNotification<In, InError>>,
}

struct OwnerGuard<'a, In, InError>
where
	In: Signal,
	InError: Signal,
{
	reentrancy: &'a Mutex<TapReentrancy<In, InError>>,
}

impl<'a, In, InError> OwnerGuard<'a, In, InError>
where
	In: Signal,
	InError: Signal,
{
	fn enter(reentrancy: &'a Mutex<TapReentrancy<In, InError>>, thread_id: ThreadId) -> Self {
		let mut state = lock_unpoisoned(reentrancy);
		state.owner = Some(thread_id);
		Self { reentrancy }
	}
}

impl<In, InError> Drop for OwnerGuard<'_, In, InError>
where
	In: Signal,
	InError: Signal,
{
	fn drop(&mut self) {
		let mut state = lock_unpoisoned(self.reentrancy);
		state.owner = None;
		state.deferred.clear();
	}
}

struct SharedTapInner<TapDestination>
where
	TapDestination: 'static + RxObserver + Send + Sync,
{
	destination: Mutex<TapDestination>,
	reentrancy: Mutex<TapReentrancy<TapDestination::In, TapDestination::InError>>,
}

pub struct SharedTapDestination<TapDestination>
where
	TapDestination: 'static + RxObserver + Send + Sync,
{
	inner: Arc<SharedTapInner<TapDestination>>,
}

impl<TapDestination> Clone for SharedTapDestination<TapDestination>
where
	TapDestination: 'static + RxObserver + Send + Sync,
{
	fn clone(&self) -> Self {
		Self {
			inner: self.inner.clone(),
		}
	}
}

impl<TapDestination> SharedTapDestination<TapDestination>
where
	TapDestination: 'static + RxObserver + Send + Sync,
{
	pub fn new(destination: TapDestination) -> Self {
		Self {
			inner: Arc::new(SharedTapInner {
				destination: Mutex::new(destination),
				reentrancy: Mutex::new(TapReentrancy {
					owner: None,
					deferred: VecDeque::new(),
				}),
			}),
		}
	}

	fn deliver(
		destination: &mut TapDestination,
		notification: ObserverNotification<TapDestination::In, TapDestination::InError>,
	) {
		match notification {
			ObserverNotification::Next(next) => destination.next(next),
			ObserverNotification::Error(error) => destination.error(error),
			ObserverNotification::Complete => destination.complete(),
		}
	}

	fn send(
		&self,
		notification: ObserverNotification<TapDestination::In, TapDestination::InError>,
	) {
		let current_thread = thread::current().id();
		{
			let mut state = lock_unpoisoned(&self.inner.reentrancy);
			if state.owner == Some(current_thread) {
				state.deferred.push_back(notification);
				return;
			}
		}

		let mut destination = lock_unpoisoned(&self.inner.destination);
		let _owner_guard = OwnerGuard::enter(&self.inner.reentrancy, current_thread);

		Self::deliver(&mut destination, notification);

		for _ in 0..MAX_DEFERRED_DRAIN_ROUNDS {
			let batch = {
				let mut state = lock_unpoisoned(&self.inner.reentrancy);
				if state.deferred.is_empty() {
					return;
				}
				std::mem::take(&mut state.deferred)
			};

			for deferred_notification in batch {
				Self::deliver(&mut destination, deferred_notification);
			}
		}
	}

	#[inline]
	pub fn next(&self, next: TapDestination::In) {
		self.send(ObserverNotification::Next(next));
	}

	#[inline]
	pub fn error(&self, error: TapDestination::InError) {
		self.send(ObserverNotification::Error(error));
	}

	#[inline]
	pub fn complete(&self) {
		self.send(ObserverNotification::Complete);
	}
}
