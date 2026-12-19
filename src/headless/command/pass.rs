//! Non-generic state machine for binding slots inside an active render pass.
use crate::headless::{
    device::{Format, Slot},
    resource::Resource,
};
use std::rc::Rc;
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

pub(super) struct PipelineSpec {
    pub(super) color: Format,
    pub(super) depth: bool,
    pub(super) stride: u64,
    pub(super) layout: Rc<[Slot]>,
}

pub(super) struct BufferSlot {
    pub(super) resource: Resource,
    pub(super) size: u64,
}

pub(super) struct DrawReads<'a> {
    pub(super) vertices: &'a Resource,
    pub(super) indices: &'a Resource,
    pub(super) bindings: &'a [Resource],
}

enum PipelineSlot {
    Unbound,
    NeedsBindings {
        stride: u64,
        layout: Rc<[Slot]>,
    },
    Ready {
        stride: u64,
        layout: Rc<[Slot]>,
        reads: Vec<Resource>,
    },
}

impl PipelineSlot {
    fn from_pipeline(spec: PipelineSpec) -> Self {
        if spec.layout.is_empty() {
            Self::Ready {
                stride: spec.stride,
                layout: spec.layout,
                reads: Vec::new(),
            }
        } else {
            Self::NeedsBindings {
                stride: spec.stride,
                layout: spec.layout,
            }
        }
    }

    fn bind_resources(&self, layout: &[Slot], reads: Vec<Resource>) -> Result<Self, PassError> {
        let (stride, expected) = match self {
            Self::Unbound => return Err(PassError::IncompatibleBindingLayout),
            Self::NeedsBindings { stride, layout } | Self::Ready { stride, layout, .. } => {
                (*stride, layout)
            }
        };
        if expected.as_ref() != layout {
            return Err(PassError::IncompatibleBindingLayout);
        }
        Ok(Self::Ready {
            stride,
            layout: expected.clone(),
            reads,
        })
    }

    fn draw_requirements(&self) -> Result<(u64, &[Resource]), PassError> {
        match self {
            Self::Unbound => Err(PassError::MissingPipeline),
            Self::NeedsBindings { .. } => Err(PassError::MissingBindings),
            Self::Ready { stride, reads, .. } => Ok((*stride, reads)),
        }
    }
}

pub(super) struct PassState {
    format: Format,
    depth: bool,
    pipeline: PipelineSlot,
    vertices: Option<BufferSlot>,
    indices: Option<BufferSlot>,
}

impl PassState {
    pub(super) fn new(format: Format, depth: bool) -> Self {
        Self {
            format,
            depth,
            pipeline: PipelineSlot::Unbound,
            vertices: None,
            indices: None,
        }
    }

    pub(super) fn bind_pipeline(&mut self, spec: PipelineSpec) -> Result<(), PassError> {
        if spec.color != self.format || spec.depth != self.depth {
            return Err(PassError::AttachmentMismatch);
        }
        self.pipeline = PipelineSlot::from_pipeline(spec);
        Ok(())
    }

    pub(super) fn bind_resources(
        &mut self,
        layout: &[Slot],
        reads: Vec<Resource>,
    ) -> Result<(), PassError> {
        self.pipeline = self.pipeline.bind_resources(layout, reads)?;
        Ok(())
    }

    pub(super) fn bind_vertices(&mut self, slot: BufferSlot) {
        self.vertices = Some(slot);
    }

    pub(super) fn bind_indices(&mut self, slot: BufferSlot) {
        self.indices = Some(slot);
    }

    pub(super) fn draw_reads(&self, count: u32) -> Result<DrawReads<'_>, PassError> {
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
