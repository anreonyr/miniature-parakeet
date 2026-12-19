use super::desc::{BufferDesc, Format, Slot, TextureDesc};
use crate::{
    backend::Backend,
    resource::{Resource, ResourceId},
};
use std::rc::Rc;

pub struct Buffer<B: Backend> {
    raw: Rc<B::Buffer>,
    pub(crate) inner: Resource,
    pub(crate) desc: BufferDesc,
}

pub struct Texture<B: Backend> {
    raw: Rc<B::Texture>,
    pub(crate) inner: Resource,
    pub(crate) desc: TextureDesc,
}

pub struct Shader<B: Backend> {
    raw: Rc<B::Shader>,
    pub(crate) inner: Resource,
}

pub struct Sampler<B: Backend> {
    raw: Rc<B::Sampler>,
    pub(crate) inner: Resource,
}

pub struct Pipeline<B: Backend> {
    raw: Rc<B::Pipeline>,
    pub(crate) inner: Resource,
    pub(crate) color: Format,
    pub(crate) depth: bool,
    pub(crate) layout: Rc<[Slot]>,
    pub(crate) stride: u64,
}

#[derive(Clone)]
pub enum Binding<B: Backend> {
    Uniform(Buffer<B>),
    Texture(Texture<B>),
    Sampler(Sampler<B>),
}

pub struct Bindings<B: Backend> {
    raw: Rc<B::Bindings>,
    pub(crate) inner: Resource,
    pub(crate) layout: Rc<[Slot]>,
    pub(crate) resources: Rc<[Binding<B>]>,
}

impl<B: Backend> Buffer<B> {
    pub(super) fn new(raw: Rc<B::Buffer>, inner: Resource, desc: BufferDesc) -> Self {
        Self { raw, inner, desc }
    }

    pub fn native(&self, _driver: &B) -> &B::Buffer {
        &self.raw
    }

    pub fn desc(&self) -> BufferDesc {
        self.desc
    }

    pub fn id(&self) -> ResourceId {
        self.inner.id()
    }

    #[cfg(test)]
    pub(crate) fn raw_weak(&self) -> std::rc::Weak<B::Buffer> {
        Rc::downgrade(&self.raw)
    }
}

impl<B: Backend> Texture<B> {
    pub(super) fn new(raw: Rc<B::Texture>, inner: Resource, desc: TextureDesc) -> Self {
        Self { raw, inner, desc }
    }

    pub fn native(&self, _driver: &B) -> &B::Texture {
        &self.raw
    }

    pub fn desc(&self) -> TextureDesc {
        self.desc
    }

    pub fn id(&self) -> ResourceId {
        self.inner.id()
    }

    #[cfg(test)]
    pub(crate) fn raw_weak(&self) -> std::rc::Weak<B::Texture> {
        Rc::downgrade(&self.raw)
    }
}

impl<B: Backend> Shader<B> {
    pub(super) fn new(raw: Rc<B::Shader>, inner: Resource) -> Self {
        Self { raw, inner }
    }

    pub fn native(&self, _driver: &B) -> &B::Shader {
        &self.raw
    }
}

impl<B: Backend> Sampler<B> {
    pub(super) fn new(raw: Rc<B::Sampler>, inner: Resource) -> Self {
        Self { raw, inner }
    }

    pub fn native(&self, _driver: &B) -> &B::Sampler {
        &self.raw
    }
}

impl<B: Backend> Pipeline<B> {
    pub(super) fn new(
        raw: Rc<B::Pipeline>,
        inner: Resource,
        color: Format,
        depth: bool,
        layout: Rc<[Slot]>,
        stride: u64,
    ) -> Self {
        Self {
            raw,
            inner,
            color,
            depth,
            layout,
            stride,
        }
    }

    pub fn native(&self, _driver: &B) -> &B::Pipeline {
        &self.raw
    }

    pub fn layout(&self) -> &[Slot] {
        &self.layout
    }
}

impl<B: Backend> Bindings<B> {
    pub(super) fn new(
        raw: Rc<B::Bindings>,
        inner: Resource,
        layout: Rc<[Slot]>,
        resources: Rc<[Binding<B>]>,
    ) -> Self {
        Self {
            raw,
            inner,
            layout,
            resources,
        }
    }

    pub fn native(&self, _driver: &B) -> &B::Bindings {
        &self.raw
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
        Self {
            raw: self.raw.clone(),
            inner: self.inner.clone(),
        }
    }
}
