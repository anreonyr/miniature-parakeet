use super::handle::Shader;
use crate::backend::Backend;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Rgba8,
    Rgba8Srgb,
    Bgra8,
    Bgra8Srgb,
    Depth32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BufferUsage {
    Staging,
    Vertex,
    Index,
    Uniform,
}

#[derive(Clone, Copy)]
pub struct BufferDesc {
    pub size: u64,
    pub usage: BufferUsage,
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

impl Attribute {
    pub(super) fn size(self) -> u64 {
        match self {
            Self::Float => 4,
            Self::Float2 => 8,
            Self::Float3 => 12,
            Self::Float4 => 16,
        }
    }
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
