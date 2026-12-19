//! Pure 3-state leaf machine tracking the active pipeline and binding layout inside a render pass.
use super::PassError;
use crate::{
    device::{Format, Slot},
    resource::Resource,
};
use std::rc::Rc;

pub(super) struct PipelineSpec {
    pub(super) color: Format,
    pub(super) depth: bool,
    pub(super) stride: u64,
    pub(super) layout: Rc<[Slot]>,
}

pub(super) enum PipelineSlot {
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
    pub(super) fn from_pipeline(spec: PipelineSpec) -> Self {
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

    pub(super) fn bind_resources(
        &self,
        layout: &[Slot],
        reads: Vec<Resource>,
    ) -> Result<Self, PassError> {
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

    pub(super) fn draw_requirements(&self) -> Result<(u64, &[Resource]), PassError> {
        match self {
            Self::Unbound => Err(PassError::MissingPipeline),
            Self::NeedsBindings { .. } => Err(PassError::MissingBindings),
            Self::Ready { stride, reads, .. } => Ok((*stride, reads)),
        }
    }
}
