//! Synchronous readback validates the request before waiting for the queue.
use super::{AccessError, Queue, TimelineError};
use crate::{
    backend::{Backend, BackendError},
    device::{Format, Texture, TextureUsage},
};
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ReadbackError {
    #[error("texture belongs to another device")]
    ForeignDevice,
    #[error("texture is not a readable RGBA8 color target")]
    NotReadableColorTarget,
    #[error(transparent)]
    Timeline(#[from] TimelineError),
    #[error(transparent)]
    Access(#[from] AccessError),
    #[error(transparent)]
    Backend(#[from] BackendError),
}

impl<B: Backend> Queue<B> {
    pub fn read_rgba(&mut self, texture: &Texture<B>) -> Result<Vec<u8>, ReadbackError> {
        if !self.device().owns(&texture.inner) {
            return Err(ReadbackError::ForeignDevice);
        }
        let readable = texture.desc.usage == TextureUsage::Color
            && matches!(texture.desc.format, Format::Rgba8 | Format::Rgba8Srgb);
        if !readable {
            return Err(ReadbackError::NotReadableColorTarget);
        }
        self.drain()?;
        self.read_pixels(texture)
    }
}
