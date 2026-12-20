//! One holder's dependency on a queue prefix.
use super::{Completion, TimelineError};
use thiserror::Error;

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
