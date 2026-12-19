mod ir;
mod pass;
#[cfg(test)]
mod tests;

use crate::{
    backend::{Backend, BackendError},
    headless::{
        device::{Bindings, Buffer, Device, Format, Pipeline, Texture, TextureUsage, Usage},
        resource::{Action, RecordingError, RecordingEvent, Resource, Resources},
    },
};
pub use ir::{Attachment, Draw, Op, Pass, RenderDesc, Transfer};
pub use pass::PassError;
use pass::{BufferSlot, PassState, PipelineSpec};
use std::rc::Rc;
use thiserror::Error;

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

pub(crate) struct ExternalTarget<'a, B: Backend> {
    pub(crate) resource: &'a Resource,
    pub(crate) native: Rc<B::Target>,
    pub(crate) format: Format,
    pub(crate) size: (u32, u32),
    pub(crate) depth: Option<&'a Texture<B>>,
    pub(crate) clear: [f64; 4],
}

struct ColorTarget<'a, B: Backend> {
    resource: &'a Resource,
    attachment: Attachment<B>,
    format: Format,
    size: (u32, u32),
}

/// Zero-allocation description of the resource events produced by one command.
enum Effect<'a> {
    One(&'a Resource, RecordingEvent),
    Two(
        (&'a Resource, RecordingEvent),
        (&'a Resource, RecordingEvent),
    ),
}

impl<'a> IntoIterator for Effect<'a> {
    type Item = (&'a Resource, RecordingEvent);
    type IntoIter = std::iter::Flatten<std::array::IntoIter<Option<Self::Item>, 2>>;

    fn into_iter(self) -> Self::IntoIter {
        let pair = match self {
            Self::One(r, ev) => [Some((r, ev)), None],
            Self::Two(first, second) => [Some(first), Some(second)],
        };
        pair.into_iter().flatten()
    }
}

fn validate_write<B: Backend>(
    b: &Buffer<B>,
    offset: u64,
    data: &[u8],
) -> Result<Action, CommandError> {
    let valid_range = matches!(b.desc.usage, Usage::Staging | Usage::Uniform)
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
    if !matches!(dst.desc.usage, Usage::Vertex | Usage::Index) {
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

pub struct CommandEncoder<B: Backend> {
    device: Device<B>,
    ops: Vec<Op<B>>,
    resources: Resources,
}

impl<B: Backend> CommandEncoder<B> {
    pub fn new(device: &Device<B>) -> Self {
        Self {
            device: device.clone(),
            ops: Vec::new(),
            resources: Resources::default(),
        }
    }

    fn own(&self, r: &Resource) -> Result<(), CommandError> {
        if self.device.owns(r) {
            Ok(())
        } else {
            Err(CommandError::ForeignDevice)
        }
    }

    fn own_transfer(&self, src: &Buffer<B>, dst: &Resource) -> Result<(), CommandError> {
        self.own(&src.inner)?;
        self.own(dst)?;
        if src.desc.usage != Usage::Staging {
            return Err(CommandError::NotStagingBuffer);
        }
        Ok(())
    }

    fn record(&mut self, effect: Effect<'_>, op: Op<B>) -> Result<(), CommandError> {
        let steps = self.resources.plan_steps(effect)?;
        self.resources.apply_steps(self.ops.len(), steps);
        self.ops.push(op);
        Ok(())
    }

    fn begin_target(
        &mut self,
        color: ColorTarget<'_, B>,
        depth: Option<&Texture<B>>,
        clear: [f64; 4],
    ) -> Result<RenderPass<'_, B>, CommandError> {
        if !clear.iter().all(|x| x.is_finite()) {
            return Err(CommandError::InvalidClearColor);
        }
        self.own(color.resource)?;
        let effect = if let Some(t) = depth {
            self.own(&t.inner)?;
            if t.desc.usage != TextureUsage::Depth || (t.desc.width, t.desc.height) != color.size {
                return Err(CommandError::InvalidDepthAttachment);
            }
            Effect::Two(
                (&t.inner, RecordingEvent::Use(Action::WriteFull)),
                (color.resource, RecordingEvent::Use(Action::WriteFull)),
            )
        } else {
            Effect::One(color.resource, RecordingEvent::Use(Action::WriteFull))
        };
        let steps = self.resources.plan_steps(effect)?;
        self.resources.apply_steps(self.ops.len(), steps);
        Ok(RenderPass {
            encoder: self,
            state: PassState::new(color.format, depth.is_some()),
            record: Some(Pass {
                color_id: color.resource.id(),
                color: color.attachment,
                depth: depth.cloned(),
                clear,
                draws: Vec::new(),
            }),
        })
    }

    pub(crate) fn write(
        &mut self,
        b: &Buffer<B>,
        offset: u64,
        data: &[u8],
    ) -> Result<(), CommandError> {
        self.own(&b.inner)?;
        let action = validate_write(b, offset, data)?;
        self.record(
            Effect::One(&b.inner, RecordingEvent::Use(action)),
            Op::Write(b.clone(), offset, data.to_vec()),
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
            Effect::Two(
                (&dst.inner, RecordingEvent::Upload),
                (&src.inner, RecordingEvent::Use(Action::Read)),
            ),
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
            Effect::Two(
                (&dst.inner, RecordingEvent::Upload),
                (&src.inner, RecordingEvent::Use(Action::Read)),
            ),
            Op::Upload(src.clone(), offset, dst.clone(), pitch),
        )
    }

    pub fn barrier(&mut self, b: &Buffer<B>) -> Result<(), CommandError> {
        self.own(&b.inner)?;
        self.record(
            Effect::One(&b.inner, RecordingEvent::Barrier),
            Op::Barrier(Transfer::Buffer(b.clone())),
        )
    }

    pub fn transition(&mut self, t: &Texture<B>) -> Result<(), CommandError> {
        self.own(&t.inner)?;
        self.record(
            Effect::One(&t.inner, RecordingEvent::Barrier),
            Op::Barrier(Transfer::Texture(t.clone())),
        )
    }

    pub fn begin_render(
        &mut self,
        d: RenderDesc<'_, B>,
    ) -> Result<RenderPass<'_, B>, CommandError> {
        if d.color.desc.usage != TextureUsage::Color {
            return Err(CommandError::InvalidColorTarget);
        }
        self.begin_target(
            ColorTarget {
                resource: &d.color.inner,
                attachment: Attachment::Color(d.color.clone()),
                format: d.color.desc.format,
                size: (d.color.desc.width, d.color.desc.height),
            },
            d.depth,
            d.clear,
        )
    }

    pub(crate) fn begin_external_render(
        &mut self,
        target: ExternalTarget<'_, B>,
    ) -> Result<RenderPass<'_, B>, CommandError> {
        self.begin_target(
            ColorTarget {
                resource: target.resource,
                attachment: Attachment::Surface(target.native),
                format: target.format,
                size: target.size,
            },
            target.depth,
            target.clear,
        )
    }

    pub fn finish(self) -> Result<CommandBuffer<B>, CommandError> {
        self.resources.finish()?;
        let raw = self.device.backend().encode(&self.ops)?;
        Ok(CommandBuffer {
            device: self.device,
            raw,
            resources: self.resources,
        })
    }

    pub(crate) fn finish_with_action(
        mut self,
        target: &Resource,
        action: Action,
    ) -> Result<CommandBuffer<B>, CommandError> {
        self.resources.finish()?;
        let step = self
            .resources
            .plan_steps(Effect::One(target, RecordingEvent::Use(action)))?;
        self.resources.apply_steps(self.ops.len(), step);
        let raw = self.device.backend().encode(&self.ops)?;
        Ok(CommandBuffer {
            device: self.device,
            raw,
            resources: self.resources,
        })
    }
}

pub struct RenderPass<'a, B: Backend> {
    encoder: &'a mut CommandEncoder<B>,
    state: PassState,
    record: Option<Pass<B>>,
}

impl<B: Backend> RenderPass<'_, B> {
    fn push(&mut self, draw: Draw<B>) {
        if let Some(record) = self.record.as_mut() {
            record.draws.push(draw);
        }
    }

    pub fn bind_pipeline(&mut self, p: &Pipeline<B>) -> Result<(), CommandError> {
        self.encoder.own(&p.inner)?;
        self.state.bind_pipeline(PipelineSpec {
            color: p.color,
            depth: p.depth,
            stride: p.stride,
            layout: p.layout.clone(),
        })?;
        self.encoder.resources.keep(&p.inner);
        self.push(Draw::Pipeline(p.clone()));
        Ok(())
    }

    pub fn bind_resources(&mut self, b: &Bindings<B>) -> Result<(), CommandError> {
        self.encoder.own(&b.inner)?;
        let reads = b
            .resources
            .iter()
            .filter_map(|binding| binding.read_resource().cloned())
            .collect();
        self.state.bind_resources(&b.layout, reads)?;
        self.encoder.resources.keep(&b.inner);
        for binding in b.resources.iter() {
            self.encoder.resources.keep(binding.resource());
        }
        self.push(Draw::Resources(b.clone()));
        Ok(())
    }

    pub fn bind_vertex_buffer(&mut self, b: &Buffer<B>) -> Result<(), CommandError> {
        self.encoder.own(&b.inner)?;
        if b.desc.usage != Usage::Vertex {
            return Err(CommandError::NotVertexBuffer);
        }
        self.state.bind_vertices(BufferSlot {
            resource: b.inner.clone(),
            size: b.desc.size,
        });
        self.encoder.resources.keep(&b.inner);
        self.push(Draw::Vertices(b.clone()));
        Ok(())
    }

    pub fn bind_index_buffer(&mut self, b: &Buffer<B>) -> Result<(), CommandError> {
        self.encoder.own(&b.inner)?;
        if b.desc.usage != Usage::Index {
            return Err(CommandError::NotIndexBuffer);
        }
        self.state.bind_indices(BufferSlot {
            resource: b.inner.clone(),
            size: b.desc.size,
        });
        self.encoder.resources.keep(&b.inner);
        self.push(Draw::Indices(b.clone()));
        Ok(())
    }

    pub fn draw_indexed(&mut self, count: u32) -> Result<(), CommandError> {
        let reads = self.state.draw_reads(count)?;
        if count > 0 {
            let geometry = [reads.vertices, reads.indices];
            let events = geometry
                .into_iter()
                .chain(reads.bindings.iter())
                .map(|resource| (resource, RecordingEvent::Use(Action::Read)));
            let steps = self.encoder.resources.plan_steps(events)?;
            self.encoder
                .resources
                .apply_steps(self.encoder.ops.len(), steps);
        }
        self.push(Draw::Indexed(count));
        Ok(())
    }

    pub fn end(self) {}
}

impl<B: Backend> Drop for RenderPass<'_, B> {
    fn drop(&mut self) {
        if let Some(record) = self.record.take() {
            self.encoder.ops.push(Op::Render(record));
        }
    }
}

pub struct CommandBuffer<B: Backend> {
    pub(crate) device: Device<B>,
    pub(crate) raw: B::Commands,
    pub(crate) resources: Resources,
}
