//! Joint operations on the queue's access table, timeline and backend.
use super::{Completion, Queue, ReadbackError, Retained, SubmitError, TimelineError, WriteError};
use crate::{
    backend::Backend,
    command::CommandBuffer,
    device::{Buffer, Format, Texture, TextureUsage},
    resource::{Action, Keep},
};
use std::rc::Rc;

impl<B: Backend> Queue<B> {
    pub fn submit(&mut self, commands: CommandBuffer<B>) -> Result<Completion, SubmitError> {
        self.submit_retained(commands, None)
    }

    pub(crate) fn submit_retained(
        &mut self,
        commands: CommandBuffer<B>,
        extra: Option<Rc<dyn Keep>>,
    ) -> Result<Completion, SubmitError> {
        if !self.device.same_device(&commands.device) {
            return Err(SubmitError::ForeignDevice);
        }
        self.collect()?;

        // Nothing is published yet. Rejection drops the local holds and both borrows.
        let transition = self.access.prepare(commands.trace.entries())?;
        let position = self.timeline.reserve()?;
        let storage = Retained::new(commands.trace.into_resources(), extra);
        let fence = self
            .device
            .backend()
            .submit(commands.raw, transition.dependencies())?;

        // Accepted. Both destinations already have capacity. No callbacks or fallible work.
        transition.commit();
        Ok(position.publish(fence, storage))
    }

    pub fn write_buffer(
        &mut self,
        buffer: &Buffer<B>,
        offset: u64,
        data: &[u8],
    ) -> Result<Completion, WriteError> {
        let commands = CommandBuffer::compile_write(&self.device, buffer, offset, data)?;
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
        transition.commit();
        Ok(pixels)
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
