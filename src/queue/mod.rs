//! Single-timeline execution machine composing `Timeline` (`Window`) × `AccessTable` (`Access`).
mod access;
#[cfg(test)]
mod tests;
mod timeline;

use crate::{
    backend::{Backend, BackendError},
    command::{CommandBuffer, CommandEncoder, CommandError},
    device::{Buffer, Device, Format, Texture, TextureUsage},
    resource::{Action, Keep},
};
use access::AccessTable;
pub use access::{Access, AccessError, Dependency};
use std::rc::Rc;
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

    /// Validates access transitions and serial reservation before dispatching to the backend.
    pub(crate) fn submit_retained(
        &mut self,
        commands: CommandBuffer<B>,
        extra: Option<Rc<dyn Keep>>,
    ) -> Result<Completion, SubmitError> {
        let transition = self.access.prepare(commands.trace.entries())?;
        let serial = self.timeline.next_serial()?;
        let fence = self
            .device
            .backend()
            .submit(commands.raw, transition.dependencies())?;
        self.access.commit(transition);
        let retained = commands.trace.into_resources();
        Ok(self
            .timeline
            .push(serial, fence, Retained::new(retained, extra)))
    }

    pub fn submit(&mut self, commands: CommandBuffer<B>) -> Result<Completion, SubmitError> {
        if !self.device.same_device(&commands.device) {
            return Err(SubmitError::ForeignDevice);
        }
        self.collect()?;
        self.submit_retained(commands, None)
    }

    pub fn write_buffer(
        &mut self,
        buffer: &Buffer<B>,
        offset: u64,
        data: &[u8],
    ) -> Result<Completion, WriteError> {
        let mut encoder = CommandEncoder::new(&self.device);
        encoder.write(buffer, offset, data)?;
        let commands = encoder.finish()?;
        Ok(self.submit(commands)?)
    }

    pub fn read_rgba(&mut self, texture: &Texture<B>) -> Result<Vec<u8>, ReadbackError> {
        if !self.device.owns(&texture.inner) {
            return Err(ReadbackError::ForeignDevice);
        }
        let readable = texture.desc.usage == TextureUsage::Color
            && matches!(texture.desc.format, Format::Rgba8 | Format::Rgba8Srgb);
        if !readable {
            return Err(ReadbackError::NotReadableColorTarget);
        }
        self.drain()?;
        let transition = self
            .access
            .prepare([(&texture.inner, &[(0, Action::Read)][..])])?;
        let pixels = self
            .device
            .backend()
            .read(texture, transition.dependencies()[0])?;
        self.access.commit(transition);
        Ok(pixels)
    }

    pub fn pending(&self) -> usize {
        self.timeline.pending()
    }

    pub fn collect(&mut self) -> Result<(), TimelineError> {
        self.timeline.collect()?;
        self.access.prune();
        Ok(())
    }

    pub fn drain(&mut self) -> Result<(), TimelineError> {
        self.timeline.drain()?;
        self.access.prune();
        Ok(())
    }
}

impl<B: Backend> Drop for Queue<B> {
    fn drop(&mut self) {
        let _ = self.drain();
    }
}
