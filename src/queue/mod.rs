//! A device-bound queue composes resource access and prefix completion.
mod access;
mod readback;
mod state;
mod submit;
#[cfg(test)]
mod tests;
mod timeline;

pub use access::{Access, AccessError, Dependency};
pub use readback::ReadbackError;
pub use state::Queue;
pub use submit::{SubmitError, WriteError};
pub use timeline::{Completion, ForeignTimeline, LastUse, Retained, TimelineError, WindowError};

use crate::{backend::Backend, command::CommandBuffer, device::Buffer};

impl<B: Backend> Queue<B> {
    pub fn submit(&mut self, commands: CommandBuffer<B>) -> Result<Completion, SubmitError> {
        self.submit_retained(commands, None)
    }

    pub fn write_buffer(
        &mut self,
        buffer: &Buffer<B>,
        offset: u64,
        data: &[u8],
    ) -> Result<Completion, WriteError> {
        let commands = CommandBuffer::compile_write(self.device(), buffer, offset, data)?;
        Ok(self.submit(commands)?)
    }
}
