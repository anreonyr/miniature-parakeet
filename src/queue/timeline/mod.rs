//! Shared completion timeline encapsulating `Window`, pending fences, and `Completion`.
#[cfg(test)]
mod tests;
mod window;

use crate::{
    backend::{BackendError, Fence},
    resource::{Keep, Resource},
};
use std::{cell::RefCell, collections::VecDeque, fmt, rc::Rc};
use thiserror::Error;
pub use window::WindowError;
use window::{Lookup, Window};

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TimelineError {
    #[error(transparent)]
    Window(#[from] WindowError),
    #[error(transparent)]
    Backend(#[from] BackendError),
}

/// Locked storage passed to the backend on final failure.
pub struct Retained {
    _resources: Vec<Resource>,
    _extra: Option<Rc<dyn Keep>>,
}

impl Retained {
    pub(crate) fn new(resources: Vec<Resource>, extra: Option<Rc<dyn Keep>>) -> Self {
        Self {
            _resources: resources,
            _extra: extra,
        }
    }
}

struct Submission {
    fence: Rc<dyn Fence>,
    storage: Retained,
}

#[derive(Default)]
struct TimelineState {
    window: Window,
    pending: VecDeque<Submission>,
}

#[derive(Default)]
struct Shared {
    state: RefCell<TimelineState>,
}

impl Shared {
    fn window(&self) -> Window {
        self.state.borrow().window
    }

    fn observe(&self, serial: u64, wait: bool) -> Result<bool, TimelineError> {
        let fence = {
            let state = self.state.borrow();
            match state.window.lookup(serial) {
                Lookup::Completed => return Ok(true),
                Lookup::Pending(index) => state.pending[index].fence.clone(),
                Lookup::Unknown => return Err(WindowError::UnknownSubmission.into()),
            }
        };
        if wait {
            fence.wait()?
        } else if !fence.poll()? {
            return Ok(false);
        }
        let retired: Vec<Submission> = {
            let mut state = self.state.borrow_mut();
            let (next, count) = state.window.complete(serial);
            state.window = next;
            state.pending.drain(..count).collect()
        };
        drop(retired);
        Ok(true)
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        for submission in self.state.get_mut().pending.drain(..) {
            if submission.fence.wait().is_err() {
                submission.fence.retire(submission.storage);
            }
        }
    }
}

#[derive(Clone)]
pub struct Completion {
    shared: Rc<Shared>,
    serial: u64,
}

impl fmt::Debug for Completion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Completion")
            .field("serial", &self.serial)
            .finish()
    }
}

impl Completion {
    pub fn wait(&self) -> Result<(), TimelineError> {
        self.shared.observe(self.serial, true).map(|_| ())
    }

    pub fn is_complete(&self) -> Result<bool, TimelineError> {
        self.shared.observe(self.serial, false)
    }
}

#[derive(Clone, Default)]
pub(super) struct Timeline(Rc<Shared>);

impl Timeline {
    pub(super) fn next_serial(&self) -> Result<u64, WindowError> {
        self.0.window().next_serial()
    }

    pub(super) fn push(&self, serial: u64, fence: Rc<dyn Fence>, storage: Retained) -> Completion {
        let mut state = self.0.state.borrow_mut();
        state.window = state.window.push(serial);
        state.pending.push_back(Submission { fence, storage });
        Completion {
            shared: self.0.clone(),
            serial,
        }
    }

    pub(super) fn pending(&self) -> usize {
        self.0.window().pending()
    }

    pub(super) fn collect(&self) -> Result<(), TimelineError> {
        if let Some(range) = self.0.window().uncompleted_serials() {
            for serial in range.rev() {
                if self.0.observe(serial, false)? {
                    break;
                }
            }
        }
        Ok(())
    }

    pub(super) fn drain(&self) -> Result<(), TimelineError> {
        let target = self.0.window().latest();
        self.0.observe(target, true)?;
        Ok(())
    }
}
