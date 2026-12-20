use crate::{
    backend::Backend,
    device::{Bindings, Buffer, Format, Pipeline, Texture, TextureUsage},
    resource::Resource,
};
use std::{marker::PhantomData, rc::Rc};

pub struct ColorTarget<'scope, B: Backend> {
    pub(super) resource: Resource,
    pub(super) attachment: Attachment<B>,
    pub(super) format: Format,
    pub(super) size: (u32, u32),
    pub(super) valid_color: bool,
    _scope: PhantomData<&'scope ()>,
}

// Manual Clone avoids adding `B::Texture: Clone` / `B::Target: Clone` bounds.
impl<B: Backend> Clone for ColorTarget<'_, B> {
    fn clone(&self) -> Self {
        let attachment = match &self.attachment {
            Attachment::Color(texture) => Attachment::Color(texture.clone()),
            Attachment::Display(target) => Attachment::Display(target.clone()),
        };
        Self {
            resource: self.resource.clone(),
            attachment,
            format: self.format,
            size: self.size,
            valid_color: self.valid_color,
            _scope: PhantomData,
        }
    }
}

impl<B: Backend> From<&Texture<B>> for ColorTarget<'_, B> {
    fn from(texture: &Texture<B>) -> Self {
        Self {
            resource: texture.inner.clone(),
            attachment: Attachment::Color(texture.clone()),
            format: texture.desc.format,
            size: (texture.desc.width, texture.desc.height),
            valid_color: texture.desc.usage == TextureUsage::Color,
            _scope: PhantomData,
        }
    }
}

impl<B: Backend> ColorTarget<'_, B> {
    pub(crate) fn display(
        resource: Resource,
        native: Rc<B::Target>,
        format: Format,
        size: (u32, u32),
    ) -> Self {
        Self {
            resource,
            attachment: Attachment::Display(native),
            format,
            size,
            valid_color: true,
            _scope: PhantomData,
        }
    }
}

pub struct RenderPass<'scope, B: Backend> {
    pub color: ColorTarget<'scope, B>,
    pub depth: Option<Texture<B>>,
    pub clear: [f64; 4],
    pub draws: Vec<Draw<B>>,
}

pub enum Command<'scope, B: Backend> {
    CopyBuffer {
        src: Buffer<B>,
        offset: u64,
        dst: Buffer<B>,
    },
    CopyToTexture {
        src: Buffer<B>,
        offset: u64,
        dst: Texture<B>,
        pitch: u32,
    },
    Barrier(Buffer<B>),
    Transition(Texture<B>),
    Render(RenderPass<'scope, B>),
}

pub enum Attachment<B: Backend> {
    Color(Texture<B>),
    Display(Rc<B::Target>),
}

pub enum Transfer<B: Backend> {
    Buffer(Buffer<B>),
    Texture(Texture<B>),
}

pub struct Pass<B: Backend> {
    pub color: Attachment<B>,
    pub depth: Option<Texture<B>>,
    pub clear: [f64; 4],
    pub draws: Vec<Draw<B>>,
}

pub enum Draw<B: Backend> {
    Pipeline(Pipeline<B>),
    Resources(Bindings<B>),
    Vertices(Buffer<B>),
    Indices(Buffer<B>),
    Indexed(u32),
}

pub enum Op<B: Backend> {
    Write(Buffer<B>, u64, Vec<u8>),
    Copy(Buffer<B>, u64, Buffer<B>),
    Upload(Buffer<B>, u64, Texture<B>, u32),
    Barrier(Transfer<B>),
    Render(Pass<B>),
}
