//! One append authority and shared observers of a queue prefix.
mod cross;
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

    fn fence(&self, serial: u64) -> Result<Option<Rc<dyn Fence>>, WindowError> {
        let state = self.state.borrow();
        match state.window.lookup(serial) {
            Lookup::Completed => Ok(None),
            Lookup::Pending(index) => Ok(Some(state.pending[index].fence.clone())),
            Lookup::Unknown => Err(WindowError::UnknownSubmission),
        }
    }

    fn retire_prefix(&self, serial: u64) {
        let retired: Vec<Submission> = {
            let mut state = self.state.borrow_mut();
            let (next, count) = state.window.complete(serial);
            state.window = next;
            state.pending.drain(..count).collect()
        };
        // Resource destructors can observe this timeline.
        drop(retired);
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
    pub(super) fn covers(&self, other: &Self) -> Option<bool> {
        Rc::ptr_eq(&self.shared, &other.shared).then_some(self.serial >= other.serial)
    }

    pub fn wait(&self) -> Result<(), TimelineError> {
        self.shared.wait(self.serial)
    }

    pub fn is_complete(&self) -> Result<bool, TimelineError> {
        self.shared.poll(self.serial)
    }
}

#[derive(Default)]
pub(super) struct Timeline(Rc<Shared>);

/// Exclusive append position. Existing completions may still retire a prefix.
/// No serial is consumed until the backend accepts the work.
pub(super) struct Position<'a> {
    timeline: &'a mut Timeline,
    serial: u64,
}

impl Position<'_> {
    pub(super) fn publish(self, fence: Rc<dyn Fence>, storage: Retained) -> Completion {
        let shared = &self.timeline.0;
        let mut state = shared.state.borrow_mut();
        // Read the current window, since completion may have advanced during submit.
        state.window = state.window.push(self.serial);
        state.pending.push_back(Submission { fence, storage });
        Completion {
            shared: shared.clone(),
            serial: self.serial,
        }
    }
}

impl Timeline {
    pub(super) fn reserve(&mut self) -> Result<Position<'_>, WindowError> {
        let serial = self.0.window().next_serial()?;
        self.0.state.borrow_mut().pending.reserve(1);
        Ok(Position {
            timeline: self,
            serial,
        })
    }

    pub(super) fn pending(&self) -> usize {
        self.0.window().pending()
    }

    pub(super) fn collect(&self) -> Result<(), TimelineError> {
        if let Some(range) = self.0.window().uncompleted_serials() {
            for serial in range.rev() {
                if self.0.poll(serial)? {
                    break;
                }
            }
        }
        Ok(())
    }

    pub(super) fn drain(&self) -> Result<(), TimelineError> {
        let target = self.0.window().latest();
        self.0.wait(target)
    }
}
