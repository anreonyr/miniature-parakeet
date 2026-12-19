#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

pub mod backend;
mod command;
mod device;
mod queue;
mod resource;
mod surface;
#[cfg(test)]
mod tests;
pub mod validation;
#[cfg(feature = "wgpu-backend")]
pub mod webgpu;

pub use backend::{BackendError, DisplayError};
pub use command::{
    Attachment, CommandBuffer, CommandEncoder, CommandError, Draw, Op, Pass, PassError, RenderDesc,
    Target, Transfer,
};
pub use device::{
    Attribute, Binding, Bindings, Buffer, BufferDesc, Device, DeviceError, Format, Pipeline,
    PipelineDesc, Sampler, Shader, Slot, Texture, TextureDesc, TextureUsage, Usage,
};
pub use queue::{Completion, Queue, QueueError, Retained, TimelineError, WindowError};
pub use resource::{Access, Dependency, RecordingError, ResourceId, StateError};
pub use surface::{Frame, LeaseError, Surface, SurfaceError};
