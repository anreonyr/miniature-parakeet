//! RAII lease owner and acquired frame handle.
use super::{
    lease::{Lease, LeaseError, SurfaceEvent},
    CloseError, SurfaceError,
};
use crate::{
    backend::{Backend, Display, DisplayError, Image},
    headless::{
        command::ExternalTarget,
        device::{Device, Format, Texture},
        resource::{Keep, Resource},
    },
};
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

    pub(super) fn acquire(&self) -> Result<(B::Target, Box<dyn Image>), SurfaceError> {
        let next = self.lease.get().successor(SurfaceEvent::Acquire)?;
        let acquired = self.display.acquire()?;
        self.lease.set(next);
        Ok(acquired)
    }

    pub(super) fn is_closed(&self) -> bool {
        self.lease.get().is_closed()
    }

    pub(super) fn check_close(&self, gpu_done: bool) -> Result<(), LeaseError> {
        let _ = self
            .lease
            .get()
            .successor(SurfaceEvent::Close { gpu_done })?;
        Ok(())
    }

    pub(super) fn close(&self, gpu_done: bool) -> Result<(), CloseError> {
        let next = self
            .lease
            .get()
            .successor(SurfaceEvent::Close { gpu_done })?;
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
        if let Ok(next) = self.owner.lease.get().successor(SurfaceEvent::Release) {
            self.owner.lease.set(next);
        }
    }
}

/// Unique acquisition. Moving it into a `FrameEncoder` transfers return responsibility.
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
        let target = Resource::create(device.token(), raw.clone());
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

    pub(super) fn external_target<'a>(
        &'a self,
        depth: Option<&'a Texture<B>>,
        clear: [f64; 4],
    ) -> ExternalTarget<'a, B> {
        ExternalTarget {
            resource: &self.target,
            native: self.native.clone(),
            format: self.format,
            size: self.size,
            depth,
            clear,
        }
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
        let target = Resource::create(&device_token, Rc::new(()));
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
