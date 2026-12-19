//! Thin executor pairing the pure `Window` state machine with in-flight fences.
use super::window::{Lookup, PendingSubmit, Window, WindowError};
use crate::{
    backend::{BackendError, Fence},
    resource::{Keep, Resource},
};
use std::{cell::RefCell, collections::VecDeque, fmt, rc::Rc};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TimelineError {
    Window(WindowError),
    Backend(BackendError),
}

impl fmt::Display for TimelineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for TimelineError {}

impl From<WindowError> for TimelineError {
    fn from(err: WindowError) -> Self {
        Self::Window(err)
    }
}

impl From<BackendError> for TimelineError {
    fn from(err: BackendError) -> Self {
        Self::Backend(err)
    }
}

/// Locked storage passed to the backend on final failure.
pub struct Retained {
    _resources: Vec<Resource>,
    _display: Option<Rc<dyn Keep>>,
}

impl Retained {
    pub(super) fn new(resources: Vec<Resource>, display: Option<Rc<dyn Keep>>) -> Self {
        Self {
            _resources: resources,
            _display: display,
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
pub(super) struct Timeline {
    state: RefCell<TimelineState>,
}

impl Timeline {
    pub(super) fn plan_submit(&self) -> Result<PendingSubmit, WindowError> {
        self.state.borrow().window.plan_submit()
    }

    pub(super) fn commit_submit(
        &self,
        pending: PendingSubmit,
        fence: Rc<dyn Fence>,
        storage: Retained,
    ) -> u64 {
        let mut state = self.state.borrow_mut();
        let (next, serial) = state.window.commit_submit(pending);
        state.window = next;
        state.pending.push_back(Submission { fence, storage });
        serial
    }

    pub(super) fn observe(&self, serial: u64, wait: bool) -> Result<bool, TimelineError> {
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

    pub(super) fn pending(&self) -> usize {
        self.state.borrow().window.pending()
    }

    pub(super) fn collect(&self) -> Result<(), TimelineError> {
        let Some(range) = self.state.borrow().window.uncompleted_serials() else {
            return Ok(());
        };
        for n in range.rev() {
            if self.observe(n, false)? {
                break;
            }
        }
        Ok(())
    }

    pub(super) fn drain(&self) -> Result<(), TimelineError> {
        let target = self.state.borrow().window.latest();
        self.observe(target, true).map(|_| ())
    }
}

impl Drop for Timeline {
    fn drop(&mut self) {
        for s in self.state.get_mut().pending.drain(..) {
            if s.fence.wait().is_err() {
                s.fence.retire(s.storage);
            }
        }
    }
}

#[derive(Clone)]
pub struct Completion {
    timeline: Rc<Timeline>,
    serial: u64,
}

impl Completion {
    pub(super) fn new(timeline: Rc<Timeline>, serial: u64) -> Self {
        Self { timeline, serial }
    }

    pub fn wait(&self) -> Result<(), TimelineError> {
        self.timeline.observe(self.serial, true).map(|_| ())
    }

    pub fn is_complete(&self) -> Result<bool, TimelineError> {
        self.timeline.observe(self.serial, false)
    }
}
