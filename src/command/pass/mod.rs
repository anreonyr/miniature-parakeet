//! Non-generic state machine for binding slots and pure render-pass compiler.
mod pipeline;

use super::{
    ir::{Draw, Pass, RenderPass},
    trace::{RecordingEvent, Trace},
    CommandError,
};
use crate::{
    backend::Backend,
    device::{BufferUsage, Device, Format, Slot, TextureUsage},
    resource::{Action, Resource},
};
use pipeline::{PipelineSlot, PipelineSpec};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum PassError {
    #[error("pipeline does not match render pass attachments")]
    AttachmentMismatch,
    #[error("bindings do not match active pipeline layout")]
    IncompatibleBindingLayout,
    #[error("no pipeline bound")]
    MissingPipeline,
    #[error("pipeline requires bindings before draw")]
    MissingBindings,
    #[error("vertex buffer is shorter than vertex stride")]
    VerticesTooShort,
    #[error("index buffer is shorter than index count")]
    IndicesTooShort,
}

struct BufferSlot {
    resource: Resource,
    size: u64,
}

struct DrawReads<'a> {
    vertices: &'a Resource,
    indices: &'a Resource,
    bindings: &'a [Resource],
}

struct PassState {
    format: Format,
    depth: bool,
    pipeline: PipelineSlot,
    vertices: Option<BufferSlot>,
    indices: Option<BufferSlot>,
}

impl PassState {
    fn new(format: Format, depth: bool) -> Self {
        Self {
            format,
            depth,
            pipeline: PipelineSlot::Unbound,
            vertices: None,
            indices: None,
        }
    }

    fn bind_pipeline(&mut self, spec: PipelineSpec) -> Result<(), PassError> {
        if spec.color != self.format || spec.depth != self.depth {
            return Err(PassError::AttachmentMismatch);
        }
        self.pipeline = PipelineSlot::from_pipeline(spec);
        Ok(())
    }

    fn bind_resources(&mut self, layout: &[Slot], reads: Vec<Resource>) -> Result<(), PassError> {
        self.pipeline = self.pipeline.bind_resources(layout, reads)?;
        Ok(())
    }

    fn bind_vertices(&mut self, slot: BufferSlot) {
        self.vertices = Some(slot);
    }

    fn bind_indices(&mut self, slot: BufferSlot) {
        self.indices = Some(slot);
    }

    fn draw_reads(&self, count: u32) -> Result<DrawReads<'_>, PassError> {
        let (stride, bindings) = self.pipeline.draw_requirements()?;
        let vertices = self
            .vertices
            .as_ref()
            .filter(|slot| slot.size >= stride)
            .ok_or(PassError::VerticesTooShort)?;
        let indices = self
            .indices
            .as_ref()
            .filter(|slot| slot.size >= u64::from(count) * 2)
            .ok_or(PassError::IndicesTooShort)?;
        Ok(DrawReads {
            vertices: &vertices.resource,
            indices: &indices.resource,
            bindings,
        })
    }
}

fn ensure_owned<B: Backend>(device: &Device<B>, resource: &Resource) -> Result<(), CommandError> {
    if device.owns(resource) {
        Ok(())
    } else {
        Err(CommandError::ForeignDevice)
    }
}

pub(super) fn compile_pass<B: Backend>(
    device: &Device<B>,
    trace: &mut Trace,
    op_index: usize,
    pass: RenderPass<'_, B>,
) -> Result<Pass<B>, CommandError> {
    if !pass.color.valid_color {
        return Err(CommandError::InvalidColorTarget);
    }
    if !pass.clear.iter().all(|x| x.is_finite()) {
        return Err(CommandError::InvalidClearColor);
    }
    ensure_owned(device, &pass.color.resource)?;
    if let Some(depth) = &pass.depth {
        ensure_owned(device, &depth.inner)?;
        if depth.desc.usage != TextureUsage::Depth
            || (depth.desc.width, depth.desc.height) != pass.color.size
        {
            return Err(CommandError::InvalidDepthAttachment);
        }
    }
    let depth_event = pass
        .depth
        .as_ref()
        .map(|depth| (&depth.inner, RecordingEvent::Use(Action::WriteFull)));
    trace.record(
        op_index,
        [(&pass.color.resource, RecordingEvent::Use(Action::WriteFull))]
            .into_iter()
            .chain(depth_event),
    )?;

    let mut state = PassState::new(pass.color.format, pass.depth.is_some());
    for draw in &pass.draws {
        match draw {
            Draw::Pipeline(pipeline) => {
                ensure_owned(device, &pipeline.inner)?;
                state.bind_pipeline(PipelineSpec {
                    color: pipeline.color,
                    depth: pipeline.depth,
                    stride: pipeline.stride,
                    layout: pipeline.layout.clone(),
                })?;
                trace.keep(&pipeline.inner);
            }
            Draw::Resources(bindings) => {
                ensure_owned(device, &bindings.inner)?;
                let reads = bindings
                    .resources
                    .iter()
                    .filter_map(|binding| binding.read_resource().cloned())
                    .collect();
                state.bind_resources(&bindings.layout, reads)?;
                trace.keep(&bindings.inner);
                for binding in bindings.resources.iter() {
                    trace.keep(binding.resource());
                }
            }
            Draw::Vertices(buffer) => {
                ensure_owned(device, &buffer.inner)?;
                if buffer.desc.usage != BufferUsage::Vertex {
                    return Err(CommandError::NotVertexBuffer);
                }
                state.bind_vertices(BufferSlot {
                    resource: buffer.inner.clone(),
                    size: buffer.desc.size,
                });
                trace.keep(&buffer.inner);
            }
            Draw::Indices(buffer) => {
                ensure_owned(device, &buffer.inner)?;
                if buffer.desc.usage != BufferUsage::Index {
                    return Err(CommandError::NotIndexBuffer);
                }
                state.bind_indices(BufferSlot {
                    resource: buffer.inner.clone(),
                    size: buffer.desc.size,
                });
                trace.keep(&buffer.inner);
            }
            Draw::Indexed(count) => {
                let reads = state.draw_reads(*count)?;
                if *count > 0 {
                    trace.record(
                        op_index,
                        [reads.vertices, reads.indices]
                            .into_iter()
                            .chain(reads.bindings.iter())
                            .map(|resource| (resource, RecordingEvent::Use(Action::Read))),
                    )?;
                }
            }
        }
    }

    Ok(Pass {
        color: pass.color.attachment,
        depth: pass.depth,
        clear: pass.clear,
        draws: pass.draws,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;

    fn make_resource() -> Resource {
        Resource::new(&Rc::new(()), Rc::new(()))
    }

    fn spec(color: Format, depth: bool, stride: u64, layout: &[Slot]) -> PipelineSpec {
        PipelineSpec {
            color,
            depth,
            stride,
            layout: layout.into(),
        }
    }

    #[test]
    fn pass_state_pipeline_and_binding_transitions() -> Result<(), PassError> {
        let layout = [Slot::Uniform(16)];
        let uniform = make_resource();
        let vertices = make_resource();
        let indices = make_resource();
        let mut state = PassState::new(Format::Rgba8, false);

        assert_eq!(state.draw_reads(0).err(), Some(PassError::MissingPipeline));
        assert_eq!(
            state.bind_resources(&layout, vec![uniform.clone()]),
            Err(PassError::IncompatibleBindingLayout)
        );
        assert_eq!(
            state.bind_pipeline(spec(Format::Rgba8, true, 12, &[])),
            Err(PassError::AttachmentMismatch)
        );

        state.bind_pipeline(spec(Format::Rgba8, false, 12, &layout))?;
        assert_eq!(state.draw_reads(3).err(), Some(PassError::MissingBindings));
        assert_eq!(
            state.bind_resources(&[], vec![]),
            Err(PassError::IncompatibleBindingLayout)
        );
        // Failed bind leaves prior NeedsBindings state intact.
        assert_eq!(state.draw_reads(3).err(), Some(PassError::MissingBindings));

        state.bind_resources(&layout, vec![uniform.clone()])?;
        assert_eq!(state.draw_reads(3).err(), Some(PassError::VerticesTooShort));

        state.bind_vertices(BufferSlot {
            resource: vertices.clone(),
            size: 12,
        });
        assert_eq!(state.draw_reads(3).err(), Some(PassError::IndicesTooShort));

        state.bind_indices(BufferSlot {
            resource: indices.clone(),
            size: 8,
        });
        assert_eq!(state.draw_reads(5).err(), Some(PassError::IndicesTooShort));
        let reads = state.draw_reads(3)?;
        assert_eq!(reads.vertices.id(), vertices.id());
        assert_eq!(reads.indices.id(), indices.id());
        assert_eq!(reads.bindings.len(), 1);
        assert_eq!(reads.bindings[0].id(), uniform.id());

        // Rebinding a pipeline with a non-empty layout clears the previous bindings.
        state.bind_pipeline(spec(Format::Rgba8, false, 12, &layout))?;
        assert_eq!(state.draw_reads(3).err(), Some(PassError::MissingBindings));

        // Rebinding a pipeline with an empty layout transitions directly to Ready.
        state.bind_pipeline(spec(Format::Rgba8, false, 12, &[]))?;
        let reads = state.draw_reads(3)?;
        assert!(reads.bindings.is_empty());
        Ok(())
    }
}
