//! RAII lease owner and acquired frame handle.
mod lease;

use super::{AcquireError, CloseError};
use crate::{
    backend::{Backend, Display, DisplayError, Image},
    command::ColorTarget,
    device::{Device, Format},
    queue::TimelineError,
    resource::{Keep, Resource},
};
pub use lease::LeaseError;
use lease::{Lease, LeaseEvent};
use std::{cell::Cell, rc::Rc};

/// Shared lease owner allowing `Loan::drop` to release after `Frame` drops its image.
pub(super) struct Owner<B: Backend> {
    display: Rc<Box<dyn Display<B>>>,
    lease: Cell<Lease>,
}

impl<B: Backend> Owner<B> {
    pub(super) fn new(display: Box<dyn Display<B>>) -> Rc<Self> {
        Rc::new(Self {
            display: Rc::new(display),
            lease: Cell::new(Lease::START),
        })
    }

    pub(super) fn acquire(&self) -> Result<(B::Target, Box<dyn Image>), AcquireError> {
        let next = self.lease.get().successor(LeaseEvent::Acquire)?;
        let acquired = self.display.acquire()?;
        self.lease.set(next);
        Ok(acquired)
    }

    pub(super) fn close(
        &self,
        gpu_done: impl FnOnce() -> Result<bool, TimelineError>,
    ) -> Result<(), CloseError> {
        let lease = self.lease.get();
        if lease.is_closed() {
            return Ok(());
        }
        if lease == Lease::Acquired {
            return Err(LeaseError::Busy.into());
        }
        let next = lease.successor(LeaseEvent::Close {
            gpu_done: gpu_done()?,
        })?;
        self.display.close()?;
        self.lease.set(next);
        Ok(())
    }
}

/// RAII lease releasing `Owner` back to `Idle` on drop.
struct Loan<B: Backend> {
    owner: Rc<Owner<B>>,
}

impl<B: Backend> Drop for Loan<B> {
    fn drop(&mut self) {
        if let Ok(next) = self.owner.lease.get().successor(LeaseEvent::Release) {
            self.owner.lease.set(next);
        }
    }
}

/// Unique acquisition. Moving it into `present` transfers return responsibility.
/// Field order matters: `image` must drop before `loan` releases `Lease`.
pub struct Frame<B: Backend> {
    image: Option<Box<dyn Image>>,
    loan: Loan<B>,
    target: Resource,
    native: Rc<B::Target>,
    format: Format,
    size: (u32, u32),
}

impl<B: Backend> Frame<B> {
    pub(super) fn new(
        device: &Device<B>,
        owner: &Rc<Owner<B>>,
        raw: B::Target,
        image: Box<dyn Image>,
        format: Format,
        size: (u32, u32),
    ) -> Self {
        let raw = Rc::new(raw);
        let target = Resource::new(device.token(), raw.clone());
        Self {
            image: Some(image),
            loan: Loan {
                owner: owner.clone(),
            },
            target,
            native: raw,
            format,
            size,
        }
    }

    pub(super) fn belongs_to(&self, owner: &Rc<Owner<B>>) -> bool {
        Rc::ptr_eq(&self.loan.owner, owner)
    }

    pub(super) fn retain_display(&self) -> Rc<dyn Keep> {
        self.loan.owner.display.clone()
    }

    pub(super) fn color_target(&self) -> ColorTarget<'_, B> {
        ColorTarget::display(
            self.target.clone(),
            self.native.clone(),
            self.format,
            self.size,
        )
    }

    pub(super) fn target(&self) -> &Resource {
        &self.target
    }

    pub(super) fn present(mut self) -> Result<(), DisplayError> {
        self.image.take().ok_or(DisplayError::Closed)?.present()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::validation::Validator;

    struct CheckImage {
        owner: Rc<Owner<Validator>>,
    }

    impl Drop for CheckImage {
        fn drop(&mut self) {
            assert_eq!(self.owner.lease.get(), Lease::Acquired);
        }
    }

    impl Image for CheckImage {
        fn present(self: Box<Self>) -> Result<(), DisplayError> {
            Ok(())
        }
    }

    struct StubDisplay;

    impl Display<Validator> for StubDisplay {
        fn acquire(&self) -> Result<((), Box<dyn Image>), DisplayError> {
            Err(DisplayError::Closed)
        }

        fn close(&self) -> Result<(), DisplayError> {
            Ok(())
        }
    }

    #[test]
    fn frame_drops_image_before_releasing_loan() {
        let owner = Owner::new(Box::new(StubDisplay));
        owner.lease.set(Lease::Acquired);
        let device_token = Rc::new(());
        let target = Resource::new(&device_token, Rc::new(()));
        let frame = Frame {
            image: Some(Box::new(CheckImage {
                owner: owner.clone(),
            })),
            loan: Loan {
                owner: owner.clone(),
            },
            target,
            native: Rc::new(()),
            format: Format::Rgba8,
            size: (4, 4),
        };
        drop(frame);
        assert_eq!(owner.lease.get(), Lease::Idle);
    }
}
