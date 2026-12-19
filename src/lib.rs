#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

pub mod backend;
mod headless;
mod presentation;
#[cfg(test)]
mod tests;
pub mod validation;
#[cfg(feature = "wgpu-backend")]
pub mod webgpu;

// 1. Backend protocol errors
pub use backend::{BackendError, DisplayError};

// 2. Device, handles, and resource lifecycle
pub use headless::{
    Access, Attribute, Binding, Bindings, Buffer, BufferDesc, Dependency, Device, DeviceError,
    Format, Pipeline, PipelineDesc, RecordingError, ResourceId, Sampler, Shader, Slot, StateError,
    Texture, TextureDesc, TextureUsage, Usage,
};

// 3. Command recording (offscreen encoder & scoped render pass)
pub use headless::{
    Attachment, CommandBuffer, CommandEncoder, CommandError, Draw, Op, Pass, PassError, RenderDesc,
    RenderPass, Transfer,
};

// 4. Queue timeline & joint offscreen operations
pub use headless::{
    read_rgba, submit, write_buffer, Completion, Queue, ReadbackError, Retained, SubmitError,
    TimelineError, WindowError, WriteError,
};

// 5. Presentation (display lease × queue completion)
pub use presentation::{
    present, CloseError, Frame, FrameCommandBuffer, FrameEncoder, FrameRenderDesc, LeaseError,
    PresentError, Presenter, SurfaceError,
};
