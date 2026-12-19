//! Outer composite state machine joining `headless` with display lease management.
mod frame;
mod lease;
#[cfg(test)]
mod tests;

use crate::{
    backend::{Backend, Display, DisplayError},
    headless::{
        command::{CommandBuffer, CommandEncoder, CommandError, RenderPass},
        device::{Device, Format, Texture},
        queue::{Completion, Queue, TimelineError},
        resource::Action,
        submit::{SubmitError, SubmitPlan},
    },
};
pub use frame::Frame;
use frame::Owner;
pub use lease::LeaseError;
use std::rc::Rc;
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SurfaceError {
    #[error(transparent)]
    Lease(#[from] LeaseError),
    #[error(transparent)]
    Display(#[from] DisplayError),
}

#[derive(Debug, Error)]
pub enum PresentError {
    #[error("frame does not belong to this presenter")]
    ForeignSurface,
    #[error(transparent)]
    Submit(#[from] SubmitError),
    #[error("display presentation failed after submission accepted: {error}")]
    Display {
        done: Completion,
        #[source]
        error: DisplayError,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CloseError {
    #[error(transparent)]
    Lease(#[from] LeaseError),
    #[error(transparent)]
    Timeline(#[from] TimelineError),
    #[error(transparent)]
    Display(#[from] DisplayError),
}

/// Composite machine pairing a display lease with its last presented `Completion`.
pub struct Presenter<B: Backend> {
    owner: Rc<Owner<B>>,
    device: Device<B>,
    format: Format,
    size: (u32, u32),
    last: Option<Completion>,
}

impl<B: Backend> Presenter<B> {
    pub fn new(
        device: Device<B>,
        display: Box<dyn Display<B>>,
        format: Format,
        size: (u32, u32),
    ) -> Self {
        Self {
            owner: Owner::new(display),
            device,
            format,
            size,
            last: None,
        }
    }

    pub fn format(&self) -> Format {
        self.format
    }

    pub fn acquire(&mut self) -> Result<Frame<B>, SurfaceError> {
        let (raw, image) = self.owner.acquire()?;
        Ok(Frame::new(
            &self.device,
            &self.owner,
            raw,
            image,
            self.format,
            self.size,
        ))
    }

    pub fn close(&mut self) -> Result<(), CloseError> {
        if self.owner.is_closed() {
            return Ok(());
        }
        // Fail fast while a frame is still leased before polling GPU completion.
        self.owner.check_close(true)?;
        let gpu_done = match &self.last {
            Some(done) => done.is_complete()?,
            None => true,
        };
        self.owner.close(gpu_done)?;
        self.last = None;
        Ok(())
    }

    fn owns(&self, frame: &Frame<B>) -> bool {
        frame.belongs_to(&self.owner)
    }
}

pub struct FrameRenderDesc<'a, B: Backend> {
    pub depth: Option<&'a Texture<B>>,
    pub clear: [f64; 4],
}

/// Scoped encoder pairing one offscreen `CommandEncoder` with one acquired `Frame`.
pub struct FrameEncoder<B: Backend> {
    encoder: CommandEncoder<B>,
    frame: Frame<B>,
}

pub struct FrameCommandBuffer<B: Backend> {
    commands: CommandBuffer<B>,
    frame: Frame<B>,
}

impl<B: Backend> FrameEncoder<B> {
    pub fn new(device: &Device<B>, frame: Frame<B>) -> Self {
        Self {
            encoder: CommandEncoder::new(device),
            frame,
        }
    }

    pub fn commands(&mut self) -> &mut CommandEncoder<B> {
        &mut self.encoder
    }

    pub fn begin_render(
        &mut self,
        desc: FrameRenderDesc<'_, B>,
    ) -> Result<RenderPass<'_, B>, CommandError> {
        self.encoder
            .begin_external_render(self.frame.external_target(desc.depth, desc.clear))
    }

    pub fn finish(self) -> Result<FrameCommandBuffer<B>, CommandError> {
        let commands = self
            .encoder
            .finish_with_action(self.frame.target(), Action::Present)?;
        Ok(FrameCommandBuffer {
            commands,
            frame: self.frame,
        })
    }
}

pub fn present<B: Backend>(
    queue: &mut Queue<B>,
    presenter: &mut Presenter<B>,
    commands: FrameCommandBuffer<B>,
) -> Result<Completion, PresentError> {
    if !queue.device().same_device(&commands.commands.device) {
        return Err(SubmitError::ForeignDevice.into());
    }
    if !presenter.owns(&commands.frame) {
        return Err(PresentError::ForeignSurface);
    }
    queue.collect().map_err(SubmitError::from)?;
    let display = commands.frame.retain_display();
    let done = SubmitPlan::plan(queue, commands.commands)?.execute(Some(display))?;
    presenter.last = Some(done.clone());
    match commands.frame.present() {
        Ok(()) => Ok(done),
        Err(error) => Err(PresentError::Display { done, error }),
    }
}
