//! Single-timeline execution machine composing `Timeline` (`Window`) × `AccessTable` (`Access`).
mod access;
mod cross;
mod last_use;
pub use last_use::{ForeignTimeline, LastUse};
#[cfg(test)]
mod tests;
mod timeline;

use crate::{
    backend::{Backend, BackendError},
    command::CommandError,
    device::Device,
};
use access::AccessTable;
pub use access::{Access, AccessError, Dependency};
use thiserror::Error;
use timeline::Timeline;
pub use timeline::{Completion, Retained, TimelineError, WindowError};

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

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ReadbackError {
    #[error("texture belongs to another device")]
    ForeignDevice,
    #[error("texture is not a readable RGBA8 color target")]
    NotReadableColorTarget,
    #[error(transparent)]
    Timeline(#[from] TimelineError),
    #[error(transparent)]
    Access(#[from] AccessError),
    #[error(transparent)]
    Backend(#[from] BackendError),
}

pub struct Queue<B: Backend> {
    device: Device<B>,
    timeline: Timeline,
    access: AccessTable,
}

impl<B: Backend> Queue<B> {
    pub(crate) fn new(device: Device<B>) -> Self {
        Self {
            device,
            timeline: Timeline::default(),
            access: AccessTable::default(),
        }
    }

    pub(crate) fn device(&self) -> &Device<B> {
        &self.device
    }

    #[cfg(test)]
    pub(crate) fn access(&self, resource: &crate::resource::Resource) -> Access {
        self.access.get(resource)
    }

    pub fn pending(&self) -> usize {
        self.timeline.pending()
    }
}

impl<B: Backend> Drop for Queue<B> {
    fn drop(&mut self) {
        let _ = self.drain();
    }
}
