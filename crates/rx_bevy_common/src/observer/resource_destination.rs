use core::marker::PhantomData;
use std::sync::{Arc, Mutex};

use bevy_ecs::{component::Mutable, resource::Resource, world::Mut};
use bevy_log::warn;
use disqualified::ShortName;
use rx_core_common::{
	ObserverNotification, PhantomInvariant, RxObserver, Scheduler, SchedulerHandle,
	SchedulerScheduleWorkExtension, Signal, WorkCancellationId,
};
use rx_core_macro_observer_derive::RxObserver;

use crate::RxBevyContext;

#[derive(RxObserver, Clone, Debug)]
#[rx_in(In)]
#[rx_in_error(InError)]
pub struct ResourceDestination<In, InError, R, ResourceWriter, S>
where
	In: Signal,
	InError: Signal,
	R: Resource<Mutability = Mutable>,
	ResourceWriter: 'static + FnMut(Mut<'_, R>, ObserverNotification<In, InError>) + Send + Sync,
	S: Scheduler<WorkContextProvider = RxBevyContext>,
{
	writer: Arc<Mutex<ResourceWriter>>,
	owner_id: WorkCancellationId,
	scheduler: SchedulerHandle<S>,
	_phantom_data: PhantomInvariant<(In, InError, R)>,
}

impl<In, InError, R, ResourceWriter, S> ResourceDestination<In, InError, R, ResourceWriter, S>
where
	In: Signal,
	InError: Signal,
	R: Resource<Mutability = Mutable>,
	ResourceWriter: 'static + FnMut(Mut<'_, R>, ObserverNotification<In, InError>) + Send + Sync,
	S: Scheduler<WorkContextProvider = RxBevyContext>,
{
	pub fn new(writer: ResourceWriter, scheduler: SchedulerHandle<S>) -> Self {
		let owner_id = scheduler.lock().generate_cancellation_id();
		Self {
			writer: Arc::new(Mutex::new(writer)),
			owner_id,
			scheduler,
			_phantom_data: PhantomData,
		}
	}

	fn schedule_notification(&self, notification: ObserverNotification<In, InError>) {
		let writer = self.writer.clone();
		self.scheduler.lock().schedule_immediate_work(
			move |_, context| {
				let mut writer = match writer.lock() {
					Ok(writer) => writer,
					Err(_) => {
						warn!(
							"ResourceDestination<{}> writer lock is poisoned; dropping signal",
							ShortName::of::<R>(),
						);
						return;
					}
				};

				let Some(resource) = context.deferred_world.get_resource_mut::<R>() else {
					warn!(
						"ResourceDestination<{}> resource is missing; dropping signal",
						ShortName::of::<R>(),
					);
					return;
				};

				(writer)(resource, notification);
			},
			self.owner_id,
		);
	}
}

impl<In, InError, R, ResourceWriter, S> RxObserver
	for ResourceDestination<In, InError, R, ResourceWriter, S>
where
	In: Signal,
	InError: Signal,
	R: Resource<Mutability = Mutable>,
	ResourceWriter: 'static + FnMut(Mut<'_, R>, ObserverNotification<In, InError>) + Send + Sync,
	S: Scheduler<WorkContextProvider = RxBevyContext>,
{
	fn next(&mut self, next: Self::In) {
		self.schedule_notification(ObserverNotification::<In, InError>::Next(next));
	}

	fn error(&mut self, error: Self::InError) {
		self.schedule_notification(ObserverNotification::<In, InError>::Error(error));
	}

	fn complete(&mut self) {
		self.schedule_notification(ObserverNotification::<In, InError>::Complete);
	}
}
