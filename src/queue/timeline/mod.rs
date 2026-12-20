//! One writer and any number of observers of the same submission prefix.
mod completion;
mod observe;
mod state;
#[cfg(test)]
mod tests;

use crate::{
    backend::BackendError,
    resource::{Keep, Resource},
};
pub use completion::{Completion, ForeignTimeline, LastUse};
use state::Shared;
pub(super) use state::Timeline;
use std::rc::Rc;
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum WindowError {
    #[error("submission serial counter exhausted")]
    CounterExhausted,
    #[error("unknown submission serial")]
    UnknownSubmission,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TimelineError {
    #[error(transparent)]
    Window(#[from] WindowError),
    #[error(transparent)]
    Backend(#[from] BackendError),
}

/// Storage retained until completion or transferred to the backend on final wait failure.
pub struct Retained {
    _resources: Vec<Resource>,
    _extra: Option<Rc<dyn Keep>>,
}

impl Retained {
    pub(in crate::queue) fn new(resources: Vec<Resource>, extra: Option<Rc<dyn Keep>>) -> Self {
        Self {
            _resources: resources,
            _extra: extra,
        }
    }
}
