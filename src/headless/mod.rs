pub(crate) mod command;
pub(crate) mod device;
pub(crate) mod queue;
mod readback;
pub(crate) mod resource;
pub(crate) mod submit;
mod upload;

use crate::backend::Backend;
pub use command::{
    Attachment, CommandBuffer, CommandEncoder, CommandError, Draw, Op, Pass, PassError, RenderDesc,
    RenderPass, Transfer,
};
pub use device::{
    Attribute, Binding, Bindings, Buffer, BufferDesc, Device, DeviceError, Format, Pipeline,
    PipelineDesc, Sampler, Shader, Slot, Texture, TextureDesc, TextureUsage, Usage,
};
pub use queue::{Completion, Queue, Retained, TimelineError, WindowError};
pub use readback::{read_rgba, ReadbackError};
pub use resource::{Access, Dependency, RecordingError, ResourceId, StateError};
use std::rc::Rc;
pub use submit::{submit, SubmitError};
pub use upload::{write_buffer, WriteError};

impl<B: Backend> Device<B> {
    pub fn pair(backend: Rc<B>) -> (Self, Queue<B>) {
        let device = Self::new(backend);
        let queue = Queue::new(device.clone());
        (device, queue)
    }
}
