#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]
pub mod backend;
mod command;
mod queue;
mod resource;
pub use resource::ResourceId;
use resource::{Resource, Resources};
mod surface;
#[cfg(test)]
mod tests;
pub mod validation;
#[cfg(feature = "wgpu-backend")]
pub mod webgpu;
use backend::*;
pub use command::*;
pub use queue::*;
use std::rc::Rc;
pub use surface::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Invalid(&'static str),
    ForeignDevice,
    Busy,
    Closed,
    Backend(String),
    Presentation(String),
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for Error {}
pub type Result<T> = std::result::Result<T, Error>;
fn require(ok: bool, msg: &'static str) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(Error::Invalid(msg))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Rgba8,
    Rgba8Srgb,
    Bgra8,
    Bgra8Srgb,
    Depth32,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Usage {
    Staging,
    Vertex,
    Index,
    Uniform,
}

#[derive(Clone, Copy)]
pub struct BufferDesc {
    pub size: u64,
    pub usage: Usage,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextureUsage {
    Sampled,
    Color,
    Depth,
}
#[derive(Clone, Copy)]
pub struct TextureDesc {
    pub width: u32,
    pub height: u32,
    pub format: Format,
    pub usage: TextureUsage,
}
#[derive(Clone, Copy)]
pub enum Attribute {
    Float,
    Float2,
    Float3,
    Float4,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Uniform(u64),
    Texture,
    Sampler,
}
pub struct PipelineDesc<'a, B: Backend> {
    pub vertex: &'a Shader<B>,
    pub fragment: &'a Shader<B>,
    pub attributes: &'a [Attribute],
    pub color: Format,
    pub depth_test: bool,
    pub layout: &'a [Slot],
}
#[derive(Clone)]
pub struct Device<B: Backend>(Rc<B>, Rc<()>);
trait Keep {}
impl<T: 'static> Keep for T {}
pub struct Buffer<B: Backend> {
    raw: Rc<B::Buffer>,
    inner: Resource,
    desc: BufferDesc,
}
pub struct Texture<B: Backend> {
    raw: Rc<B::Texture>,
    inner: Resource,
    desc: TextureDesc,
}
pub struct Shader<B: Backend>(pub(crate) Rc<B::Shader>, Resource);
pub struct Sampler<B: Backend>(pub(crate) Rc<B::Sampler>, Resource);
pub struct Pipeline<B: Backend> {
    raw: Rc<B::Pipeline>,
    inner: Resource,
    color: Format,
    depth: bool,
    layout: Rc<[Slot]>,
    stride: u64,
}
#[derive(Clone)]
pub enum Binding<B: Backend> {
    Uniform(Buffer<B>),
    Texture(Texture<B>),
    Sampler(Sampler<B>),
}
pub struct Bindings<B: Backend> {
    raw: Rc<B::Bindings>,
    inner: Resource,
    layout: Rc<[Slot]>,
    resources: Rc<[Binding<B>]>,
}
impl<B: Backend> Device<B> {
    fn check(&self, other: &Self) -> Result<()> {
        if Rc::ptr_eq(&self.1, &other.1) {
            Ok(())
        } else {
            Err(Error::ForeignDevice)
        }
    }
    fn resource<T: 'static>(&self, raw: Rc<T>) -> Resource {
        Resource::create(&self.1, raw)
    }
    pub fn pair(b: Rc<B>) -> (Self, Queue<B>) {
        let d = Self(b, Rc::new(()));
        let q = Queue::new(d.clone());
        (d, q)
    }
    pub fn create_buffer(&self, d: BufferDesc) -> Result<Buffer<B>> {
        require(
            d.size > 0 && d.size % 4 == 0,
            "buffer size must be a positive multiple of four",
        )?;
        let raw = Rc::new(self.0.buffer(d)?);
        Ok(Buffer {
            inner: self.resource(raw.clone()),
            raw,
            desc: d,
        })
    }
    pub fn create_texture(&self, d: TextureDesc) -> Result<Texture<B>> {
        require(
            d.width > 0 && d.height > 0 && d.width <= u32::MAX / 4 - 64,
            "invalid extent",
        )?;
        require(
            (d.format == Format::Depth32) == (d.usage == TextureUsage::Depth),
            "depth format/usage mismatch",
        )?;
        let raw = Rc::new(self.0.texture(d)?);
        Ok(Texture {
            inner: self.resource(raw.clone()),
            raw,
            desc: d,
        })
    }
    /// WGSL is the portable input for this version. Entry points are vertex and fragment.
    pub fn create_shader(&self, source: &str) -> Result<Shader<B>> {
        require(!source.trim().is_empty(), "empty shader")?;
        let raw = Rc::new(self.0.shader(source)?);
        Ok(Shader(raw.clone(), self.resource(raw)))
    }
    pub fn create_sampler(&self) -> Result<Sampler<B>> {
        let raw = Rc::new(self.0.sampler()?);
        Ok(Sampler(raw.clone(), self.resource(raw)))
    }
    pub fn create_pipeline(&self, d: PipelineDesc<'_, B>) -> Result<Pipeline<B>> {
        d.vertex.1.check(self)?;
        d.fragment.1.check(self)?;
        require(
            d.color != Format::Depth32 && !d.attributes.is_empty(),
            "pipeline format or attributes",
        )?;
        for s in d.layout {
            if let Slot::Uniform(n) = s {
                require(*n > 0 && n % 4 == 0, "uniform minimum size")?
            }
        }
        let stride = d
            .attributes
            .iter()
            .map(|a| match a {
                Attribute::Float => 4u64,
                Attribute::Float2 => 8,
                Attribute::Float3 => 12,
                Attribute::Float4 => 16,
            })
            .sum();
        let raw = Rc::new(self.0.pipeline(&d)?);
        Ok(Pipeline {
            inner: self.resource(raw.clone()),
            raw,
            color: d.color,
            depth: d.depth_test,
            layout: d.layout.into(),
            stride,
        })
    }
    pub fn create_bindings(&self, p: &Pipeline<B>, b: Vec<Binding<B>>) -> Result<Bindings<B>> {
        p.inner.check(self)?;
        require(b.len() == p.layout.len(), "binding count")?;
        for (s, v) in p.layout.iter().zip(&b) {
            match (s, v) {
                (Slot::Uniform(n), Binding::Uniform(x)) => {
                    x.inner.check(self)?;
                    require(
                        x.desc.usage == Usage::Uniform && x.desc.size >= *n,
                        "uniform kind or size",
                    )?
                }
                (Slot::Texture, Binding::Texture(x)) => {
                    x.inner.check(self)?;
                    require(x.desc.usage == TextureUsage::Sampled, "not sampleable")?
                }
                (Slot::Sampler, Binding::Sampler(x)) => x.1.check(self)?,
                _ => return Err(Error::Invalid("binding type")),
            }
        }
        let raw = Rc::new(self.0.bindings(p, &b)?);
        Ok(Bindings {
            inner: self.resource(raw.clone()),
            raw,
            layout: p.layout.clone(),
            resources: b.into(),
        })
    }
    pub fn encoder(&self) -> CommandEncoder<B> {
        CommandEncoder::new(self.clone())
    }
}

impl<B: Backend> Buffer<B> {
    pub fn native(&self, _driver: &B) -> &B::Buffer {
        &self.raw
    }
}

impl<B: Backend> Texture<B> {
    pub fn native(&self, _driver: &B) -> &B::Texture {
        &self.raw
    }
}

impl<B: Backend> Pipeline<B> {
    pub fn native(&self, _driver: &B) -> &B::Pipeline {
        &self.raw
    }
}

impl<B: Backend> Bindings<B> {
    pub fn native(&self, _driver: &B) -> &B::Bindings {
        &self.raw
    }
}

impl<B: Backend> Shader<B> {
    pub fn native(&self, _driver: &B) -> &B::Shader {
        &self.0
    }
}

impl<B: Backend> Sampler<B> {
    pub fn native(&self, _driver: &B) -> &B::Sampler {
        &self.0
    }
}

impl<B: Backend> Clone for Buffer<B> {
    fn clone(&self) -> Self {
        Self {
            raw: self.raw.clone(),
            inner: self.inner.clone(),
            desc: self.desc,
        }
    }
}

impl<B: Backend> Clone for Texture<B> {
    fn clone(&self) -> Self {
        Self {
            raw: self.raw.clone(),
            inner: self.inner.clone(),
            desc: self.desc,
        }
    }
}

impl<B: Backend> Clone for Pipeline<B> {
    fn clone(&self) -> Self {
        Self {
            raw: self.raw.clone(),
            inner: self.inner.clone(),
            color: self.color,
            depth: self.depth,
            layout: self.layout.clone(),
            stride: self.stride,
        }
    }
}

impl<B: Backend> Clone for Bindings<B> {
    fn clone(&self) -> Self {
        Self {
            raw: self.raw.clone(),
            inner: self.inner.clone(),
            layout: self.layout.clone(),
            resources: self.resources.clone(),
        }
    }
}

impl<B: Backend> Clone for Sampler<B> {
    fn clone(&self) -> Self {
        Self(self.0.clone(), self.1.clone())
    }
}
impl<B: Backend> Buffer<B> {
    pub fn desc(&self) -> BufferDesc {
        self.desc
    }
    pub fn id(&self) -> ResourceId {
        self.inner.id()
    }
}
impl<B: Backend> Texture<B> {
    pub fn desc(&self) -> TextureDesc {
        self.desc
    }
    pub fn id(&self) -> ResourceId {
        self.inner.id()
    }
}
impl<B: Backend> Pipeline<B> {
    pub fn layout(&self) -> &[Slot] {
        &self.layout
    }
}
