mod desc;
mod handle;

use crate::{
    backend::{Backend, BackendError},
    resource::Resource,
};
pub use desc::{
    Attribute, BufferDesc, BufferUsage, Format, PipelineDesc, Slot, TextureDesc, TextureUsage,
};
pub use handle::{Binding, Bindings, Buffer, Pipeline, Sampler, Shader, Texture};
use std::rc::Rc;
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DeviceError {
    #[error("resource belongs to another device")]
    ForeignDevice,
    #[error("buffer size must be non-zero and 4-byte aligned")]
    InvalidBufferSize,
    #[error("invalid texture extent")]
    InvalidTextureExtent,
    #[error("depth format and usage mismatch")]
    DepthFormatMismatch,
    #[error("shader source is empty")]
    EmptyShader,
    #[error("pipeline color format cannot be Depth32")]
    InvalidPipelineFormat,
    #[error("pipeline attributes cannot be empty")]
    EmptyAttributes,
    #[error("uniform slot min size must be non-zero and 4-byte aligned")]
    InvalidUniformMinSize,
    #[error("binding count does not match pipeline layout")]
    BindingCountMismatch,
    #[error("binding type does not match pipeline layout")]
    BindingTypeMismatch,
    #[error("uniform binding is incompatible with slot")]
    InvalidUniformBinding,
    #[error("texture is not sampleable")]
    TextureNotSampleable,
    #[error(transparent)]
    Backend(#[from] BackendError),
}

// Pure descriptor rules.
fn validate_buffer_desc(desc: BufferDesc) -> Result<(), DeviceError> {
    if desc.size > 0 && desc.size % 4 == 0 {
        Ok(())
    } else {
        Err(DeviceError::InvalidBufferSize)
    }
}

fn validate_texture_desc(desc: TextureDesc) -> Result<(), DeviceError> {
    if desc.width == 0 || desc.height == 0 || desc.width > u32::MAX / 4 - 64 {
        return Err(DeviceError::InvalidTextureExtent);
    }
    if (desc.format == Format::Depth32) != (desc.usage == TextureUsage::Depth) {
        return Err(DeviceError::DepthFormatMismatch);
    }
    Ok(())
}

fn validate_shader_source(source: &str) -> Result<(), DeviceError> {
    if source.trim().is_empty() {
        Err(DeviceError::EmptyShader)
    } else {
        Ok(())
    }
}

fn validate_pipeline_desc<B: Backend>(desc: &PipelineDesc<'_, B>) -> Result<u64, DeviceError> {
    if desc.color == Format::Depth32 {
        return Err(DeviceError::InvalidPipelineFormat);
    }
    if desc.attributes.is_empty() {
        return Err(DeviceError::EmptyAttributes);
    }
    for slot in desc.layout {
        if let Slot::Uniform(size) = slot {
            if *size == 0 || *size % 4 != 0 {
                return Err(DeviceError::InvalidUniformMinSize);
            }
        }
    }
    Ok(desc.attributes.iter().copied().map(Attribute::size).sum())
}

fn validate_bindings<B: Backend>(
    device: &Device<B>,
    pipeline: &Pipeline<B>,
    entries: &[Binding<B>],
) -> Result<(), DeviceError> {
    if entries.len() != pipeline.layout.len() {
        return Err(DeviceError::BindingCountMismatch);
    }
    for (slot, value) in pipeline.layout.iter().zip(entries) {
        match (slot, value) {
            (Slot::Uniform(min_size), Binding::Uniform(buffer)) => {
                if !device.owns(&buffer.inner) {
                    return Err(DeviceError::ForeignDevice);
                }
                if buffer.desc.usage != BufferUsage::Uniform || buffer.desc.size < *min_size {
                    return Err(DeviceError::InvalidUniformBinding);
                }
            }
            (Slot::Texture, Binding::Texture(texture)) => {
                if !device.owns(&texture.inner) {
                    return Err(DeviceError::ForeignDevice);
                }
                if texture.desc.usage != TextureUsage::Sampled {
                    return Err(DeviceError::TextureNotSampleable);
                }
            }
            (Slot::Sampler, Binding::Sampler(sampler)) => {
                if !device.owns(&sampler.inner) {
                    return Err(DeviceError::ForeignDevice);
                }
            }
            _ => return Err(DeviceError::BindingTypeMismatch),
        }
    }
    Ok(())
}

#[derive(Clone)]
pub struct Device<B: Backend> {
    backend: Rc<B>,
    token: Rc<()>,
}

impl<B: Backend> Device<B> {
    pub(crate) fn new(backend: Rc<B>) -> Self {
        Self {
            backend,
            token: Rc::new(()),
        }
    }

    pub(crate) fn backend(&self) -> &B {
        &self.backend
    }

    pub(crate) fn token(&self) -> &Rc<()> {
        &self.token
    }

    pub(crate) fn same_device(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.token, &other.token)
    }

    pub(crate) fn owns(&self, resource: &Resource) -> bool {
        resource.belongs_to(&self.token)
    }

    fn resource<T: 'static>(&self, raw: Rc<T>) -> Resource {
        Resource::new(&self.token, raw)
    }

    pub fn create_buffer(&self, desc: BufferDesc) -> Result<Buffer<B>, DeviceError> {
        validate_buffer_desc(desc)?;
        let raw = Rc::new(self.backend.buffer(desc)?);
        let inner = self.resource(raw.clone());
        Ok(Buffer { raw, inner, desc })
    }

    pub fn create_texture(&self, desc: TextureDesc) -> Result<Texture<B>, DeviceError> {
        validate_texture_desc(desc)?;
        let raw = Rc::new(self.backend.texture(desc)?);
        let inner = self.resource(raw.clone());
        Ok(Texture { raw, inner, desc })
    }

    /// WGSL is the portable input for this version. Entry points are vertex and fragment.
    pub fn create_shader(&self, source: &str) -> Result<Shader<B>, DeviceError> {
        validate_shader_source(source)?;
        let raw = Rc::new(self.backend.shader(source)?);
        let inner = self.resource(raw.clone());
        Ok(Shader { raw, inner })
    }

    pub fn create_sampler(&self) -> Result<Sampler<B>, DeviceError> {
        let raw = Rc::new(self.backend.sampler()?);
        let inner = self.resource(raw.clone());
        Ok(Sampler { raw, inner })
    }

    pub fn create_pipeline(&self, desc: PipelineDesc<'_, B>) -> Result<Pipeline<B>, DeviceError> {
        if !self.owns(&desc.vertex.inner) || !self.owns(&desc.fragment.inner) {
            return Err(DeviceError::ForeignDevice);
        }
        let stride = validate_pipeline_desc(&desc)?;
        let raw = Rc::new(self.backend.pipeline(&desc)?);
        let inner = self.resource(raw.clone());
        Ok(Pipeline {
            raw,
            inner,
            color: desc.color,
            depth: desc.depth_test,
            layout: desc.layout.into(),
            stride,
        })
    }

    pub fn create_bindings(
        &self,
        pipeline: &Pipeline<B>,
        entries: Vec<Binding<B>>,
    ) -> Result<Bindings<B>, DeviceError> {
        if !self.owns(&pipeline.inner) {
            return Err(DeviceError::ForeignDevice);
        }
        validate_bindings(self, pipeline, &entries)?;
        let raw = Rc::new(self.backend.bindings(pipeline, &entries)?);
        let inner = self.resource(raw.clone());
        Ok(Bindings {
            raw,
            inner,
            layout: pipeline.layout.clone(),
            resources: entries.into(),
        })
    }
}
