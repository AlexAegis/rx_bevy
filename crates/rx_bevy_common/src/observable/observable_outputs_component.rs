use bevy_ecs::{component::Component, world::EntityWorldMut};
use derive_where::derive_where;
use rx_core_common::{PhantomInvariant, Signal};

use crate::ErasedSubscribeObservers;

#[derive_where(Default)]
#[derive(Component, Debug)]
pub struct ObservableOutputs<Out, OutError>
where
	Out: Signal,
	OutError: Signal,
{
	_phantom_data: PhantomInvariant<(Out, OutError)>,
}

pub(crate) fn remove_observable_outputs_if_unused<Out, OutError>(entity_mut: &mut EntityWorldMut)
where
	Out: Signal,
	OutError: Signal,
{
	let has_remaining_subscribe_observer = entity_mut
		.get::<ErasedSubscribeObservers<Out, OutError>>()
		.is_some_and(|observers| !observers.is_empty());

	if !has_remaining_subscribe_observer {
		entity_mut.remove::<ObservableOutputs<Out, OutError>>();
	}
}
