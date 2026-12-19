#[cfg(test)]
mod tests;
mod window;

use crate::{
    backend::{Backend, BackendError, Fence},
    headless::{
        device::Device,
        resource::{Keep, Resource},
    },
};
use std::{cell::RefCell, collections::VecDeque, fmt, rc::Rc};
use thiserror::Error;
use window::Lookup;
pub(crate) use window::PendingSubmit;
use window::Window;
pub use window::WindowError;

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

/// Shared completion timeline observed by both `Queue` and `Completion` handles.
#[derive(Default)]
struct Timeline {
    state: RefCell<TimelineState>,
}

impl Timeline {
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

impl fmt::Debug for Completion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Completion")
            .field("serial", &self.serial)
            .finish()
    }
}

impl Completion {
    pub fn wait(&self) -> Result<(), TimelineError> {
        self.timeline.observe(self.serial, true).map(|_| ())
    }

    pub fn is_complete(&self) -> Result<bool, TimelineError> {
        self.timeline.observe(self.serial, false)
    }
}

pub struct Queue<B: Backend> {
    device: Device<B>,
    timeline: Rc<Timeline>,
}

impl<B: Backend> Queue<B> {
    pub(crate) fn new(device: Device<B>) -> Self {
        Self {
            device,
            timeline: Default::default(),
        }
    }

    pub(crate) fn device(&self) -> &Device<B> {
        &self.device
    }

    pub(crate) fn plan_submit(&self) -> Result<PendingSubmit, WindowError> {
        self.timeline.window().plan_submit()
    }

    pub(crate) fn commit_submit(
        &mut self,
        pending: PendingSubmit,
        fence: Rc<dyn Fence>,
        storage: Retained,
    ) -> Completion {
        let serial = {
            let mut state = self.timeline.state.borrow_mut();
            let (next, serial) = state.window.commit_submit(pending);
            state.window = next;
            state.pending.push_back(Submission { fence, storage });
            serial
        };
        Completion {
            timeline: self.timeline.clone(),
            serial,
        }
    }

    pub fn pending(&self) -> usize {
        self.timeline.window().pending()
    }

    pub fn collect(&mut self) -> Result<(), TimelineError> {
        let Some(range) = self.timeline.window().uncompleted_serials() else {
            return Ok(());
        };
        for n in range.rev() {
            if self.timeline.observe(n, false)? {
                break;
            }
        }
        Ok(())
    }

    pub fn drain(&mut self) -> Result<(), TimelineError> {
        let target = self.timeline.window().latest();
        self.timeline.observe(target, true).map(|_| ())
    }
}

impl<B: Backend> Drop for Queue<B> {
    fn drop(&mut self) {
        let _ = self.drain();
    }
}
