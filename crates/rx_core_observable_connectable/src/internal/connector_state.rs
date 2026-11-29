use std::{
	collections::VecDeque,
	sync::{Arc, Mutex},
	thread::ThreadId,
};

use derive_where::derive_where;
use rx_core_common::{
	LockWithPoisonBehavior, Observable, ObservableOutput, Provider, SubjectLike, SubscriptionLike,
	SubscriptionWithTeardown, TeardownCollection,
};
use rx_core_macro_observable_derive::RxObservable;

use crate::{
	internal::{ConnectSlot, Connection, ConnectionState, ConnectionSubscriber},
	observable::{ConnectableOptions, ConnectionHandle, ConnectionSubscription},
};

#[derive_where(Default)]
struct ConnectDispatchState<Subscription>
where
	Subscription: SubscriptionWithTeardown,
{
	active_thread: Option<ThreadId>,
	pending: VecDeque<ConnectionHandle<Subscription>>,
}

struct PendingConnectCleanupGuard<Subscription>
where
	Subscription: SubscriptionWithTeardown,
{
	connection: Arc<Mutex<Connection<Subscription>>>,
	handles: VecDeque<ConnectionHandle<Subscription>>,
}

impl<Subscription> Drop for PendingConnectCleanupGuard<Subscription>
where
	Subscription: SubscriptionWithTeardown,
{
	fn drop(&mut self) {
		for mut handle in self.handles.drain(..) {
			self.connection.lock_ignore_poison().clear_if_same(&handle);
			if !handle.is_closed() {
				handle.unsubscribe();
			}
		}
	}
}

struct ActiveConnectThreadGuard<'a, Subscription>
where
	Subscription: SubscriptionWithTeardown,
{
	dispatch_state: Arc<Mutex<ConnectDispatchState<Subscription>>>,
	in_flight: Option<ConnectionHandle<Subscription>>,
	pending_cleanup: &'a mut PendingConnectCleanupGuard<Subscription>,
}

impl<Subscription> Drop for ActiveConnectThreadGuard<'_, Subscription>
where
	Subscription: SubscriptionWithTeardown,
{
	fn drop(&mut self) {
		let mut state = self.dispatch_state.lock_ignore_poison();
		state.active_thread = None;
		if let Some(in_flight) = self.in_flight.take() {
			self.pending_cleanup.handles.push_back(in_flight);
		}
		if std::thread::panicking() {
			self.pending_cleanup
				.handles
				.extend(std::mem::take(&mut state.pending));
		}
	}
}

#[derive_where(Clone)]
#[derive(RxObservable)]
#[rx_out(<ConnectorProvider::Provided as ObservableOutput>::Out)]
#[rx_out_error(<ConnectorProvider::Provided as ObservableOutput>::OutError)]
pub(crate) struct ConnectorState<Source, ConnectorProvider>
where
	Source: Observable,
	ConnectorProvider: 'static + Provider,
	ConnectorProvider::Provided: SubjectLike<In = Source::Out, InError = Source::OutError> + Clone,
	ConnectionSubscription<Source, ConnectorProvider::Provided>: 'static + TeardownCollection,
{
	/// Upon connection, the connector subject will subscribe to this source
	/// observable
	source: Arc<Mutex<Source>>,

	/// Upon subscription this connector subject is what will be used as the
	/// source
	connector: Arc<Mutex<Option<ConnectorProvider::Provided>>>,

	connection: Arc<Mutex<Connection<ConnectionSubscription<Source, ConnectorProvider::Provided>>>>,

	connection_state: Arc<Mutex<ConnectionState>>,

	options: Arc<Mutex<ConnectableOptions<ConnectorProvider>>>,

	dispatch_state: Arc<
		Mutex<ConnectDispatchState<ConnectionSubscription<Source, ConnectorProvider::Provided>>>,
	>,
}

impl<Source, ConnectorProvider> ConnectorState<Source, ConnectorProvider>
where
	Source: Observable,
	ConnectorProvider: 'static + Provider,
	ConnectorProvider::Provided: SubjectLike<In = Source::Out, InError = Source::OutError> + Clone,
	ConnectionSubscription<Source, ConnectorProvider::Provided>: 'static + TeardownCollection,
{
	pub(crate) fn new(
		source: Source,
		connection: Arc<
			Mutex<Connection<ConnectionSubscription<Source, ConnectorProvider::Provided>>>,
		>,
		connection_state: Arc<Mutex<ConnectionState>>,
		options: ConnectableOptions<ConnectorProvider>,
	) -> Self {
		Self {
			source: Arc::new(Mutex::new(source)),
			connector: Arc::new(Mutex::new(None)),
			connection,
			connection_state,
			options: Arc::new(Mutex::new(options)),
			dispatch_state: Arc::new(Mutex::new(ConnectDispatchState::default())),
		}
	}

	pub(crate) fn get_connector(&self) -> ConnectorProvider::Provided {
		let mut connector = self.connector.lock_ignore_poison();
		connector
			.get_or_insert_with(|| {
				self.options
					.lock_ignore_poison()
					.connector_provider
					.provide()
			})
			.clone()
	}

	fn build_connection_subscriber(&self) -> ConnectionSubscriber<ConnectorProvider::Provided> {
		let connector = self.get_connector();
		let (reset_connector_on_disconnect, reset_on_complete, reset_on_error) = {
			let options = self.options.lock_ignore_poison();
			(
				options.reset_connector_on_disconnect,
				options.reset_connector_on_complete,
				options.reset_connector_on_error,
			)
		};

		let connection_on_complete = self.connection_state.clone();
		let connection_on_error = self.connection_state.clone();
		let connector_on_complete = self.connector.clone();
		let connector_on_error = self.connector.clone();
		let connector_on_unsubscribe = self.connector.clone();

		ConnectionSubscriber::new(
			connector,
			Box::new(move || {
				let old_connector = {
					let mut connection_state = connection_on_complete.lock_ignore_poison();
					let old = if reset_on_complete {
						connection_state.reset();
						connector_on_complete.lock_ignore_poison().take()
					} else {
						None
					};
					connection_state.completed();
					old
				};
				drop(old_connector);
			}),
			Box::new(move || {
				let old_connector = {
					let mut connection_state = connection_on_error.lock_ignore_poison();
					let old = if reset_on_error {
						connection_state.reset();
						connector_on_error.lock_ignore_poison().take()
					} else {
						None
					};
					connection_state.errored();
					old
				};
				drop(old_connector);
			}),
			Box::new(move || {
				if reset_connector_on_disconnect {
					let old_connector = connector_on_unsubscribe.lock_ignore_poison().take();
					drop(old_connector);
				}
			}),
		)
	}

	pub(crate) fn connect(
		&self,
	) -> ConnectionHandle<ConnectionSubscription<Source, ConnectorProvider::Provided>> {
		let handle = match self.connection.lock_ignore_poison().begin_connect() {
			ConnectSlot::Existing(active) => return active,
			ConnectSlot::Started(pending) => pending,
		};

		let current_thread = std::thread::current().id();
		{
			let mut dispatch = self.dispatch_state.lock_ignore_poison();
			if dispatch.active_thread == Some(current_thread) {
				dispatch.pending.push_back(handle.clone());
				return handle;
			}
		}

		let mut pending_cleanup = PendingConnectCleanupGuard {
			connection: self.connection.clone(),
			handles: VecDeque::new(),
		};

		let mut source_guard = self.source.lock_ignore_poison();
		self.dispatch_state.lock_ignore_poison().active_thread = Some(current_thread);
		let mut active_guard = ActiveConnectThreadGuard {
			dispatch_state: self.dispatch_state.clone(),
			in_flight: None,
			pending_cleanup: &mut pending_cleanup,
		};

		let mut current_handle = Some(handle.clone());
		while let Some(next_handle) = current_handle {
			if next_handle.is_closed() {
				self.connection
					.lock_ignore_poison()
					.clear_if_same(&next_handle);
			} else {
				active_guard.in_flight = Some(next_handle.clone());
				let connection_subscriber = self.build_connection_subscriber();
				let new_connection = source_guard.subscribe(connection_subscriber);

				next_handle.activate(new_connection);
				active_guard.in_flight = None;
				if next_handle.is_closed() {
					self.connection
						.lock_ignore_poison()
						.clear_if_same(&next_handle);
				}
			}

			current_handle = self.dispatch_state.lock_ignore_poison().pending.pop_front();
		}

		handle
	}

	pub(crate) fn disconnect(&self) -> bool {
		let connection = self.connection.lock_ignore_poison().take_for_disconnect();
		if let Some(mut connection) = connection
			&& !connection.is_closed()
		{
			connection.unsubscribe();
			return true;
		}
		false
	}

	pub(crate) fn reset(&self) {
		self.disconnect();
		let old_connector = self.connector.lock_ignore_poison().take();
		drop(old_connector);
	}
}
