//! Coordinate frame ownership, queue acceptance and presentation.
use super::{AcquireError, CloseError, Frame, LeaseError, PresentError, Presenter};
use crate::{
    backend::Backend,
    command::{ColorTarget, Command, CommandBuffer},
    queue::{Completion, LastUse, Queue, SubmitError},
};

impl<B: Backend> Presenter<B> {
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
        // Never poll GPU work while a frame is still on loan.
        if self.owner.is_acquired() || !self.last.poll()? {
            return Err(LeaseError::Busy.into());
        }
        self.owner.close()
    }
}

/// Builds commands targeting `frame`, compiles and submits them, and presents the frame.
///
/// A frame's `ColorTarget` is scoped to the builder closure and cannot escape into
/// an offscreen `CommandBuffer::compile`:
///
/// ```compile_fail
/// use gpu::*;
/// let (device, mut queue, mut presenter) = Device::validation();
/// let frame = presenter.acquire().unwrap();
/// let _ = present(&mut queue, &mut presenter, frame, |color| {
///     let _ = CommandBuffer::compile(
///         &device,
///         [Command::Render(RenderPass {
///             color,
///             depth: None,
///             clear: [0.0; 4],
///             draws: vec![],
///         })],
///     );
///     vec![]
/// });
/// ```
pub fn present<B, F>(
    queue: &mut Queue<B>,
    presenter: &mut Presenter<B>,
    frame: Frame<B>,
    build: F,
) -> Result<Completion, PresentError>
where
    B: Backend,
    F: for<'f> FnOnce(ColorTarget<'f, B>) -> Vec<Command<'f, B>>,
{
    if !queue.device().owns(frame.target()) {
        return Err(SubmitError::ForeignDevice.into());
    }
    if !frame.belongs_to(&presenter.owner) {
        return Err(PresentError::ForeignPresenter);
    }
    let commands = CommandBuffer::compile_present(
        queue.device(),
        frame.target(),
        build(frame.color_target()),
    )?;
    let done = queue.submit_retained(commands, Some(frame.retain_display()))?;
    // Device::pair gives this presenter one queue. Each accepted frame covers
    // the previous one. Publish before entering the fallible display callback.
    presenter.last = LastUse::from(done.clone());
    match frame.present() {
        Ok(()) => Ok(done),
        Err(error) => Err(PresentError::Display { done, error }),
    }
}
