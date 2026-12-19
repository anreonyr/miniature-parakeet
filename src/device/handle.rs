use super::desc::{BufferDesc, Format, Slot, TextureDesc};
use crate::{
    backend::Backend,
    resource::{Resource, ResourceId},
};
use std::rc::Rc;

// Avoids `#[derive(Clone)]`'s implicit `B::AssocType: Clone` bounds.
macro_rules! impl_handle_clone {
    ($($name:ident { $($field:ident),+ }),+ $(,)?) => {
        $(
            impl<B: Backend> Clone for $name<B> {
                fn clone(&self) -> Self {
                    Self { $($field: self.$field.clone()),+ }
                }
            }
        )+
    };
}

pub struct Buffer<B: Backend> {
    pub(super) raw: Rc<B::Buffer>,
    pub(crate) inner: Resource,
    pub(crate) desc: BufferDesc,
}

pub struct Texture<B: Backend> {
    pub(super) raw: Rc<B::Texture>,
    pub(crate) inner: Resource,
    pub(crate) desc: TextureDesc,
}

pub struct Shader<B: Backend> {
    pub(super) raw: Rc<B::Shader>,
    pub(crate) inner: Resource,
}

pub struct Sampler<B: Backend> {
    pub(super) raw: Rc<B::Sampler>,
    pub(crate) inner: Resource,
}

pub struct Pipeline<B: Backend> {
    pub(super) raw: Rc<B::Pipeline>,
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

impl<B: Backend> Binding<B> {
    pub(crate) fn resource(&self) -> &Resource {
        match self {
            Self::Uniform(buffer) => &buffer.inner,
            Self::Texture(texture) => &texture.inner,
            Self::Sampler(sampler) => &sampler.inner,
        }
    }

    pub(crate) fn read_resource(&self) -> Option<&Resource> {
        match self {
            Self::Uniform(buffer) => Some(&buffer.inner),
            Self::Texture(texture) => Some(&texture.inner),
            Self::Sampler(_) => None,
        }
    }
}

pub struct Bindings<B: Backend> {
    pub(super) raw: Rc<B::Bindings>,
    pub(crate) inner: Resource,
    pub(crate) layout: Rc<[Slot]>,
    pub(crate) resources: Rc<[Binding<B>]>,
}

impl_handle_clone! {
    Buffer { raw, inner, desc },
    Texture { raw, inner, desc },
    Sampler { raw, inner },
    Pipeline { raw, inner, color, depth, layout, stride },
    Bindings { raw, inner, layout, resources },
}

impl<B: Backend> Buffer<B> {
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
    pub fn native(&self, _driver: &B) -> &B::Shader {
        &self.raw
    }
}

impl<B: Backend> Sampler<B> {
    pub fn native(&self, _driver: &B) -> &B::Sampler {
        &self.raw
    }
}

impl<B: Backend> Pipeline<B> {
    pub fn native(&self, _driver: &B) -> &B::Pipeline {
        &self.raw
    }

    pub fn layout(&self) -> &[Slot] {
        &self.layout
    }
}

impl<B: Backend> Bindings<B> {
    pub fn native(&self, _driver: &B) -> &B::Bindings {
        &self.raw
    }
}
