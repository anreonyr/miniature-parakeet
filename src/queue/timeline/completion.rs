//! Completion receipts and independent last-use relations.
use super::{Shared, TimelineError};
use std::{fmt, rc::Rc};
use thiserror::Error;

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
    pub(super) fn new(shared: Rc<Shared>, serial: u64) -> Self {
        Self { shared, serial }
    }

    fn covers(&self, other: &Self) -> Option<bool> {
        Rc::ptr_eq(&self.shared, &other.shared).then_some(self.serial >= other.serial)
    }

    pub fn wait(&self) -> Result<(), TimelineError> {
        self.shared.wait(self.serial)
    }

    pub fn is_complete(&self) -> Result<bool, TimelineError> {
        self.shared.poll(self.serial)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("cannot merge completions from different timelines")]
pub struct ForeignTimeline;

/// Latest use on a single timeline. Each holder observes it independently.
/// An empty relation is ready. Failed observations leave the relation intact.
#[derive(Default, Debug)]
pub struct LastUse(Option<Completion>);

impl From<Completion> for LastUse {
    fn from(done: Completion) -> Self {
        Self(Some(done))
    }
}

impl LastUse {
    /// Merge a receipt. Older receipts never shorten an existing dependency.
    pub fn record(&mut self, done: &Completion) -> Result<(), ForeignTimeline> {
        if let Some(current) = &self.0 {
            if current.covers(done).ok_or(ForeignTimeline)? {
                return Ok(());
            }
        }
        *self = Self::from(done.clone());
        Ok(())
    }

    /// Forget the receipt only once the prefix has completed.
    pub fn poll(&mut self) -> Result<bool, TimelineError> {
        if let Some(done) = &self.0 {
            if !done.is_complete()? {
                return Ok(false);
            }
            self.0 = None;
        }
        Ok(true)
    }

    pub fn wait(&mut self) -> Result<(), TimelineError> {
        if let Some(done) = &self.0 {
            done.wait()?;
            self.0 = None;
        }
        Ok(())
    }
}
