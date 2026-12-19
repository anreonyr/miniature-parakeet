//! Only this module depends on wgpu.
use crate::{
    backend::{Backend, BackendError, Display, DisplayError, Fence, Image},
    command::{Attachment, Draw, Op},
    device::{
        Attribute, Binding, BufferDesc, Format, PipelineDesc, Slot, TextureDesc, TextureUsage,
        Usage,
    },
    queue::Retained,
    resource::{Access, Dependency},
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
pub(crate) type Surface = wgpu::Surface<'static>;
pub(crate) use wgpu::{
    BindGroup as Bindings, Buffer, CommandBuffer as Commands, RenderPipeline as Pipeline, Sampler,
    ShaderModule as Shader, SubmissionIndex as Index, SurfaceTexture as Frame, Texture,
    TextureView as View,
};
#[derive(Clone)]
pub struct Context {
    d: Rc<Device>,
    q: Rc<Queue>,
}

fn err(e: impl std::fmt::Display) -> BackendError {
    BackendError::new(e.to_string())
}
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
        let f = self
            .0
            .borrow()
            .as_ref()
            .ok_or(DisplayError::Closed)?
            .get_current_texture()
            .map_err(|e| DisplayError::Failed(e.to_string()))?;
        Ok((view(&f.texture), Box::new(Acquired(f))))
    }
    fn close(&self) -> Result<(), DisplayError> {
        self.0.borrow_mut().take();
        Ok(())
    }
}
struct Work {
    d: Rc<Device>,
    index: Index,
    done: Arc<AtomicBool>,
}
impl Fence for Work {
    fn retire(&self, _: Retained) {
        self.d.poll(Maintain::Wait);
    }
    fn wait(&self) -> Result<(), BackendError> {
        if !self.done.load(Ordering::Acquire) {
            self.d
                .poll(Maintain::WaitForSubmissionIndex(self.index.clone()));
            self.done.store(true, Ordering::Release)
        }
        Ok(())
    }
    fn poll(&self) -> Result<bool, BackendError> {
        self.d.poll(Maintain::Poll);
        Ok(self.done.load(Ordering::Acquire))
    }
}
fn format(f: Format) -> TextureFormat {
    match f {
        Format::Rgba8 => TextureFormat::Rgba8Unorm,
        Format::Rgba8Srgb => TextureFormat::Rgba8UnormSrgb,
        Format::Bgra8 => TextureFormat::Bgra8Unorm,
        Format::Bgra8Srgb => TextureFormat::Bgra8UnormSrgb,
        Format::Depth32 => TextureFormat::Depth32Float,
    }
}
fn connect(i: &Instance, s: Option<&Surface>) -> Result<(Adapter, Rc<Context>), BackendError> {
    let a = pollster::block_on(i.request_adapter(&RequestAdapterOptions {
        compatible_surface: s,
        ..Default::default()
    }))
    .ok_or_else(|| err("no graphics adapter"))?;
    let (d, q) = pollster::block_on(a.request_device(
        &DeviceDescriptor {
            required_limits: Limits::downlevel_defaults(),
            ..Default::default()
        },
        None,
    ))
    .map_err(err)?;
    Ok((
        a,
        Rc::new(Context {
            d: Rc::new(d),
            q: Rc::new(q),
        }),
    ))
}

impl crate::device::Device<Context> {
    pub fn open() -> Result<(Self, crate::queue::Queue<Context>), BackendError> {
        Ok(Self::pair(connect(&Instance::default(), None)?.1))
    }
    pub fn window<
        W: raw_window_handle::HasWindowHandle
            + raw_window_handle::HasDisplayHandle
            + Send
            + Sync
            + 'static,
    >(
        w: Arc<W>,
        width: u32,
        height: u32,
    ) -> Result<
        (
            Self,
            crate::queue::Queue<Context>,
            crate::surface::Surface<Context>,
        ),
        BackendError,
    > {
        if width == 0 || height == 0 {
            return Err(err("zero extent"));
        }
        let i = Instance::default();
        let raw = i.create_surface(w).map_err(err)?;
        let (a, c) = connect(&i, Some(&raw))?;
        let mut config = raw
            .get_default_config(&a, width, height)
            .ok_or_else(|| err("unsupported surface"))?;
        let caps = raw.get_capabilities(&a);
        let f = [
            Format::Bgra8Srgb,
            Format::Rgba8Srgb,
            Format::Bgra8,
            Format::Rgba8,
        ]
        .into_iter()
        .find(|f| caps.formats.contains(&format(*f)))
        .ok_or_else(|| err("unsupported format"))?;
        config.format = format(f);

        c.checked(|| raw.configure(&c.d, &config))?;
        let (d, q) = Self::pair(c);
        let s = crate::surface::Surface::new(
            d.clone(),
            Box::new(Screen(RefCell::new(Some(raw)))),
            f,
            (width, height),
        );
        Ok((d, q, s))
    }
}
pub(crate) fn view(t: &Texture) -> View {
    t.create_view(&Default::default())
}

impl Context {
    fn checked<T>(&self, f: impl FnOnce() -> T) -> Result<T, BackendError> {
        self.d.push_error_scope(ErrorFilter::OutOfMemory);
        self.d.push_error_scope(ErrorFilter::Validation);
        let v = f();
        let a = pollster::block_on(self.d.pop_error_scope());
        let b = pollster::block_on(self.d.pop_error_scope());
        match a.or(b) {
            Some(e) => Err(err(e)),
            None => Ok(v),
        }
    }
    fn layout(&self, slots: &[Slot]) -> BindGroupLayout {
        let entries: Vec<_> = slots
            .iter()
            .enumerate()
            .map(|(i, s)| BindGroupLayoutEntry {
                binding: i as u32,
                visibility: ShaderStages::VERTEX_FRAGMENT,
                count: None,
                ty: match s {
                    Slot::Uniform(n) => BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: BufferSize::new(*n),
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
        self.d.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: None,
            entries: &entries,
        })
    }
    fn buffer(&self, b: BufferDesc) -> Buffer {
        let usage = BufferUsages::COPY_DST
            | match b.usage {
                Usage::Staging => BufferUsages::COPY_SRC,
                Usage::Uniform => BufferUsages::UNIFORM,
                Usage::Vertex => BufferUsages::VERTEX,
                Usage::Index => BufferUsages::INDEX,
            };
        self.d.create_buffer(&BufferDescriptor {
            label: None,
            size: b.size,
            usage,
            mapped_at_creation: false,
        })
    }
    fn texture(&self, t: TextureDesc) -> Texture {
        let usage = match t.usage {
            TextureUsage::Sampled => TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            TextureUsage::Color => TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
            TextureUsage::Depth => TextureUsages::RENDER_ATTACHMENT,
        };
        self.d.create_texture(&TextureDescriptor {
            label: None,
            size: Extent3d {
                width: t.width,
                height: t.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: format(t.format),
            usage,
            view_formats: &[],
        })
    }
    fn shader(&self, s: &str) -> Shader {
        self.d.create_shader_module(ShaderModuleDescriptor {
            label: None,
            source: ShaderSource::Wgsl(s.into()),
        })
    }
    fn sampler(&self) -> Sampler {
        self.d.create_sampler(&SamplerDescriptor {
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            ..Default::default()
        })
    }
    fn pipeline(&self, p: &PipelineDesc<Self>) -> Pipeline {
        let mut stride = 0;
        let attrs: Vec<_> = p
            .attributes
            .iter()
            .enumerate()
            .map(|(i, a)| {
                let format = match a {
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
                    shader_location: i as u32,
                }
            })
            .collect();

        let group = self.layout(p.layout);
        let groups = if p.layout.is_empty() {
            vec![]
        } else {
            vec![&group]
        };
        let layout = self.d.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &groups,
            push_constant_ranges: &[],
        });
        self.d.create_render_pipeline(&RenderPipelineDescriptor {
            label: None,
            layout: Some(&layout),
            vertex: VertexState {
                module: p.vertex.native(self),
                entry_point: "vertex",
                buffers: &[VertexBufferLayout {
                    array_stride: stride,
                    step_mode: VertexStepMode::Vertex,
                    attributes: &attrs,
                }],
            },
            primitive: Default::default(),
            depth_stencil: p.depth_test.then_some(DepthStencilState {
                format: TextureFormat::Depth32Float,
                depth_write_enabled: true,
                depth_compare: CompareFunction::Less,
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(FragmentState {
                module: p.fragment.native(self),
                entry_point: "fragment",
                targets: &[Some(format(p.color).into())],
            }),
            multiview: None,
        })
    }
    fn bindings(
        &self,
        p: &crate::device::Pipeline<Self>,
        entries: &[Binding<Self>],
    ) -> Result<Bindings, BackendError> {
        let views: Vec<_> = entries
            .iter()
            .map(|e| {
                if let Binding::Texture(t) = e {
                    Some(view(t.native(self)))
                } else {
                    None
                }
            })
            .collect();
        let entries: Vec<_> = entries
            .iter()
            .enumerate()
            .map(|(i, e)| {
                Ok(BindGroupEntry {
                    binding: i as u32,
                    resource: match e {
                        Binding::Uniform(b) => b.native(self).as_entire_binding(),
                        Binding::Texture(_) => BindingResource::TextureView(
                            views[i]
                                .as_ref()
                                .ok_or_else(|| err("missing binding view"))?,
                        ),
                        Binding::Sampler(s) => BindingResource::Sampler(s.native(self)),
                    },
                })
            })
            .collect::<Result<Vec<_>, BackendError>>()?;
        Ok(self.d.create_bind_group(&BindGroupDescriptor {
            label: None,
            layout: &self.layout(&p.layout),
            entries: &entries,
        }))
    }
    fn encode(&self, ops: &[Op<Self>]) -> Commands {
        let mut e = self.d.create_command_encoder(&Default::default());
        for op in ops {
            match op {
                Op::Write(b, o, data) => {
                    let tmp = self.d.create_buffer_init(&util::BufferInitDescriptor {
                        label: None,
                        contents: data,
                        usage: BufferUsages::COPY_SRC,
                    });
                    e.copy_buffer_to_buffer(&tmp, 0, b.native(self), *o, data.len() as u64);
                }
                Op::Copy(src, o, dst) => e.copy_buffer_to_buffer(
                    src.native(self),
                    *o,
                    dst.native(self),
                    0,
                    dst.desc.size,
                ),
                Op::Upload(src, o, dst, pitch) => {
                    let tex = dst.native(self);
                    let aligned = *pitch % COPY_BYTES_PER_ROW_ALIGNMENT == 0;
                    let rows = if aligned { 1 } else { dst.desc.height };
                    for y in 0..rows {
                        let mut copy = tex.as_image_copy();
                        copy.origin.y = y;
                        let mut extent = tex.size();
                        if !aligned {
                            extent.height = 1
                        }
                        e.copy_buffer_to_texture(
                            ImageCopyBuffer {
                                buffer: src.native(self),
                                layout: ImageDataLayout {
                                    offset: *o + u64::from(y) * u64::from(*pitch),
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
                Op::Render(p) => {
                    let color;
                    let target = match &p.color {
                        Attachment::Color(t) => {
                            color = view(t.native(self));
                            &color
                        }
                        Attachment::Surface(t) => t.as_ref(),
                    };
                    let depth = p.depth.as_ref().map(|d| view(d.native(self)));
                    let [r, g, b, a] = p.clear;
                    let mut pass = e.begin_render_pass(&RenderPassDescriptor {
                        label: None,
                        color_attachments: &[Some(RenderPassColorAttachment {
                            view: target,
                            resolve_target: None,
                            ops: Operations {
                                load: LoadOp::Clear(Color { r, g, b, a }),
                                store: StoreOp::Store,
                            },
                        })],
                        depth_stencil_attachment: depth.as_ref().map(|view| {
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
                    for d in &p.draws {
                        match d {
                            Draw::Pipeline(p) => pass.set_pipeline(p.native(self)),
                            Draw::Resources(b) => pass.set_bind_group(0, b.native(self), &[]),
                            Draw::Vertices(v) => {
                                pass.set_vertex_buffer(0, v.native(self).slice(..))
                            }
                            Draw::Indices(i) => {
                                pass.set_index_buffer(i.native(self).slice(..), IndexFormat::Uint16)
                            }
                            Draw::Indexed(n) => pass.draw_indexed(0..*n, 0, 0..1),
                        }
                    }
                }
            }
        }
        e.finish()
    }
    fn read(&self, t: &crate::device::Texture<Self>) -> Result<Vec<u8>, BackendError> {
        if !matches!(t.desc.format, Format::Rgba8 | Format::Rgba8Srgb) {
            return Err(err("expected RGBA8"));
        }
        let row = t.desc.width * 4;
        let pitch = row.div_ceil(256) * 256;
        let buf = self.d.create_buffer(&BufferDescriptor {
            label: None,
            size: pitch as u64 * t.desc.height as u64,
            usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut e = self.d.create_command_encoder(&Default::default());
        e.copy_texture_to_buffer(
            t.native(self).as_image_copy(),
            ImageCopyBuffer {
                buffer: &buf,
                layout: ImageDataLayout {
                    offset: 0,
                    bytes_per_row: Some(pitch),
                    rows_per_image: None,
                },
            },
            t.native(self).size(),
        );
        self.q.submit([e.finish()]);
        let slice = buf.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.d.poll(Maintain::Wait);
        rx.recv().map_err(err)?.map_err(err)?;
        let pixels = slice
            .get_mapped_range()
            .chunks_exact(pitch as usize)
            .flat_map(|x| x[..row as usize].iter().copied())
            .collect();
        buf.unmap();
        Ok(pixels)
    }
}

impl Backend for Context {
    type Buffer = Buffer;
    type Texture = Texture;
    type Shader = Shader;
    type Pipeline = Pipeline;
    type Bindings = Bindings;
    type Sampler = Sampler;
    type Commands = Commands;
    type Target = View;
    fn buffer(&self, d: BufferDesc) -> Result<Buffer, BackendError> {
        self.checked(|| self.buffer(d))
    }
    fn texture(&self, d: TextureDesc) -> Result<Texture, BackendError> {
        self.checked(|| self.texture(d))
    }
    fn shader(&self, s: &str) -> Result<Shader, BackendError> {
        self.checked(|| self.shader(s))
    }
    fn sampler(&self) -> Result<Sampler, BackendError> {
        self.checked(|| self.sampler())
    }
    fn bindings(
        &self,
        p: &crate::device::Pipeline<Self>,
        b: &[Binding<Self>],
    ) -> Result<Bindings, BackendError> {
        self.checked(|| self.bindings(p, b))?
    }
    fn pipeline(&self, p: &PipelineDesc<Self>) -> Result<Pipeline, BackendError> {
        self.checked(|| self.pipeline(p))
    }
    fn encode(&self, ops: &[Op<Self>]) -> Result<Commands, BackendError> {
        self.checked(|| self.encode(ops))
    }
    fn submit(&self, c: Commands, plan: &[Dependency]) -> Result<Rc<dyn Fence>, BackendError> {
        // wgpu tracks transitions on actual operations and resolves cross-submit state.
        if plan
            .iter()
            .any(|d| d.to == Access::Presented && d.from != Access::Written)
        {
            return Err(err("invalid present transition"));
        }
        let index = self.checked(|| self.q.submit([c]))?;
        let done = Arc::new(AtomicBool::new(false));
        let flag = done.clone();
        self.q
            .on_submitted_work_done(move || flag.store(true, Ordering::Release));
        Ok(Rc::new(Work {
            d: self.d.clone(),
            index,
            done,
        }))
    }
    fn read(
        &self,
        t: &crate::device::Texture<Self>,
        dep: Dependency,
    ) -> Result<Vec<u8>, BackendError> {
        if dep.id != t.id() || dep.to != Access::Read {
            return Err(err("invalid readback"));
        }
        self.checked(|| self.read(t))?
    }
}
