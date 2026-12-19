//! Pure serial-number window state machine for prefix completion.
use std::ops::RangeInclusive;
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum WindowError {
    #[error("submission serial counter exhausted")]
    CounterExhausted,
    #[error("unknown submission serial")]
    UnknownSubmission,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Lookup {
    Completed,
    Pending(usize),
    Unknown,
}

pub(crate) struct PendingSubmit {
    serial: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Window {
    submitted: u64,
    completed: u64,
}

impl Window {
    pub(super) fn lookup(self, serial: u64) -> Lookup {
        if serial <= self.completed {
            Lookup::Completed
        } else if serial <= self.submitted {
            Lookup::Pending((serial - self.completed - 1) as usize)
        } else {
            Lookup::Unknown
        }
    }

    pub(super) fn plan_submit(self) -> Result<PendingSubmit, WindowError> {
        let serial = self
            .submitted
            .checked_add(1)
            .ok_or(WindowError::CounterExhausted)?;
        Ok(PendingSubmit { serial })
    }

    pub(super) fn commit_submit(self, pending: PendingSubmit) -> (Self, u64) {
        (
            Self {
                submitted: pending.serial,
                completed: self.completed,
            },
            pending.serial,
        )
    }

    pub(super) fn complete(self, serial: u64) -> (Self, usize) {
        let target = serial.min(self.submitted);
        if target > self.completed {
            (
                Self {
                    submitted: self.submitted,
                    completed: target,
                },
                (target - self.completed) as usize,
            )
        } else {
            (self, 0)
        }
    }

    pub(super) fn latest(self) -> u64 {
        self.submitted
    }

    pub(super) fn pending(self) -> usize {
        (self.submitted - self.completed) as usize
    }

    pub(super) fn uncompleted_serials(self) -> Option<RangeInclusive<u64>> {
        (self.completed < self.submitted).then(|| (self.completed + 1)..=self.submitted)
    }
}
