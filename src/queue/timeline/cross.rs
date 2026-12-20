//! Fence calls can re-enter the timeline. Never hold a borrow across them.
use super::{Lookup, Shared, TimelineError};

impl Shared {
    pub(super) fn wait(&self, serial: u64) -> Result<(), TimelineError> {
        if let Some(fence) = self.fence(serial)? {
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
        Ok(matches!(self.window().lookup(serial), Lookup::Completed))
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
