use crate::{
    backend::Backend,
    headless::{
        device::{Bindings, Buffer, Pipeline, Texture},
        resource::ResourceId,
    },
};
use std::rc::Rc;

pub struct RenderDesc<'a, B: Backend> {
    pub color: &'a Texture<B>,
    pub depth: Option<&'a Texture<B>>,
    pub clear: [f64; 4],
}

pub enum Attachment<B: Backend> {
    Color(Texture<B>),
    Surface(Rc<B::Target>),
}

pub enum Transfer<B: Backend> {
    Buffer(Buffer<B>),
    Texture(Texture<B>),
}

pub struct Pass<B: Backend> {
    pub color: Attachment<B>,
    pub color_id: ResourceId,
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
