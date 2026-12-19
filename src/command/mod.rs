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
pub use ir::{Attachment, ColorTarget, Draw, Op, Pass, RenderDesc, Transfer};
pub use pass::{PassError, RenderPass};
use std::marker::PhantomData;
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

fn validate_write<B: Backend>(
    b: &Buffer<B>,
    offset: u64,
    data: &[u8],
) -> Result<Action, CommandError> {
    let valid_range = matches!(b.desc.usage, BufferUsage::Staging | BufferUsage::Uniform)
        && !data.is_empty()
        && offset % 4 == 0
        && data.len() % 4 == 0
        && offset <= b.desc.size
        && data.len() as u64 <= b.desc.size - offset;
    if !valid_range {
        return Err(CommandError::InvalidWriteRange);
    }
    if offset == 0 && data.len() as u64 == b.desc.size {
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

pub struct CommandEncoder<'scope, B: Backend> {
    device: Device<B>,
    ops: Vec<Op<B>>,
    trace: Trace,
    // Invariant in `'scope` so a scoped `ColorTarget<'scope, B>` cannot escape into another encoder.
    _scope: PhantomData<fn(&'scope ()) -> &'scope ()>,
}

impl<B: Backend> CommandEncoder<'static, B> {
    pub fn new(device: &Device<B>) -> Self {
        Self::scoped(device)
    }

    pub fn finish(self) -> Result<CommandBuffer<B>, CommandError> {
        self.trace.finish()?;
        self.encode()
    }
}

impl<'scope, B: Backend> CommandEncoder<'scope, B> {
    pub(crate) fn scoped(device: &Device<B>) -> Self {
        Self {
            device: device.clone(),
            ops: Vec::new(),
            trace: Trace::default(),
            _scope: PhantomData,
        }
    }

    fn encode(self) -> Result<CommandBuffer<B>, CommandError> {
        let raw = self.device.backend().encode(&self.ops)?;
        Ok(CommandBuffer {
            device: self.device,
            raw,
            trace: self.trace,
        })
    }

    pub(crate) fn finish_present(
        mut self,
        target: &Resource,
    ) -> Result<CommandBuffer<B>, CommandError> {
        self.trace.finish()?;
        self.trace.record(
            self.ops.len(),
            [(target, RecordingEvent::Use(Action::Present))],
        )?;
        self.encode()
    }

    pub(super) fn own(&self, resource: &Resource) -> Result<(), CommandError> {
        if self.device.owns(resource) {
            Ok(())
        } else {
            Err(CommandError::ForeignDevice)
        }
    }

    pub(super) fn keep(&mut self, resource: &Resource) {
        self.trace.keep(resource);
    }

    pub(super) fn record_reads<'a>(
        &mut self,
        resources: impl IntoIterator<Item = &'a Resource>,
    ) -> Result<(), CommandError> {
        self.trace.record(
            self.ops.len(),
            resources
                .into_iter()
                .map(|resource| (resource, RecordingEvent::Use(Action::Read))),
        )?;
        Ok(())
    }

    pub(super) fn push_pass(&mut self, pass: Pass<B>) {
        self.ops.push(Op::Render(pass));
    }

    fn own_transfer(&self, src: &Buffer<B>, dst: &Resource) -> Result<(), CommandError> {
        self.own(&src.inner)?;
        self.own(dst)?;
        if src.desc.usage != BufferUsage::Staging {
            return Err(CommandError::NotStagingBuffer);
        }
        Ok(())
    }

    fn record<'a>(
        &mut self,
        events: impl IntoIterator<Item = (&'a Resource, RecordingEvent)>,
        op: Op<B>,
    ) -> Result<(), CommandError> {
        self.trace.record(self.ops.len(), events)?;
        self.ops.push(op);
        Ok(())
    }

    pub(crate) fn write(
        &mut self,
        buffer: &Buffer<B>,
        offset: u64,
        data: &[u8],
    ) -> Result<(), CommandError> {
        self.own(&buffer.inner)?;
        let action = validate_write(buffer, offset, data)?;
        self.record(
            [(&buffer.inner, RecordingEvent::Use(action))],
            Op::Write(buffer.clone(), offset, data.to_vec()),
        )
    }

    pub fn copy_buffer(
        &mut self,
        src: &Buffer<B>,
        offset: u64,
        dst: &Buffer<B>,
    ) -> Result<(), CommandError> {
        validate_copy_buffer(src, offset, dst)?;
        self.own_transfer(src, &dst.inner)?;
        self.record(
            [
                (&dst.inner, RecordingEvent::Upload),
                (&src.inner, RecordingEvent::Use(Action::Read)),
            ],
            Op::Copy(src.clone(), offset, dst.clone()),
        )
    }

    /// Pitch counts source bytes; native row alignment is a backend detail.
    pub fn copy_to_texture(
        &mut self,
        src: &Buffer<B>,
        offset: u64,
        dst: &Texture<B>,
        pitch: u32,
    ) -> Result<(), CommandError> {
        validate_copy_to_texture(src, offset, dst, pitch)?;
        self.own_transfer(src, &dst.inner)?;
        self.record(
            [
                (&dst.inner, RecordingEvent::Upload),
                (&src.inner, RecordingEvent::Use(Action::Read)),
            ],
            Op::Upload(src.clone(), offset, dst.clone(), pitch),
        )
    }

    pub fn barrier(&mut self, buffer: &Buffer<B>) -> Result<(), CommandError> {
        self.own(&buffer.inner)?;
        self.record(
            [(&buffer.inner, RecordingEvent::Barrier)],
            Op::Barrier(Transfer::Buffer(buffer.clone())),
        )
    }

    pub fn transition(&mut self, texture: &Texture<B>) -> Result<(), CommandError> {
        self.own(&texture.inner)?;
        self.record(
            [(&texture.inner, RecordingEvent::Barrier)],
            Op::Barrier(Transfer::Texture(texture.clone())),
        )
    }

    pub fn begin_render(
        &mut self,
        desc: RenderDesc<'_, 'scope, B>,
    ) -> Result<RenderPass<'_, 'scope, B>, CommandError> {
        if !desc.color.valid_color {
            return Err(CommandError::InvalidColorTarget);
        }
        if !desc.clear.iter().all(|x| x.is_finite()) {
            return Err(CommandError::InvalidClearColor);
        }
        self.own(&desc.color.resource)?;
        if let Some(t) = desc.depth {
            self.own(&t.inner)?;
            if t.desc.usage != TextureUsage::Depth
                || (t.desc.width, t.desc.height) != desc.color.size
            {
                return Err(CommandError::InvalidDepthAttachment);
            }
        }
        let depth_event = desc
            .depth
            .map(|t| (&t.inner, RecordingEvent::Use(Action::WriteFull)));
        self.trace.record(
            self.ops.len(),
            [(&desc.color.resource, RecordingEvent::Use(Action::WriteFull))]
                .into_iter()
                .chain(depth_event),
        )?;
        Ok(RenderPass::new(
            self,
            desc.color.format,
            desc.depth.is_some(),
            Pass {
                color: desc.color.attachment,
                depth: desc.depth.cloned(),
                clear: desc.clear,
                draws: Vec::new(),
            },
        ))
    }
}

pub struct CommandBuffer<B: Backend> {
    pub(crate) device: Device<B>,
    pub(crate) raw: B::Commands,
    pub(crate) trace: Trace,
}
