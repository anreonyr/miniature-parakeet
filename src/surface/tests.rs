use super::{
    state::{Lease, LeaseError, SurfaceEvent},
    Frame, Loan, Owner,
};
use crate::{
    backend::{Display, DisplayError, Image},
    device::Format,
    resource::Resource,
    validation::Validator,
};
use std::rc::Rc;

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
fn lease_transitions() {
    let idle = Lease::START;
    assert!(!idle.is_closed());
    assert_eq!(idle.successor(SurfaceEvent::Release), Ok(Lease::Idle));
    assert_eq!(
        idle.successor(SurfaceEvent::Close { gpu_done: false }),
        Err(LeaseError::Busy)
    );

    let acquired = idle.successor(SurfaceEvent::Acquire).unwrap();
    assert_eq!(
        acquired.successor(SurfaceEvent::Acquire),
        Err(LeaseError::Busy)
    );
    assert_eq!(
        acquired.successor(SurfaceEvent::Close { gpu_done: false }),
        Err(LeaseError::Busy)
    );
    assert_eq!(
        acquired.successor(SurfaceEvent::Close { gpu_done: true }),
        Err(LeaseError::Busy)
    );

    let released = acquired.successor(SurfaceEvent::Release).unwrap();
    assert_eq!(released, Lease::Idle);

    let closed = released
        .successor(SurfaceEvent::Close { gpu_done: true })
        .unwrap();
    assert!(closed.is_closed());
    assert_eq!(
        closed.successor(SurfaceEvent::Acquire),
        Err(LeaseError::Closed)
    );
    assert_eq!(closed.successor(SurfaceEvent::Release), Ok(Lease::Closed));
    assert_eq!(
        closed.successor(SurfaceEvent::Close { gpu_done: false }),
        Ok(Lease::Closed)
    );
}

#[test]
fn frame_drops_image_before_releasing_loan() {
    let owner = Rc::new(Owner::new(Box::new(StubDisplay)));
    let next = owner.lease.get().successor(SurfaceEvent::Acquire).unwrap();
    owner.lease.set(next);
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
