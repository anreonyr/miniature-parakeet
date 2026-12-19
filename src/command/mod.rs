mod pass;
#[cfg(test)]
mod tests;

use crate::{
    backend::{Backend, BackendError},
    device::{Binding, Bindings, Buffer, Device, Pipeline, Texture, TextureUsage, Usage},
    resource::{Action, RecordingError, RecordingEvent, Resource, ResourceId, Resources},
    surface::Frame,
};
pub use pass::PassError;
use pass::{BufferSlot, PassState, PipelineSpec};
use std::{fmt, rc::Rc};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandError {
    ForeignDevice,
    InsidePass,
    OutsidePass,
    NotVertexBuffer,
    NotIndexBuffer,
    Pass(PassError),
    Recording(RecordingError),
    InvalidWriteRange,
    UninitializedPartialWrite,
    NotStagingBuffer,
    InvalidCopyTarget,
    InvalidCopyRange,
    InvalidTextureCopy,
    InvalidClearColor,
    InvalidColorTarget,
    InvalidDepthAttachment,
    SecondFrame,
    Backend(BackendError),
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for CommandError {}

impl From<PassError> for CommandError {
    fn from(err: PassError) -> Self {
        Self::Pass(err)
    }
}

impl From<RecordingError> for CommandError {
    fn from(err: RecordingError) -> Self {
        Self::Recording(err)
    }
}

impl From<BackendError> for CommandError {
    fn from(err: BackendError) -> Self {
        Self::Backend(err)
    }
}

pub enum Target<'a, B: Backend> {
    Texture(&'a Texture<B>),
    Frame(Frame<B>),
}

pub struct RenderDesc<'a, B: Backend> {
    pub color: Target<'a, B>,
    pub depth: Option<&'a Texture<B>>,
    pub clear: [f64; 4],
}

pub enum Attachment<B: Backend> {
    Color(Texture<B>),
    Surface(Rc<B::Target>),
}

pub enum Transfer<B: Backend> {
    Buffer(Buffer<B>),
    Texture(Texture<B>),
}

pub struct Pass<B: Backend> {
    pub color: Attachment<B>,
    pub color_id: ResourceId,
    pub depth: Option<Texture<B>>,
    pub clear: [f64; 4],
    pub draws: Vec<Draw<B>>,
}

pub enum Draw<B: Backend> {
    Pipeline(Pipeline<B>),
    Resources(Bindings<B>),
    Vertices(Buffer<B>),
    Indices(Buffer<B>),
    Indexed(u32),
}

pub enum Op<B: Backend> {
    Write(Buffer<B>, u64, Vec<u8>),
    Copy(Buffer<B>, u64, Buffer<B>),
    Upload(Buffer<B>, u64, Texture<B>, u32),
    Barrier(Transfer<B>),
    Render(Pass<B>),
}

// Pure parameter rules, independent of encoder state.
fn validate_write<B: Backend>(b: &Buffer<B>, offset: u64, data: &[u8]) -> Result<(), CommandError> {
    let valid_range = matches!(b.desc.usage, Usage::Staging | Usage::Uniform)
        && !data.is_empty()
        && offset % 4 == 0
        && data.len() % 4 == 0
        && offset <= b.desc.size
        && data.len() as u64 <= b.desc.size - offset;
    if !valid_range {
        return Err(CommandError::InvalidWriteRange);
    }
    if !b.inner.initialized() && (offset != 0 || data.len() as u64 != b.desc.size) {
        return Err(CommandError::UninitializedPartialWrite);
    }
    Ok(())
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

struct FrameSlot<B: Backend> {
    frame: Option<Frame<B>>,
}

impl<B: Backend> Default for FrameSlot<B> {
    fn default() -> Self {
        Self { frame: None }
    }
}

impl<B: Backend> FrameSlot<B> {
    fn can_attach(&self) -> Result<(), CommandError> {
        if self.frame.is_none() {
            Ok(())
        } else {
            Err(CommandError::SecondFrame)
        }
    }

    fn attach(&mut self, frame: Frame<B>) {
        self.frame = Some(frame);
    }

    fn target(&self) -> Option<&Resource> {
        self.frame.as_ref().map(Frame::target)
    }

    fn into_inner(self) -> Option<Frame<B>> {
        self.frame
    }
}

struct ActivePass<B: Backend> {
    state: PassState,
    record: Pass<B>,
}

pub struct CommandEncoder<B: Backend> {
    device: Device<B>,
    ops: Vec<Op<B>>,
    resources: Resources,
    pass: Option<ActivePass<B>>,
    frame: FrameSlot<B>,
}

pub struct CommandBuffer<B: Backend> {
    pub(crate) device: Device<B>,
    pub(crate) raw: B::Commands,
    pub(crate) resources: Resources,
    pub(crate) frame: Option<Frame<B>>,
}

impl<B: Backend> CommandEncoder<B> {
    pub(crate) fn new(device: Device<B>) -> Self {
        Self {
            device,
            ops: Vec::new(),
            resources: Resources::default(),
            pass: None,
            frame: FrameSlot::default(),
        }
    }

    fn require_outside(&self) -> Result<(), CommandError> {
        if self.pass.is_none() {
            Ok(())
        } else {
            Err(CommandError::InsidePass)
        }
    }

    fn check_owner(&self, resource: &Resource) -> Result<(), CommandError> {
        if self.device.owns(resource) {
            Ok(())
        } else {
            Err(CommandError::ForeignDevice)
        }
    }

    pub(crate) fn write(
        &mut self,
        b: &Buffer<B>,
        offset: u64,
        data: &[u8],
    ) -> Result<(), CommandError> {
        self.check_owner(&b.inner)?;
        validate_write(b, offset, data)?;
        let plan = self
            .resources
            .plan_steps([(&b.inner, RecordingEvent::Use(Action::Write))])?;
        self.resources.apply_steps(self.ops.len(), plan);
        self.ops.push(Op::Write(b.clone(), offset, data.to_vec()));
        Ok(())
    }

    fn transfer(&mut self, src: &Buffer<B>, dst: &Resource) -> Result<(), CommandError> {
        self.require_outside()?;
        self.check_owner(&src.inner)?;
        self.check_owner(dst)?;
        if src.desc.usage != Usage::Staging {
            return Err(CommandError::NotStagingBuffer);
        }
        let plan = self.resources.plan_steps([
            (dst, RecordingEvent::Upload),
            (&src.inner, RecordingEvent::Use(Action::Read)),
        ])?;
        self.resources.apply_steps(self.ops.len(), plan);
        Ok(())
    }

    pub fn copy_buffer(
        &mut self,
        src: &Buffer<B>,
        offset: u64,
        dst: &Buffer<B>,
    ) -> Result<(), CommandError> {
        validate_copy_buffer(src, offset, dst)?;
        self.transfer(src, &dst.inner)?;
        self.ops.push(Op::Copy(src.clone(), offset, dst.clone()));
        Ok(())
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
        self.transfer(src, &dst.inner)?;
        self.ops
            .push(Op::Upload(src.clone(), offset, dst.clone(), pitch));
        Ok(())
    }

    fn release(&mut self, r: &Resource) -> Result<(), CommandError> {
        self.require_outside()?;
        self.check_owner(r)?;
        let plan = self.resources.plan_steps([(r, RecordingEvent::Barrier)])?;
        self.resources.apply_steps(self.ops.len(), plan);
        Ok(())
    }

    pub fn barrier(&mut self, b: &Buffer<B>) -> Result<(), CommandError> {
        self.release(&b.inner)?;
        self.ops.push(Op::Barrier(Transfer::Buffer(b.clone())));
        Ok(())
    }

    pub fn transition(&mut self, t: &Texture<B>) -> Result<(), CommandError> {
        self.release(&t.inner)?;
        self.ops.push(Op::Barrier(Transfer::Texture(t.clone())));
        Ok(())
    }

    pub fn begin_render(&mut self, d: RenderDesc<'_, B>) -> Result<(), CommandError> {
        self.require_outside()?;
        if !d.clear.iter().all(|x| x.is_finite()) {
            return Err(CommandError::InvalidClearColor);
        }
        let (color, format, size) = match &d.color {
            Target::Texture(t) => {
                if t.desc.usage != TextureUsage::Color {
                    return Err(CommandError::InvalidColorTarget);
                }
                (&t.inner, t.desc.format, (t.desc.width, t.desc.height))
            }
            Target::Frame(f) => {
                self.frame.can_attach()?;
                f.parts()
            }
        };
        self.check_owner(color)?;
        let depth_event = if let Some(t) = d.depth {
            self.check_owner(&t.inner)?;
            if t.desc.usage != TextureUsage::Depth || (t.desc.width, t.desc.height) != size {
                return Err(CommandError::InvalidDepthAttachment);
            }
            Some((&t.inner, RecordingEvent::Use(Action::Write)))
        } else {
            None
        };
        let color_event = [(color, RecordingEvent::Use(Action::Write))];
        let plan = self
            .resources
            .plan_steps(depth_event.into_iter().chain(color_event))?;

        let record = Pass {
            color_id: color.id(),
            color: match &d.color {
                Target::Texture(t) => Attachment::Color((*t).clone()),
                Target::Frame(f) => Attachment::Surface(f.native.clone()),
            },
            depth: d.depth.cloned(),
            clear: d.clear,
            draws: Vec::new(),
        };
        self.resources.apply_steps(self.ops.len(), plan);
        self.pass = Some(ActivePass {
            state: PassState::new(format, d.depth.is_some()),
            record,
        });
        if let Target::Frame(frame) = d.color {
            self.frame.attach(frame);
        }
        Ok(())
    }

    pub fn bind_pipeline(&mut self, p: &Pipeline<B>) -> Result<(), CommandError> {
        self.check_owner(&p.inner)?;
        let active = self.pass.as_mut().ok_or(CommandError::OutsidePass)?;
        active.state.bind_pipeline(PipelineSpec {
            color: p.color,
            depth: p.depth,
            stride: p.stride,
            layout: p.layout.clone(),
        })?;
        self.resources.keep(&p.inner);
        active.record.draws.push(Draw::Pipeline(p.clone()));
        Ok(())
    }

    pub fn bind_resources(&mut self, b: &Bindings<B>) -> Result<(), CommandError> {
        self.check_owner(&b.inner)?;
        let active = self.pass.as_mut().ok_or(CommandError::OutsidePass)?;
        let reads = b
            .resources
            .iter()
            .filter_map(|binding| match binding {
                Binding::Uniform(buffer) => Some(buffer.inner.clone()),
                Binding::Texture(texture) => Some(texture.inner.clone()),
                Binding::Sampler(_) => None,
            })
            .collect();
        active.state.bind_resources(&b.layout, reads)?;
        self.resources.keep(&b.inner);
        for binding in b.resources.iter() {
            match binding {
                Binding::Uniform(buffer) => self.resources.keep(&buffer.inner),
                Binding::Texture(texture) => self.resources.keep(&texture.inner),
                Binding::Sampler(sampler) => self.resources.keep(&sampler.inner),
            }
        }
        active.record.draws.push(Draw::Resources(b.clone()));
        Ok(())
    }

    pub fn bind_vertex_buffer(&mut self, b: &Buffer<B>) -> Result<(), CommandError> {
        let active = self.pass.as_mut().ok_or(CommandError::OutsidePass)?;
        if !self.device.owns(&b.inner) {
            return Err(CommandError::ForeignDevice);
        }
        if b.desc.usage != Usage::Vertex {
            return Err(CommandError::NotVertexBuffer);
        }
        active.state.bind_vertices(BufferSlot {
            resource: b.inner.clone(),
            size: b.desc.size,
        });
        self.resources.keep(&b.inner);
        active.record.draws.push(Draw::Vertices(b.clone()));
        Ok(())
    }

    pub fn bind_index_buffer(&mut self, b: &Buffer<B>) -> Result<(), CommandError> {
        let active = self.pass.as_mut().ok_or(CommandError::OutsidePass)?;
        if !self.device.owns(&b.inner) {
            return Err(CommandError::ForeignDevice);
        }
        if b.desc.usage != Usage::Index {
            return Err(CommandError::NotIndexBuffer);
        }
        active.state.bind_indices(BufferSlot {
            resource: b.inner.clone(),
            size: b.desc.size,
        });
        self.resources.keep(&b.inner);
        active.record.draws.push(Draw::Indices(b.clone()));
        Ok(())
    }

    pub fn draw_indexed(&mut self, count: u32) -> Result<(), CommandError> {
        let active = self.pass.as_mut().ok_or(CommandError::OutsidePass)?;
        let reads = active.state.draw_reads(count)?;
        if count > 0 {
            let geometry = [reads.vertices, reads.indices];
            let events = geometry
                .into_iter()
                .chain(reads.bindings.iter())
                .map(|resource| (resource, RecordingEvent::Use(Action::Read)));
            let plan = self.resources.plan_steps(events)?;
            self.resources.apply_steps(self.ops.len(), plan);
        }
        active.record.draws.push(Draw::Indexed(count));
        Ok(())
    }

    pub fn end_render(&mut self) -> Result<(), CommandError> {
        let active = self.pass.take().ok_or(CommandError::OutsidePass)?;
        self.ops.push(Op::Render(active.record));
        Ok(())
    }

    pub fn finish(mut self) -> Result<CommandBuffer<B>, CommandError> {
        self.require_outside()?;
        self.resources.finish()?;
        if let Some(target) = self.frame.target() {
            let plan = self
                .resources
                .plan_steps([(target, RecordingEvent::Use(Action::Present))])?;
            self.resources.apply_steps(self.ops.len(), plan);
        }
        let raw = self.device.backend().encode(&self.ops)?;
        Ok(CommandBuffer {
            device: self.device,
            raw,
            resources: self.resources,
            frame: self.frame.into_inner(),
        })
    }
}
