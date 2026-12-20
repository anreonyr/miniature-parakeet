#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

pub mod backend;
mod command;
mod device;
mod presentation;
mod queue;
mod resource;
#[cfg(test)]
mod tests;
pub mod validation;
#[cfg(feature = "wgpu-backend")]
pub mod webgpu;

// 1. Backend protocol errors (IR types live under `gpu::backend`)
pub use backend::{BackendError, DisplayError};

// 2. Stage 1 — Device, handles, and declarative command compiler
pub use command::{
    ColorTarget, Command, CommandBuffer, CommandError, Draw, PassError, RecordingError, RenderPass,
};
pub use device::{
    Attribute, Binding, Bindings, Buffer, BufferDesc, BufferUsage, Device, DeviceError, Format,
    Pipeline, PipelineDesc, Sampler, Shader, Slot, Texture, TextureDesc, TextureUsage,
};

// 3. Stage 2 — Execution timeline (`Queue`)
pub use queue::{
    AccessError, Completion, ForeignTimeline, LastUse, Queue, ReadbackError, SubmitError,
    TimelineError, WindowError, WriteError,
};

// 4. Stage 3 — Display presentation (`Queue × Presenter`)
pub use presentation::{
    present, AcquireError, CloseError, Frame, LeaseError, PresentError, Presenter,
};

impl<B: backend::Backend> Device<B> {
    pub fn pair(backend: std::rc::Rc<B>) -> (Self, Queue<B>) {
        let device = Self::new(backend);
        let queue = Queue::new(device.clone());
        (device, queue)
    }
}
