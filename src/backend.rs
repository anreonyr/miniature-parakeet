//! Implement Backend for a cloneable device context. Native storage is held
//! until all uses retire. Submission failure means no work was accepted.
//! A successful fence covers the entire preceding single-queue prefix.
use super::*;
pub trait Fence {
    fn poll(&self) -> Result<bool>;
    fn wait(&self) -> Result<()>;
    /// Last observer disappeared and wait failed. Take over storage until the
    /// device is idle, or synchronously cancel the work before releasing it.
    fn retire(&self, resources: Retained);
}
pub trait Image {
    /// Take over presentation storage until display release, even after local close.
    fn present(self: Box<Self>) -> Result<()>;
}
pub trait Display<B: Backend> {
    fn acquire(&self) -> Result<(B::Target, Box<dyn Image>)>;
    fn close(&self) -> Result<()>;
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
    fn buffer(&self, d: BufferDesc) -> Result<Self::Buffer>;
    fn texture(&self, d: TextureDesc) -> Result<Self::Texture>;
    fn shader(&self, s: &str) -> Result<Self::Shader>;
    fn sampler(&self) -> Result<Self::Sampler>;
    fn pipeline(&self, p: &PipelineDesc<Self>) -> Result<Self::Pipeline>;
    fn bindings(&self, p: &Pipeline<Self>, entries: &[Binding<Self>]) -> Result<Self::Bindings>;
    /// Honor operations in order, including dependencies on earlier submissions.
    fn encode(&self, ops: &[Op<Self>]) -> Result<Self::Commands>;
    /// The plan is resolved at submission, not recording time. Each transition
    /// must be honored at its op boundary by native barriers or implicit tracking.
    /// Transfer destinations are made readable by Barrier. Attachment contents
    /// are discarded at pass start. Present follows the last color write.
    fn submit(&self, c: Self::Commands, plan: &[Dependency]) -> Result<Rc<dyn Fence>>;
    /// Synchronous readback after queue drain.
    fn read(&self, t: &Texture<Self>, dependency: Dependency) -> Result<Vec<u8>>;
}
