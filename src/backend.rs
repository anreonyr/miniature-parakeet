//! Implement Backend for a cloneable device context. Native storage is held
//! until all uses retire. Submission failure means no work was accepted.
//! A successful fence covers the entire preceding single-queue prefix.
use crate::device::{Binding, BufferDesc, Pipeline, PipelineDesc, Texture, TextureDesc};
pub use crate::{
    command::{Attachment, Draw, Op, Pass, Transfer},
    queue::{Access, Dependency, Retained},
    resource::ResourceId,
};
use std::rc::Rc;
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{0}")]
pub struct BackendError(pub String);

impl BackendError {
    pub fn new(msg: impl Into<String>) -> Self {
        Self(msg.into())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DisplayError {
    #[error("display is busy")]
    Busy,
    #[error("display is closed")]
    Closed,
    #[error("display failed: {0}")]
    Failed(String),
}

pub trait Fence {
    fn poll(&self) -> Result<bool, BackendError>;
    fn wait(&self) -> Result<(), BackendError>;
    /// Last observer disappeared and wait failed. Take over storage until the
    /// device is idle, or synchronously cancel the work before releasing it.
    fn retire(&self, resources: Retained);
}

pub trait Image {
    /// Take over presentation storage until display release, even after local close.
    fn present(self: Box<Self>) -> Result<(), DisplayError>;
}

pub trait Display<B: Backend> {
    fn acquire(&self) -> Result<(B::Target, Box<dyn Image>), DisplayError>;
    fn close(&self) -> Result<(), DisplayError>;
}

pub trait Backend: Clone + 'static {
    type Buffer: 'static;
    type Texture: 'static;
    type Shader: 'static;
    type Sampler: 'static;
    type Pipeline: 'static;
    type Bindings: 'static;
    type Target: 'static;
    type Commands;
    fn buffer(&self, desc: BufferDesc) -> Result<Self::Buffer, BackendError>;
    fn texture(&self, desc: TextureDesc) -> Result<Self::Texture, BackendError>;
    fn shader(&self, source: &str) -> Result<Self::Shader, BackendError>;
    fn sampler(&self) -> Result<Self::Sampler, BackendError>;
    fn pipeline(&self, desc: &PipelineDesc<Self>) -> Result<Self::Pipeline, BackendError>;
    fn bindings(
        &self,
        pipeline: &Pipeline<Self>,
        entries: &[Binding<Self>],
    ) -> Result<Self::Bindings, BackendError>;
    /// Honor operations in order, including dependencies on earlier submissions.
    fn encode(&self, ops: &[Op<Self>]) -> Result<Self::Commands, BackendError>;
    /// The dependencies are resolved at submission, not recording time. Each transition
    /// must be honored at its op boundary by native barriers or implicit tracking.
    /// Transfer destinations are made readable by Barrier. Attachment contents
    /// are discarded at pass start. Present follows the last color write.
    fn submit(
        &self,
        commands: Self::Commands,
        dependencies: &[Dependency],
    ) -> Result<Rc<dyn Fence>, BackendError>;
    /// Synchronous readback after queue drain.
    fn read(
        &self,
        texture: &Texture<Self>,
        dependency: Dependency,
    ) -> Result<Vec<u8>, BackendError>;
}
