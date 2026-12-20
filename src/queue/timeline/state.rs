//! One writer can append. Observers can retire only a prefix of accepted work.
use super::{Completion, Retained, WindowError};
use crate::backend::Fence;
use std::{cell::RefCell, collections::VecDeque, ops::RangeInclusive, rc::Rc};

struct Submission {
    fence: Rc<dyn Fence>,
    storage: Retained,
}

#[derive(Default)]
struct State {
    completed: u64,
    pending: VecDeque<Submission>,
}

impl State {
    fn latest(&self) -> u64 {
        // Insertion checks the next serial. Retirement transfers the same count
        // from pending to completed and therefore preserves the sum.
        self.completed + self.pending.len() as u64
    }

    fn retire(&mut self, serial: u64) -> Vec<Submission> {
        let count = serial.min(self.latest()).saturating_sub(self.completed) as usize;
        self.completed += count as u64;
        self.pending.drain(..count).collect()
    }
}

impl Drop for State {
    fn drop(&mut self) {
        for submission in self.pending.drain(..) {
            if submission.fence.wait().is_err() {
                submission.fence.retire(submission.storage);
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Shared {
    state: RefCell<State>,
}

impl Shared {
    pub(super) fn is_complete(&self, serial: u64) -> bool {
        serial <= self.state.borrow().completed
    }

    pub(super) fn fence(&self, serial: u64) -> Result<Option<Rc<dyn Fence>>, WindowError> {
        let state = self.state.borrow();
        if serial <= state.completed {
            return Ok(None);
        }
        if serial > state.latest() {
            return Err(WindowError::UnknownSubmission);
        }
        let index = (serial - state.completed - 1) as usize;
        Ok(Some(state.pending[index].fence.clone()))
    }

    pub(super) fn retire_prefix(&self, serial: u64) {
        // Resource destructors may re-enter the timeline after the borrow ends.
        let retired = self.state.borrow_mut().retire(serial);
        drop(retired);
    }
}

#[derive(Default)]
pub(in crate::queue) struct Timeline {
    shared: Rc<Shared>,
}

impl Timeline {
    /// Retirements can advance while this one-shot append borrows the writer.
    /// Only the serial is stable across the call to the backend.
    pub(in crate::queue) fn reserve(
        &mut self,
    ) -> Result<impl FnOnce(Rc<dyn Fence>, Retained) -> Completion + '_, WindowError> {
        let serial = {
            let mut state = self.shared.state.borrow_mut();
            let serial = state
                .latest()
                .checked_add(1)
                .ok_or(WindowError::CounterExhausted)?;
            state.pending.reserve(1);
            serial
        };
        Ok(move |fence, storage| {
            self.shared
                .state
                .borrow_mut()
                .pending
                .push_back(Submission { fence, storage });
            Completion::new(self.shared.clone(), serial)
        })
    }

    pub(in crate::queue) fn pending(&self) -> usize {
        self.shared.state.borrow().pending.len()
    }

    pub(super) fn observers(&self) -> &Shared {
        &self.shared
    }

    pub(super) fn outstanding(&self) -> Option<RangeInclusive<u64>> {
        let state = self.shared.state.borrow();
        (!state.pending.is_empty()).then(|| state.completed + 1..=state.latest())
    }

    #[cfg(test)]
    pub(super) fn at(completed: u64) -> Self {
        let timeline = Self::default();
        timeline.shared.state.borrow_mut().completed = completed;
        timeline
    }
}
