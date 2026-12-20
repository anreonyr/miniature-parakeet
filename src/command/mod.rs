//! Pure declarative command data compiled atomically into an immutable `CommandBuffer`.
mod ir;
mod pass;
#[cfg(test)]
mod tests;
mod trace;

use crate::{
    backend::{Backend, BackendError},
    device::{Buffer, BufferUsage, Device, Texture, TextureUsage},
    resource::{Action, Resource},
};
pub use ir::{Attachment, ColorTarget, Command, Draw, Op, Pass, RenderPass, Transfer};
pub use pass::PassError;
use thiserror::Error;
pub use trace::RecordingError;
use trace::RecordingEvent;
pub(crate) use trace::Trace;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CommandError {
    #[error("resource belongs to another device")]
    ForeignDevice,
    #[error("buffer is not a vertex buffer")]
    NotVertexBuffer,
    #[error("buffer is not an index buffer")]
    NotIndexBuffer,
    #[error(transparent)]
    Pass(#[from] PassError),
    #[error(transparent)]
    Recording(#[from] RecordingError),
    #[error("invalid buffer write range or alignment")]
    InvalidWriteRange,
    #[error("source buffer must have staging usage")]
    NotStagingBuffer,
    #[error("copy destination must be a vertex or index buffer")]
    InvalidCopyTarget,
    #[error("invalid buffer copy range or alignment")]
    InvalidCopyRange,
    #[error("invalid texture copy layout or range")]
    InvalidTextureCopy,
    #[error("clear color components must be finite")]
    InvalidClearColor,
    #[error("render color target must have color usage")]
    InvalidColorTarget,
    #[error("depth attachment does not match color target extent or usage")]
    InvalidDepthAttachment,
    #[error(transparent)]
    Backend(#[from] BackendError),
}

fn ensure_owned<B: Backend>(device: &Device<B>, resource: &Resource) -> Result<(), CommandError> {
    if device.owns(resource) {
        Ok(())
    } else {
        Err(CommandError::ForeignDevice)
    }
}

fn ensure_transfer<B: Backend>(
    device: &Device<B>,
    src: &Buffer<B>,
    dst: &Resource,
) -> Result<(), CommandError> {
    ensure_owned(device, &src.inner)?;
    ensure_owned(device, dst)?;
    if src.desc.usage != BufferUsage::Staging {
        return Err(CommandError::NotStagingBuffer);
    }
    Ok(())
}

fn validate_write<B: Backend>(
    buffer: &Buffer<B>,
    offset: u64,
    data: &[u8],
) -> Result<Action, CommandError> {
    let valid_range = matches!(
        buffer.desc.usage,
        BufferUsage::Staging | BufferUsage::Uniform
    ) && !data.is_empty()
        && offset % 4 == 0
        && data.len() % 4 == 0
        && offset <= buffer.desc.size
        && data.len() as u64 <= buffer.desc.size - offset;
    if !valid_range {
        return Err(CommandError::InvalidWriteRange);
    }
    if offset == 0 && data.len() as u64 == buffer.desc.size {
        Ok(Action::WriteFull)
    } else {
        Ok(Action::WritePartial)
    }
}

fn validate_copy_buffer<B: Backend>(
    src: &Buffer<B>,
    offset: u64,
    dst: &Buffer<B>,
) -> Result<(), CommandError> {
    if !matches!(dst.desc.usage, BufferUsage::Vertex | BufferUsage::Index) {
        return Err(CommandError::InvalidCopyTarget);
    }
    if offset % 4 != 0 || offset > src.desc.size || dst.desc.size > src.desc.size - offset {
        return Err(CommandError::InvalidCopyRange);
    }
    Ok(())
}

fn validate_copy_to_texture<B: Backend>(
    src: &Buffer<B>,
    offset: u64,
    dst: &Texture<B>,
    pitch: u32,
) -> Result<(), CommandError> {
    let row = dst.desc.width * 4;
    let valid = dst.desc.usage == TextureUsage::Sampled
        && offset % 4 == 0
        && pitch % 4 == 0
        && pitch >= row
        && offset <= src.desc.size
        && u64::from(pitch) * u64::from(dst.desc.height - 1) + u64::from(row)
            <= src.desc.size - offset;
    if valid {
        Ok(())
    } else {
        Err(CommandError::InvalidTextureCopy)
    }
}

fn compile_stream<'f, B: Backend>(
    device: &Device<B>,
    commands: impl IntoIterator<Item = Command<'f, B>>,
    present_target: Option<&Resource>,
) -> Result<CommandBuffer<B>, CommandError> {
    let mut ops = Vec::new();
    let mut trace = Trace::default();
    for (index, command) in commands.into_iter().enumerate() {
        let op = match command {
            Command::CopyBuffer { src, offset, dst } => {
                validate_copy_buffer(&src, offset, &dst)?;
                ensure_transfer(device, &src, &dst.inner)?;
                trace.record(
                    index,
                    [
                        (&dst.inner, RecordingEvent::Upload),
                        (&src.inner, RecordingEvent::Use(Action::Read)),
                    ],
                )?;
                Op::Copy(src, offset, dst)
            }
            Command::CopyToTexture {
                src,
                offset,
                dst,
                pitch,
            } => {
                validate_copy_to_texture(&src, offset, &dst, pitch)?;
                ensure_transfer(device, &src, &dst.inner)?;
                trace.record(
                    index,
                    [
                        (&dst.inner, RecordingEvent::Upload),
                        (&src.inner, RecordingEvent::Use(Action::Read)),
                    ],
                )?;
                Op::Upload(src, offset, dst, pitch)
            }
            Command::Barrier(buffer) => {
                ensure_owned(device, &buffer.inner)?;
                trace.record(index, [(&buffer.inner, RecordingEvent::Barrier)])?;
                Op::Barrier(Transfer::Buffer(buffer))
            }
            Command::Transition(texture) => {
                ensure_owned(device, &texture.inner)?;
                trace.record(index, [(&texture.inner, RecordingEvent::Barrier)])?;
                Op::Barrier(Transfer::Texture(texture))
            }
            Command::Render(render_pass) => {
                Op::Render(pass::compile_pass(device, &mut trace, index, render_pass)?)
            }
        };
        ops.push(op);
    }
    trace.finish()?;
    if let Some(target) = present_target {
        trace.record(ops.len(), [(target, RecordingEvent::Use(Action::Present))])?;
    }
    let raw = device.backend().encode(&ops)?;
    Ok(CommandBuffer {
        device: device.clone(),
        raw,
        trace,
    })
}

pub struct CommandBuffer<B: Backend> {
    pub(crate) device: Device<B>,
    pub(crate) raw: B::Commands,
    pub(crate) trace: Trace,
}

impl<B: Backend> CommandBuffer<B> {
    pub fn compile(
        device: &Device<B>,
        commands: impl IntoIterator<Item = Command<'static, B>>,
    ) -> Result<Self, CommandError> {
        compile_stream(device, commands, None)
    }

    pub(crate) fn compile_write(
        device: &Device<B>,
        buffer: &Buffer<B>,
        offset: u64,
        data: &[u8],
    ) -> Result<Self, CommandError> {
        ensure_owned(device, &buffer.inner)?;
        let action = validate_write(buffer, offset, data)?;
        let mut trace = Trace::default();
        trace.record(0, [(&buffer.inner, RecordingEvent::Use(action))])?;
        let ops = [Op::Write(buffer.clone(), offset, data.to_vec())];
        let raw = device.backend().encode(&ops)?;
        Ok(Self {
            device: device.clone(),
            raw,
            trace,
        })
    }

    pub(crate) fn compile_present<'f>(
        device: &Device<B>,
        target: &Resource,
        commands: impl IntoIterator<Item = Command<'f, B>>,
    ) -> Result<Self, CommandError> {
        compile_stream(device, commands, Some(target))
    }
}
