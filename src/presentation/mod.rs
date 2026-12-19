//! Outer composite state machine joining `queue` with display lease management.
mod frame;
#[cfg(test)]
mod tests;

use crate::{
    backend::{Backend, Display, DisplayError},
    command::{ColorTarget, CommandEncoder, CommandError},
    device::{Device, Format},
    queue::{Completion, Queue, SubmitError, TimelineError},
};
use frame::Owner;
pub use frame::{Frame, LeaseError};
use std::rc::Rc;
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum AcquireError {
    #[error(transparent)]
    Lease(#[from] LeaseError),
    #[error(transparent)]
    Display(#[from] DisplayError),
}

#[derive(Debug, Error)]
pub enum PresentError {
    #[error("frame does not belong to this presenter")]
    ForeignPresenter,
    #[error(transparent)]
    Command(#[from] CommandError),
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

    pub fn acquire(&mut self) -> Result<Frame<B>, AcquireError> {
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
        self.owner.close(|| match &self.last {
            Some(done) => done.is_complete(),
            None => Ok(true),
        })?;
        self.last = None;
        Ok(())
    }

    fn owns(&self, frame: &Frame<B>) -> bool {
        frame.belongs_to(&self.owner)
    }
}

/// Records commands targeting `frame`, submits them, and presents the frame.
///
/// A frame's `ColorTarget` is scoped to the recording closure and cannot escape into
/// an offscreen `CommandEncoder`:
///
/// ```compile_fail
/// use gpu::*;
/// let (device, mut queue, mut presenter) = Device::validation();
/// let mut escaped = CommandEncoder::new(&device);
/// let frame = presenter.acquire().unwrap();
/// let _ = present(&mut queue, &mut presenter, frame, |_, color| {
///     escaped
///         .begin_render(RenderDesc {
///             color,
///             depth: None,
///             clear: [0.0; 4],
///         })?
///         .end();
///     Ok(())
/// });
/// ```
pub fn present<B, F>(
    queue: &mut Queue<B>,
    presenter: &mut Presenter<B>,
    frame: Frame<B>,
    record: F,
) -> Result<Completion, PresentError>
where
    B: Backend,
    F: for<'f> FnOnce(&mut CommandEncoder<'f, B>, ColorTarget<'f, B>) -> Result<(), CommandError>,
{
    if !queue.device().owns(frame.target()) {
        return Err(SubmitError::ForeignDevice.into());
    }
    if !presenter.owns(&frame) {
        return Err(PresentError::ForeignPresenter);
    }
    let mut encoder = CommandEncoder::scoped(queue.device());
    record(&mut encoder, frame.color_target())?;
    let commands = encoder.finish_present(frame.target())?;
    queue.collect().map_err(SubmitError::from)?;
    let done = queue.submit_retained(commands, Some(frame.retain_display()))?;
    presenter.last = Some(done.clone());
    match frame.present() {
        Ok(()) => Ok(done),
        Err(error) => Err(PresentError::Display { done, error }),
    }
}
