//! Only this module depends on wgpu.
use crate::{
    backend::{Backend, BackendError, Display, DisplayError, Fence, Image},
    command::{Attachment, Draw, Op},
    device::{
        Attribute, Binding, BufferDesc, BufferUsage, Device as CoreDevice, Format,
        Pipeline as CorePipeline, PipelineDesc, Slot, Texture as CoreTexture, TextureDesc,
        TextureUsage,
    },
    presentation::Presenter,
    queue::{Access, Dependency, Queue as CoreQueue, Retained},
};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use wgpu::{util::DeviceExt, *};

type Surface = wgpu::Surface<'static>;
use wgpu::{
    BindGroup as Bindings, Buffer, CommandBuffer as Commands, RenderPipeline as Pipeline, Sampler,
    ShaderModule as Shader, SubmissionIndex as Index, SurfaceTexture as Frame, Texture,
    TextureView as View,
};

#[derive(Clone)]
pub struct Context {
    device: Rc<Device>,
    queue: Rc<Queue>,
}

fn backend_error(err: impl std::fmt::Display) -> BackendError {
    BackendError::new(err.to_string())
}

fn map_format(format: Format) -> TextureFormat {
    match format {
        Format::Rgba8 => TextureFormat::Rgba8Unorm,
        Format::Rgba8Srgb => TextureFormat::Rgba8UnormSrgb,
        Format::Bgra8 => TextureFormat::Bgra8Unorm,
        Format::Bgra8Srgb => TextureFormat::Bgra8UnormSrgb,
        Format::Depth32 => TextureFormat::Depth32Float,
    }
}

fn view(texture: &Texture) -> View {
    texture.create_view(&Default::default())
}

// --- Display adapter ---

struct Screen(RefCell<Option<Surface>>);

struct Acquired(Frame);

impl Image for Acquired {
    fn present(self: Box<Self>) -> Result<(), DisplayError> {
        self.0.present();
        Ok(())
    }
}

impl Display<Context> for Screen {
    fn acquire(&self) -> Result<(View, Box<dyn Image>), DisplayError> {
        let frame = self
            .0
            .borrow()
            .as_ref()
            .ok_or(DisplayError::Closed)?
            .get_current_texture()
            .map_err(|err| DisplayError::Failed(err.to_string()))?;
        Ok((view(&frame.texture), Box::new(Acquired(frame))))
    }

    fn close(&self) -> Result<(), DisplayError> {
        self.0.borrow_mut().take();
        Ok(())
    }
}

// --- Submission fence ---

struct Work {
    device: Rc<Device>,
    index: Index,
    done: Arc<AtomicBool>,
}

impl Fence for Work {
    fn retire(&self, _: Retained) {
        self.device.poll(Maintain::Wait);
    }

    fn wait(&self) -> Result<(), BackendError> {
        if !self.done.load(Ordering::Acquire) {
            self.device
                .poll(Maintain::WaitForSubmissionIndex(self.index.clone()));
            self.done.store(true, Ordering::Release);
        }
        Ok(())
    }

    fn poll(&self) -> Result<bool, BackendError> {
        self.device.poll(Maintain::Poll);
        Ok(self.done.load(Ordering::Acquire))
    }
}

// --- Adapter & device setup ---

fn connect(
    instance: &Instance,
    surface: Option<&Surface>,
) -> Result<(Adapter, Rc<Context>), BackendError> {
    let adapter = pollster::block_on(instance.request_adapter(&RequestAdapterOptions {
        compatible_surface: surface,
        ..Default::default()
    }))
    .ok_or_else(|| backend_error("no graphics adapter"))?;

    let (device, queue) = pollster::block_on(adapter.request_device(
        &DeviceDescriptor {
            required_limits: Limits::downlevel_defaults(),
            ..Default::default()
        },
        None,
    ))
    .map_err(backend_error)?;

    Ok((
        adapter,
        Rc::new(Context {
            device: Rc::new(device),
            queue: Rc::new(queue),
        }),
    ))
}

impl CoreDevice<Context> {
    pub fn open() -> Result<(Self, CoreQueue<Context>), BackendError> {
        let (_, context) = connect(&Instance::default(), None)?;
        Ok(Self::pair(context))
    }

    pub fn window<
        W: raw_window_handle::HasWindowHandle
            + raw_window_handle::HasDisplayHandle
            + Send
            + Sync
            + 'static,
    >(
        window: Arc<W>,
        width: u32,
        height: u32,
    ) -> Result<(Self, CoreQueue<Context>, Presenter<Context>), BackendError> {
        if width == 0 || height == 0 {
            return Err(backend_error("zero extent"));
        }

        let instance = Instance::default();
        let raw_surface = instance.create_surface(window).map_err(backend_error)?;
        let (adapter, context) = connect(&instance, Some(&raw_surface))?;
        let mut config = raw_surface
            .get_default_config(&adapter, width, height)
            .ok_or_else(|| backend_error("unsupported surface"))?;

        let caps = raw_surface.get_capabilities(&adapter);
        let format = [
            Format::Bgra8Srgb,
            Format::Rgba8Srgb,
            Format::Bgra8,
            Format::Rgba8,
        ]
        .into_iter()
        .find(|candidate| caps.formats.contains(&map_format(*candidate)))
        .ok_or_else(|| backend_error("unsupported format"))?;
        config.format = map_format(format);

        context.checked(|| raw_surface.configure(&context.device, &config))?;
        let (device, queue) = Self::pair(context);
        let presenter = Presenter::new(
            device.clone(),
            Box::new(Screen(RefCell::new(Some(raw_surface)))),
            format,
            (width, height),
        );
        Ok((device, queue, presenter))
    }
}

// --- Native resource & command builders ---

impl Context {
    fn checked<T>(&self, action: impl FnOnce() -> T) -> Result<T, BackendError> {
        self.device.push_error_scope(ErrorFilter::OutOfMemory);
        self.device.push_error_scope(ErrorFilter::Validation);
        let value = action();
        let validation_err = pollster::block_on(self.device.pop_error_scope());
        let oom_err = pollster::block_on(self.device.pop_error_scope());
        match validation_err.or(oom_err) {
            Some(err) => Err(backend_error(err)),
            None => Ok(value),
        }
    }

    fn bind_group_layout(&self, slots: &[Slot]) -> BindGroupLayout {
        let entries: Vec<_> = slots
            .iter()
            .enumerate()
            .map(|(index, slot)| BindGroupLayoutEntry {
                binding: index as u32,
                visibility: ShaderStages::VERTEX_FRAGMENT,
                count: None,
                ty: match slot {
                    Slot::Uniform(min_size) => BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: BufferSize::new(*min_size),
                    },
                    Slot::Texture => BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: true },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    Slot::Sampler => BindingType::Sampler(SamplerBindingType::Filtering),
                },
            })
            .collect();

        self.device
            .create_bind_group_layout(&BindGroupLayoutDescriptor {
                label: None,
                entries: &entries,
            })
    }
}

// --- Backend trait implementation ---

impl Backend for Context {
    type Buffer = Buffer;
    type Texture = Texture;
    type Shader = Shader;
    type Pipeline = Pipeline;
    type Bindings = Bindings;
    type Sampler = Sampler;
    type Commands = Commands;
    type Target = View;

    fn buffer(&self, desc: BufferDesc) -> Result<Buffer, BackendError> {
        self.checked(|| {
            let usage = BufferUsages::COPY_DST
                | match desc.usage {
                    BufferUsage::Staging => BufferUsages::COPY_SRC,
                    BufferUsage::Uniform => BufferUsages::UNIFORM,
                    BufferUsage::Vertex => BufferUsages::VERTEX,
                    BufferUsage::Index => BufferUsages::INDEX,
                };
            self.device.create_buffer(&BufferDescriptor {
                label: None,
                size: desc.size,
                usage,
                mapped_at_creation: false,
            })
        })
    }

    fn texture(&self, desc: TextureDesc) -> Result<Texture, BackendError> {
        self.checked(|| {
            let usage = match desc.usage {
                TextureUsage::Sampled => TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
                TextureUsage::Color => TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
                TextureUsage::Depth => TextureUsages::RENDER_ATTACHMENT,
            };
            self.device.create_texture(&TextureDescriptor {
                label: None,
                size: Extent3d {
                    width: desc.width,
                    height: desc.height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format: map_format(desc.format),
                usage,
                view_formats: &[],
            })
        })
    }

    fn shader(&self, source: &str) -> Result<Shader, BackendError> {
        self.checked(|| {
            self.device.create_shader_module(ShaderModuleDescriptor {
                label: None,
                source: ShaderSource::Wgsl(source.into()),
            })
        })
    }

    fn sampler(&self) -> Result<Sampler, BackendError> {
        self.checked(|| {
            self.device.create_sampler(&SamplerDescriptor {
                mag_filter: FilterMode::Nearest,
                min_filter: FilterMode::Nearest,
                ..Default::default()
            })
        })
    }

    fn bindings(
        &self,
        pipeline: &CorePipeline<Self>,
        bindings: &[Binding<Self>],
    ) -> Result<Bindings, BackendError> {
        self.checked(|| {
            let views: Vec<_> = bindings
                .iter()
                .filter_map(|binding| match binding {
                    Binding::Texture(texture) => Some(view(texture.native(self))),
                    _ => None,
                })
                .collect();
            let mut texture_views = views.iter();
            let entries: Vec<_> = bindings
                .iter()
                .enumerate()
                .map(|(index, binding)| BindGroupEntry {
                    binding: index as u32,
                    resource: match binding {
                        Binding::Uniform(buffer) => buffer.native(self).as_entire_binding(),
                        Binding::Texture(_) => BindingResource::TextureView(
                            texture_views.next().expect("matching texture view"),
                        ),
                        Binding::Sampler(sampler) => BindingResource::Sampler(sampler.native(self)),
                    },
                })
                .collect();
            self.device.create_bind_group(&BindGroupDescriptor {
                label: None,
                layout: &self.bind_group_layout(&pipeline.layout),
                entries: &entries,
            })
        })
    }

    fn pipeline(&self, desc: &PipelineDesc<Self>) -> Result<Pipeline, BackendError> {
        self.checked(|| {
            let mut stride = 0;
            let attributes: Vec<_> = desc
                .attributes
                .iter()
                .enumerate()
                .map(|(index, attr)| {
                    let format = match attr {
                        Attribute::Float => VertexFormat::Float32,
                        Attribute::Float2 => VertexFormat::Float32x2,
                        Attribute::Float3 => VertexFormat::Float32x3,
                        Attribute::Float4 => VertexFormat::Float32x4,
                    };
                    let offset = stride;
                    stride += format.size();
                    VertexAttribute {
                        format,
                        offset,
                        shader_location: index as u32,
                    }
                })
                .collect();

            let group_layout = self.bind_group_layout(desc.layout);
            let group_layouts = if desc.layout.is_empty() {
                vec![]
            } else {
                vec![&group_layout]
            };
            let pipeline_layout = self
                .device
                .create_pipeline_layout(&PipelineLayoutDescriptor {
                    label: None,
                    bind_group_layouts: &group_layouts,
                    push_constant_ranges: &[],
                });

            self.device
                .create_render_pipeline(&RenderPipelineDescriptor {
                    label: None,
                    layout: Some(&pipeline_layout),
                    vertex: VertexState {
                        module: desc.vertex.native(self),
                        entry_point: "vertex",
                        buffers: &[VertexBufferLayout {
                            array_stride: stride,
                            step_mode: VertexStepMode::Vertex,
                            attributes: &attributes,
                        }],
                    },
                    primitive: Default::default(),
                    depth_stencil: desc.depth_test.then_some(DepthStencilState {
                        format: TextureFormat::Depth32Float,
                        depth_write_enabled: true,
                        depth_compare: CompareFunction::Less,
                        stencil: Default::default(),
                        bias: Default::default(),
                    }),
                    multisample: Default::default(),
                    fragment: Some(FragmentState {
                        module: desc.fragment.native(self),
                        entry_point: "fragment",
                        targets: &[Some(map_format(desc.color).into())],
                    }),
                    multiview: None,
                })
        })
    }

    fn encode(&self, ops: &[Op<Self>]) -> Result<Commands, BackendError> {
        self.checked(|| {
            let mut encoder = self.device.create_command_encoder(&Default::default());

            for op in ops {
                match op {
                    Op::Write(buffer, offset, data) => {
                        let staging = self.device.create_buffer_init(&util::BufferInitDescriptor {
                            label: None,
                            contents: data,
                            usage: BufferUsages::COPY_SRC,
                        });
                        encoder.copy_buffer_to_buffer(
                            &staging,
                            0,
                            buffer.native(self),
                            *offset,
                            data.len() as u64,
                        );
                    }
                    Op::Copy(src, offset, dst) => encoder.copy_buffer_to_buffer(
                        src.native(self),
                        *offset,
                        dst.native(self),
                        0,
                        dst.desc.size,
                    ),
                    Op::Upload(src, offset, dst, pitch) => {
                        let tex = dst.native(self);
                        let aligned = *pitch % COPY_BYTES_PER_ROW_ALIGNMENT == 0;
                        let rows = if aligned { 1 } else { dst.desc.height };

                        for row in 0..rows {
                            let mut copy = tex.as_image_copy();
                            copy.origin.y = row;
                            let mut extent = tex.size();
                            if !aligned {
                                extent.height = 1;
                            }
                            encoder.copy_buffer_to_texture(
                                ImageCopyBuffer {
                                    buffer: src.native(self),
                                    layout: ImageDataLayout {
                                        offset: *offset + u64::from(row) * u64::from(*pitch),
                                        bytes_per_row: aligned.then_some(*pitch),
                                        rows_per_image: None,
                                    },
                                },
                                copy,
                                extent,
                            );
                        }
                    }
                    // Core validated the transition. wgpu inserts native barriers at the next
                    // matching use; no separate hardware command is exposed by this API.
                    Op::Barrier(_) => {}
                    Op::Render(pass_desc) => {
                        let owned_color;
                        let color_view = match &pass_desc.color {
                            Attachment::Color(texture) => {
                                owned_color = view(texture.native(self));
                                &owned_color
                            }
                            Attachment::Display(display_view) => display_view.as_ref(),
                        };
                        let depth_view = pass_desc
                            .depth
                            .as_ref()
                            .map(|depth| view(depth.native(self)));
                        let [r, g, b, a] = pass_desc.clear;

                        let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                            label: None,
                            color_attachments: &[Some(RenderPassColorAttachment {
                                view: color_view,
                                resolve_target: None,
                                ops: Operations {
                                    load: LoadOp::Clear(Color { r, g, b, a }),
                                    store: StoreOp::Store,
                                },
                            })],
                            depth_stencil_attachment: depth_view.as_ref().map(|view| {
                                RenderPassDepthStencilAttachment {
                                    view,
                                    depth_ops: Some(Operations {
                                        load: LoadOp::Clear(1.),
                                        store: StoreOp::Discard,
                                    }),
                                    stencil_ops: None,
                                }
                            }),
                            timestamp_writes: None,
                            occlusion_query_set: None,
                        });

                        for draw in &pass_desc.draws {
                            match draw {
                                Draw::Pipeline(pipeline) => {
                                    pass.set_pipeline(pipeline.native(self))
                                }
                                Draw::Resources(bindings) => {
                                    pass.set_bind_group(0, bindings.native(self), &[])
                                }
                                Draw::Vertices(vertices) => {
                                    pass.set_vertex_buffer(0, vertices.native(self).slice(..))
                                }
                                Draw::Indices(indices) => pass.set_index_buffer(
                                    indices.native(self).slice(..),
                                    IndexFormat::Uint16,
                                ),
                                Draw::Indexed(count) => pass.draw_indexed(0..*count, 0, 0..1),
                            }
                        }
                    }
                }
            }

            encoder.finish()
        })
    }

    fn submit(
        &self,
        commands: Commands,
        dependencies: &[Dependency],
    ) -> Result<Rc<dyn Fence>, BackendError> {
        // wgpu tracks transitions on actual operations and resolves cross-submit state.
        if dependencies
            .iter()
            .any(|dep| dep.to == Access::Presented && dep.from != Access::Written)
        {
            return Err(backend_error("invalid present transition"));
        }

        let index = self.checked(|| self.queue.submit([commands]))?;
        let done = Arc::new(AtomicBool::new(false));
        let flag = done.clone();
        self.queue
            .on_submitted_work_done(move || flag.store(true, Ordering::Release));

        Ok(Rc::new(Work {
            device: self.device.clone(),
            index,
            done,
        }))
    }

    fn read(&self, texture: &CoreTexture<Self>, dep: Dependency) -> Result<Vec<u8>, BackendError> {
        if dep.id != texture.id() || dep.to != Access::Read {
            return Err(backend_error("invalid readback"));
        }
        if !matches!(texture.desc.format, Format::Rgba8 | Format::Rgba8Srgb) {
            return Err(backend_error("expected RGBA8"));
        }
        self.checked(|| {
            let row_bytes = texture.desc.width * 4;
            let pitch = row_bytes.div_ceil(256) * 256;
            let readback = self.device.create_buffer(&BufferDescriptor {
                label: None,
                size: pitch as u64 * texture.desc.height as u64,
                usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });

            let mut encoder = self.device.create_command_encoder(&Default::default());
            encoder.copy_texture_to_buffer(
                texture.native(self).as_image_copy(),
                ImageCopyBuffer {
                    buffer: &readback,
                    layout: ImageDataLayout {
                        offset: 0,
                        bytes_per_row: Some(pitch),
                        rows_per_image: None,
                    },
                },
                texture.native(self).size(),
            );
            self.queue.submit([encoder.finish()]);

            let slice = readback.slice(..);
            let (tx, rx) = std::sync::mpsc::channel();
            slice.map_async(MapMode::Read, move |result| {
                let _ = tx.send(result);
            });
            self.device.poll(Maintain::Wait);
            rx.recv().map_err(backend_error)?.map_err(backend_error)?;

            let pixels = slice
                .get_mapped_range()
                .chunks_exact(pitch as usize)
                .flat_map(|row| row[..row_bytes as usize].iter().copied())
                .collect();
            readback.unmap();
            Ok(pixels)
        })?
    }
}
