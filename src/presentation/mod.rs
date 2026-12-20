//! Outer composite state machine joining `queue` with display lease management.
mod cross;
mod frame;
pub use cross::present;
#[cfg(test)]
mod tests;

use crate::{
    backend::{Backend, Display, DisplayError},
    command::CommandError,
    device::{Device, Format},
    queue::{Completion, LastUse, SubmitError, TimelineError},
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

/// A display lease and the latest accepted use, even when presentation failed.
pub struct Presenter<B: Backend> {
    owner: Rc<Owner<B>>,
    device: Device<B>,
    format: Format,
    size: (u32, u32),
    last: LastUse,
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
            last: LastUse::default(),
        }
    }

    pub fn format(&self) -> Format {
        self.format
    }
}
