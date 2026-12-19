//! Joint transition: Queue(Timeline) × CommandBuffer(Resources).
use crate::{
    backend::{Backend, BackendError},
    headless::{
        command::CommandBuffer,
        queue::{Completion, PendingSubmit, Queue, Retained, TimelineError, WindowError},
        resource::{Keep, Prepared, StateError},
    },
};
use std::rc::Rc;
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SubmitError {
    #[error("command buffer belongs to another device")]
    ForeignDevice,
    #[error(transparent)]
    State(#[from] StateError),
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

/// Validated joint submission holding exclusive access to `Queue` until commit or drop.
pub(crate) struct SubmitPlan<'q, B: Backend> {
    queue: &'q mut Queue<B>,
    raw: B::Commands,
    prepared: Prepared,
    slot: PendingSubmit,
}

impl<'q, B: Backend> SubmitPlan<'q, B> {
    /// Pure planning step: caller must validate `same_device` beforehand.
    pub(crate) fn plan(
        queue: &'q mut Queue<B>,
        commands: CommandBuffer<B>,
    ) -> Result<Self, SubmitError> {
        let prepared = commands.resources.prepare()?;
        let slot = queue.plan_submit()?;
        Ok(Self {
            queue,
            raw: commands.raw,
            prepared,
            slot,
        })
    }

    pub(crate) fn execute(self, extra: Option<Rc<dyn Keep>>) -> Result<Completion, SubmitError> {
        let fence = self
            .queue
            .device()
            .backend()
            .submit(self.raw, self.prepared.plan())?;
        let retained = self.prepared.commit();
        Ok(self
            .queue
            .commit_submit(self.slot, fence, Retained::new(retained, extra)))
    }
}

pub fn submit<B: Backend>(
    queue: &mut Queue<B>,
    commands: CommandBuffer<B>,
) -> Result<Completion, SubmitError> {
    if !queue.device().same_device(&commands.device) {
        return Err(SubmitError::ForeignDevice);
    }
    queue.collect()?;
    SubmitPlan::plan(queue, commands)?.execute(None)
}
