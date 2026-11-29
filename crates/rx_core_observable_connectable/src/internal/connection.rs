use derive_where::derive_where;
use rx_core_common::{SubscriptionLike, SubscriptionWithTeardown};

use crate::observable::ConnectionHandle;

pub(crate) enum ConnectSlot<Subscription>
where
	Subscription: SubscriptionWithTeardown,
{
	Existing(ConnectionHandle<Subscription>),
	Started(ConnectionHandle<Subscription>),
}

#[derive_where(Default)]
pub(crate) struct Connection<Subscription>
where
	Subscription: SubscriptionWithTeardown,
{
	connection: Option<ConnectionHandle<Subscription>>,
}

impl<Subscription> Connection<Subscription>
where
	Subscription: SubscriptionWithTeardown,
{
	pub(crate) fn begin_connect(&mut self) -> ConnectSlot<Subscription> {
		if let Some(active) = self.get_active_connection() {
			return ConnectSlot::Existing(active);
		}

		let pending = ConnectionHandle::new_pending();
		self.connection = Some(pending.clone());
		ConnectSlot::Started(pending)
	}

	pub(crate) fn take_for_disconnect(&mut self) -> Option<ConnectionHandle<Subscription>> {
		self.connection.take()
	}

	pub(crate) fn clear_if_same(&mut self, handle: &ConnectionHandle<Subscription>) {
		if self
			.connection
			.as_ref()
			.is_some_and(|existing| existing.ptr_eq(handle))
		{
			self.connection = None;
		}
	}

	pub(crate) fn is_connected(&self) -> bool {
		if let Some(connection) = self.connection.as_ref() {
			!connection.is_closed()
		} else {
			false
		}
	}

	pub(crate) fn get_active_connection(&mut self) -> Option<ConnectionHandle<Subscription>> {
		self.connection
			.as_ref()
			.filter(|connection| !connection.is_closed())
			.cloned()
	}
}
