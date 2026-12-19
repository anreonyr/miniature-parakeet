mod state;
#[cfg(test)]
mod tests;

use crate::{
    backend::{Backend, Display, DisplayError, Image},
    device::{Device, Format},
    queue::{Completion, TimelineError},
    resource::{Keep, Resource},
};
pub use state::LeaseError;
use state::{Lease, SurfaceEvent};
use std::{
    cell::{Cell, RefCell},
    fmt,
    rc::Rc,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SurfaceError {
    Lease(LeaseError),
    Timeline(TimelineError),
    Display(DisplayError),
}

impl fmt::Display for SurfaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for SurfaceError {}

impl From<LeaseError> for SurfaceError {
    fn from(err: LeaseError) -> Self {
        Self::Lease(err)
    }
}

impl From<TimelineError> for SurfaceError {
    fn from(err: TimelineError) -> Self {
        Self::Timeline(err)
    }
}

impl From<DisplayError> for SurfaceError {
    fn from(err: DisplayError) -> Self {
        Self::Display(err)
    }
}

/// Thin executor owning all mutable surface state (`lease` and `last`).
struct Owner<B: Backend> {
    display: Rc<Box<dyn Display<B>>>,
    lease: Cell<Lease>,
    last: RefCell<Option<Completion>>,
}

impl<B: Backend> Owner<B> {
    fn new(display: Box<dyn Display<B>>) -> Self {
        Self {
            display: Rc::new(display),
            lease: Cell::new(Lease::START),
            last: RefCell::new(None),
        }
    }

    fn acquire(&self) -> Result<(B::Target, Box<dyn Image>), SurfaceError> {
        let next = self.lease.get().successor(SurfaceEvent::Acquire)?;
        let acquired = self.display.acquire()?;
        self.lease.set(next);
        Ok(acquired)
    }

    fn release(&self) {
        if let Ok(next) = self.lease.get().successor(SurfaceEvent::Release) {
            self.lease.set(next);
        }
    }

    fn close(&self) -> Result<(), SurfaceError> {
        if self.lease.get().is_closed() {
            return Ok(());
        }
        // Fail fast while a frame is still leased before polling GPU completion.
        self.lease
            .get()
            .successor(SurfaceEvent::Close { gpu_done: true })?;
        let last = self.last.borrow().clone();
        let gpu_done = match last {
            Some(done) => done.is_complete()?,
            None => true,
        };
        let next = self
            .lease
            .get()
            .successor(SurfaceEvent::Close { gpu_done })?;
        self.last.borrow_mut().take();
        self.display.close()?;
        self.lease.set(next);
        Ok(())
    }

    fn record_presentation(&self, done: Completion) {
        *self.last.borrow_mut() = Some(done);
    }

    fn display(&self) -> Rc<dyn Keep> {
        self.display.clone()
    }
}

/// RAII lease releasing `Owner` back to `Idle` on drop.
struct Loan<B: Backend> {
    owner: Rc<Owner<B>>,
}

impl<B: Backend> Drop for Loan<B> {
    fn drop(&mut self) {
        self.owner.release();
    }
}

pub struct Surface<B: Backend> {
    owner: Rc<Owner<B>>,
    device: Device<B>,
    format: Format,
    size: (u32, u32),
}

/// Unique acquisition. Moving it into a pass transfers return responsibility.
/// Field order matters: `image` must drop before `loan` releases `Lease`.
pub struct Frame<B: Backend> {
    image: Option<Box<dyn Image>>,
    loan: Loan<B>,
    target: Resource,
    pub(crate) native: Rc<B::Target>,
    format: Format,
    size: (u32, u32),
}

impl<B: Backend> Surface<B> {
    pub fn new(
        d: Device<B>,
        display: Box<dyn Display<B>>,
        format: Format,
        size: (u32, u32),
    ) -> Self {
        Self {
            device: d,
            owner: Rc::new(Owner::new(display)),
            format,
            size,
        }
    }

    pub fn format(&self) -> Format {
        self.format
    }

    pub fn acquire(&mut self) -> Result<Frame<B>, SurfaceError> {
        let (raw, image) = self.owner.acquire()?;
        let raw = Rc::new(raw);
        let target = Resource::create(self.device.token(), raw.clone());
        Ok(Frame {
            image: Some(image),
            loan: Loan {
                owner: self.owner.clone(),
            },
            target,
            native: raw,
            format: self.format,
            size: self.size,
        })
    }

    pub fn close(&mut self) -> Result<(), SurfaceError> {
        self.owner.close()
    }
}

impl<B: Backend> Frame<B> {
    pub(crate) fn retain_display(&self) -> Rc<dyn Keep> {
        self.loan.owner.display()
    }

    pub(crate) fn parts(&self) -> (&Resource, Format, (u32, u32)) {
        (&self.target, self.format, self.size)
    }

    pub(crate) fn target(&self) -> &Resource {
        &self.target
    }

    pub(crate) fn present(mut self, done: Completion) -> Result<(), DisplayError> {
        self.loan.owner.record_presentation(done);
        self.image.take().ok_or(DisplayError::Closed)?.present()
    }
}
