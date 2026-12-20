//! A queue fixes one device, one access table and one timeline for its lifetime.
//! Operation modules receive only the borrows needed for the current operation.
use super::{
    access, submit, timeline::Timeline, Completion, ReadbackError, Retained, SubmitError,
    TimelineError,
};
use crate::{
    backend::Backend,
    command::CommandBuffer,
    device::{Device, Texture},
    resource::Keep,
};
use std::rc::Rc;

pub struct Queue<B: Backend> {
    device: Device<B>,
    timeline: Timeline,
    access: access::Table,
}

impl<B: Backend> Queue<B> {
    pub(crate) fn new(device: Device<B>) -> Self {
        Self {
            device,
            timeline: Timeline::default(),
            access: access::Table::default(),
        }
    }

    pub(crate) fn device(&self) -> &Device<B> {
        &self.device
    }

    #[cfg(test)]
    pub(crate) fn access(&self, resource: &crate::resource::Resource) -> access::Access {
        self.access.get(resource)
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

    pub(crate) fn submit_retained(
        &mut self,
        commands: CommandBuffer<B>,
        extra: Option<Rc<dyn Keep>>,
    ) -> Result<Completion, SubmitError> {
        if !self.device.same_device(&commands.device) {
            return Err(SubmitError::ForeignDevice);
        }
        self.collect()?;

        let transition = self.access.transition(commands.trace.entries())?;
        let publish = self.timeline.reserve()?;
        let storage = Retained::new(commands.trace.into_resources(), extra);
        submit::dispatch(
            self.device.backend(),
            commands.raw,
            transition,
            publish,
            storage,
        )
    }

    pub(super) fn read_pixels(&mut self, texture: &Texture<B>) -> Result<Vec<u8>, ReadbackError> {
        let backend = self.device.backend();
        self.access
            .with_read(&texture.inner, |dep| Ok(backend.read(texture, dep)?))
    }
}

impl<B: Backend> Drop for Queue<B> {
    fn drop(&mut self) {
        let _ = self.drain();
    }
}
