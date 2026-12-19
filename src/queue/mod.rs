#[cfg(test)]
mod tests;
mod timeline;
mod window;

use crate::{
    backend::{Backend, BackendError, DisplayError},
    command::{CommandBuffer, CommandError},
    device::{Buffer, Device, Format, Texture, TextureUsage},
    resource::{Action, Keep, Resources, StateError},
};
use std::{fmt, rc::Rc};
use timeline::Timeline;
pub use timeline::{Completion, Retained, TimelineError};
pub use window::WindowError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueueError {
    ForeignDevice,
    FrameSubmissionMismatch,
    NotReadableColorTarget,
    Command(CommandError),
    State(StateError),
    Timeline(TimelineError),
    Presentation(DisplayError),
    Backend(BackendError),
}

impl fmt::Display for QueueError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for QueueError {}

impl From<CommandError> for QueueError {
    fn from(err: CommandError) -> Self {
        Self::Command(err)
    }
}

impl From<StateError> for QueueError {
    fn from(err: StateError) -> Self {
        Self::State(err)
    }
}

impl From<TimelineError> for QueueError {
    fn from(err: TimelineError) -> Self {
        Self::Timeline(err)
    }
}

impl From<WindowError> for QueueError {
    fn from(err: WindowError) -> Self {
        Self::Timeline(err.into())
    }
}

impl From<BackendError> for QueueError {
    fn from(err: BackendError) -> Self {
        Self::Backend(err)
    }
}

pub struct Queue<B: Backend> {
    device: Device<B>,
    timeline: Rc<Timeline>,
}

impl<B: Backend> Queue<B> {
    pub(crate) fn new(device: Device<B>) -> Self {
        Self {
            device,
            timeline: Default::default(),
        }
    }

    pub fn write_buffer(
        &mut self,
        b: &Buffer<B>,
        offset: u64,
        data: &[u8],
    ) -> Result<Completion, QueueError> {
        let mut e = self.device.encoder();
        e.write(b, offset, data)?;
        self.submit(e.finish()?)
    }

    pub fn submit(&mut self, c: CommandBuffer<B>) -> Result<Completion, QueueError> {
        if !self.device.same_device(&c.device) {
            return Err(QueueError::ForeignDevice);
        }
        if c.frame.is_some() {
            return Err(QueueError::FrameSubmissionMismatch);
        }
        self.enqueue(c.raw, c.resources, None)
    }

    pub fn submit_frame(&mut self, c: CommandBuffer<B>) -> Result<Completion, QueueError> {
        if !self.device.same_device(&c.device) {
            return Err(QueueError::ForeignDevice);
        }
        let frame = c.frame.ok_or(QueueError::FrameSubmissionMismatch)?;
        let done = self.enqueue(c.raw, c.resources, Some(frame.retain_display()))?;
        frame
            .present(done.clone())
            .map_err(QueueError::Presentation)?;
        Ok(done)
    }

    fn enqueue(
        &mut self,
        raw: B::Commands,
        resources: Resources,
        display: Option<Rc<dyn Keep>>,
    ) -> Result<Completion, QueueError> {
        let prepared = resources.prepare()?;
        self.timeline.collect()?;
        let pending = self.timeline.plan_submit()?;
        let fence = self.device.backend().submit(raw, prepared.plan())?;
        let retained = prepared.commit();
        let serial = self
            .timeline
            .commit_submit(pending, fence, Retained::new(retained, display));
        Ok(Completion::new(self.timeline.clone(), serial))
    }

    pub fn pending(&self) -> usize {
        self.timeline.pending()
    }

    pub fn collect(&mut self) -> Result<(), TimelineError> {
        self.timeline.collect()
    }

    pub fn drain(&mut self) -> Result<(), TimelineError> {
        self.timeline.drain()
    }

    pub fn read_rgba(&mut self, t: &Texture<B>) -> Result<Vec<u8>, QueueError> {
        if !self.device.owns(&t.inner) {
            return Err(QueueError::ForeignDevice);
        }
        let readable = t.desc.usage == TextureUsage::Color
            && matches!(t.desc.format, Format::Rgba8 | Format::Rgba8Srgb)
            && t.inner.initialized();
        if !readable {
            return Err(QueueError::NotReadableColorTarget);
        }
        self.timeline.drain()?;
        let (dependency, update) = t.inner.transition(0, Action::Read)?;
        let pixels = self.device.backend().read(t, dependency)?;
        update.commit();
        Ok(pixels)
    }
}

impl<B: Backend> Drop for Queue<B> {
    fn drop(&mut self) {
        let _ = self.drain();
    }
}
