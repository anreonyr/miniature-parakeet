//! Joint transition: Queue(Timeline) × Texture(Access).
use crate::{
    backend::{Backend, BackendError},
    headless::{
        device::{Format, Texture, TextureUsage},
        queue::{Queue, TimelineError},
        resource::{Action, StateError},
    },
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
    State(#[from] StateError),
    #[error(transparent)]
    Backend(#[from] BackendError),
}

pub fn read_rgba<B: Backend>(
    queue: &mut Queue<B>,
    texture: &Texture<B>,
) -> Result<Vec<u8>, ReadbackError> {
    if !queue.device().owns(&texture.inner) {
        return Err(ReadbackError::ForeignDevice);
    }
    let readable = texture.desc.usage == TextureUsage::Color
        && matches!(texture.desc.format, Format::Rgba8 | Format::Rgba8Srgb);
    if !readable {
        return Err(ReadbackError::NotReadableColorTarget);
    }
    queue.drain()?;
    let (dependency, update) = texture.inner.transition(0, Action::Read)?;
    let pixels = queue.device().backend().read(texture, dependency)?;
    update.commit();
    Ok(pixels)
}
