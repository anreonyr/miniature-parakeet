//! Fence calls can re-enter the timeline. Never hold a borrow across them.
use super::{Shared, Timeline, TimelineError};

impl Shared {
    pub(super) fn wait(&self, serial: u64) -> Result<(), TimelineError> {
        let fence = self.fence(serial)?;
        if let Some(fence) = fence {
            fence.wait()?;
            self.retire_prefix(serial);
        }
        Ok(())
    }

    pub(super) fn poll(&self, serial: u64) -> Result<bool, TimelineError> {
        let Some(fence) = self.fence(serial)? else {
            return Ok(true);
        };
        if fence.poll()? {
            self.retire_prefix(serial);
            return Ok(true);
        }
        // A nested observer may already have retired a longer prefix.
        Ok(self.is_complete(serial))
    }
}

impl Timeline {
    pub(in crate::queue) fn collect(&self) -> Result<(), TimelineError> {
        if let Some(range) = self.outstanding() {
            for serial in range.rev() {
                if self.observers().poll(serial)? {
                    break;
                }
            }
        }
        Ok(())
    }

    pub(in crate::queue) fn drain(&self) -> Result<(), TimelineError> {
        if let Some(range) = self.outstanding() {
            self.observers().wait(*range.end())?;
        }
        Ok(())
    }
}
