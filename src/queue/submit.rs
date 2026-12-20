//! Submission is the only point where an access transition and an append must agree.
use super::{access, AccessError, Completion, Retained, TimelineError, WindowError};
use crate::{
    backend::{Backend, BackendError, Fence},
    command::CommandError,
};
use std::rc::Rc;
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SubmitError {
    #[error("command buffer belongs to another device")]
    ForeignDevice,
    #[error(transparent)]
    Access(#[from] AccessError),
    #[error(transparent)]
    Timeline(#[from] TimelineError),
    #[error(transparent)]
    Backend(#[from] BackendError),
}

impl From<WindowError> for SubmitError {
    fn from(err: WindowError) -> Self {
        Self::Timeline(err.into())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum WriteError {
    #[error(transparent)]
    Command(#[from] CommandError),
    #[error(transparent)]
    Submit(#[from] SubmitError),
}

/// Before acceptance, returning drops both borrows and all temporary holds.
/// After acceptance neither publication needs capacity, callbacks or validation.
pub(super) fn dispatch<B: Backend>(
    backend: &B,
    commands: B::Commands,
    transition: access::Transition<'_>,
    publish: impl FnOnce(Rc<dyn Fence>, Retained) -> Completion,
    storage: Retained,
) -> Result<Completion, SubmitError> {
    let fence = backend.submit(commands, transition.dependencies())?;
    transition.apply();
    Ok(publish(fence, storage))
}
