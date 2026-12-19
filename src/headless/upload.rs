//! Joint operation: CommandEncoder(write + finish) → submit(Queue, CommandBuffer).
use super::submit::{submit, SubmitError};
use crate::{
    backend::Backend,
    headless::{
        command::{CommandEncoder, CommandError},
        device::Buffer,
        queue::{Completion, Queue},
    },
};
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum WriteError {
    #[error(transparent)]
    Command(#[from] CommandError),
    #[error(transparent)]
    Submit(#[from] SubmitError),
}

pub fn write_buffer<B: Backend>(
    queue: &mut Queue<B>,
    buffer: &Buffer<B>,
    offset: u64,
    data: &[u8],
) -> Result<Completion, WriteError> {
    let mut encoder = CommandEncoder::new(queue.device());
    encoder.write(buffer, offset, data)?;
    let commands = encoder.finish()?;
    Ok(submit(queue, commands)?)
}
