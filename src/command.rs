use super::*;

pub enum Target<'a, B: Backend> {
    Texture(&'a Texture<B>),
    Frame(Frame<B>),
}
pub struct RenderDesc<'a, B: Backend> {
    pub color: Target<'a, B>,
    pub depth: Option<&'a Texture<B>>,
    pub clear: [f64; 4],
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Undefined,
    TransferRead,
    UniformRead,
    ColorWrite,
    DepthWrite,
    Acquired,
    Present,
    Readback,
    TransferWrite,
    VertexRead,
    IndexRead,
    ShaderRead,
}
impl Default for Access {
    fn default() -> Self {
        Self::Undefined
    }
}
/// Access at an operation boundary. op == operation count denotes release to display.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dependency {
    pub id: ResourceId,
    pub op: usize,
    pub from: Access,
    pub to: Access,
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
    format: Format,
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
    Barrier(Transfer<B>, Access),
    Render(Pass<B>),
}
impl<B: Backend> Default for State<B> {
    fn default() -> Self {
        Self {
            pipeline: None,
            bindings: None,
            vertices: None,
            indices: None,
        }
    }
}
struct State<B: Backend> {
    pipeline: Option<Pipeline<B>>,
    bindings: Option<Bindings<B>>,
    vertices: Option<Buffer<B>>,
    indices: Option<Buffer<B>>,
}
pub struct CommandEncoder<B: Backend> {
    device: Device<B>,
    ops: Vec<Op<B>>,
    resources: Resources,
    pass: Option<Pass<B>>,
    state: State<B>,

    frame: Option<Frame<B>>,
}
pub struct CommandBuffer<B: Backend> {
    pub(crate) device: Device<B>,
    pub(crate) raw: B::Commands,
    pub(crate) resources: Resources,
    pub(crate) frame: Option<Frame<B>>,
}
impl<B: Backend> CommandEncoder<B> {
    pub(crate) fn new(device: Device<B>) -> Self {
        Self {
            device,
            ops: vec![],
            resources: Resources::default(),
            pass: None,
            state: State::default(),

            frame: None,
        }
    }
    fn outside(&self) -> Result<()> {
        require(self.pass.is_none(), "inside pass")
    }
    fn inside(&self) -> Result<()> {
        require(self.pass.is_some(), "outside pass")
    }
    pub(crate) fn write(&mut self, b: &Buffer<B>, offset: u64, data: &[u8]) -> Result<()> {
        b.inner.check(&self.device)?;
        require(
            matches!(b.desc.usage, Usage::Staging | Usage::Uniform)
                && !data.is_empty()
                && offset % 4 == 0
                && data.len() % 4 == 0
                && offset <= b.desc.size
                && data.len() as u64 <= b.desc.size - offset,
            "invalid write",
        )?;
        require(
            b.inner.initialized() || (offset == 0 && data.len() as u64 == b.desc.size),
            "first write must initialize the entire buffer",
        )?;
        self.resources
            .record(&b.inner, self.ops.len(), Access::TransferWrite)?;
        self.ops.push(Op::Write(b.clone(), offset, data.to_vec()));
        Ok(())
    }
    fn transfer(&mut self, src: &Buffer<B>, dst: &Resource, access: Access) -> Result<()> {
        self.outside()?;
        src.inner.check(&self.device)?;
        dst.check(&self.device)?;
        require(src.desc.usage == Usage::Staging, "expected staging")?;
        self.resources
            .upload(&src.inner, dst, self.ops.len(), access)
    }
    pub fn copy_buffer(&mut self, src: &Buffer<B>, offset: u64, dst: &Buffer<B>) -> Result<()> {
        let a = match dst.desc.usage {
            Usage::Vertex => Access::VertexRead,
            Usage::Index => Access::IndexRead,
            _ => return Err(Error::Invalid("copy target")),
        };
        require(
            offset % 4 == 0 && offset <= src.desc.size && dst.desc.size <= src.desc.size - offset,
            "copy range",
        )?;
        self.transfer(src, &dst.inner, a)?;
        self.ops.push(Op::Copy(src.clone(), offset, dst.clone()));
        Ok(())
    }
    /// Pitch counts source bytes; native row alignment is a backend detail.
    pub fn copy_to_texture(
        &mut self,
        src: &Buffer<B>,
        offset: u64,
        dst: &Texture<B>,
        pitch: u32,
    ) -> Result<()> {
        let row = dst.desc.width * 4;
        require(
            dst.desc.usage == TextureUsage::Sampled
                && offset % 4 == 0
                && pitch % 4 == 0
                && pitch >= row
                && offset <= src.desc.size
                && u64::from(pitch) * u64::from(dst.desc.height - 1) + u64::from(row)
                    <= src.desc.size - offset,
            "texture copy range or usage",
        )?;
        self.transfer(src, &dst.inner, Access::ShaderRead)?;
        self.ops
            .push(Op::Upload(src.clone(), offset, dst.clone(), pitch));
        Ok(())
    }
    fn release(&mut self, r: &Resource, from: Access, to: Access) -> Result<()> {
        self.outside()?;
        r.check(&self.device)?;
        require(from == Access::TransferWrite, "source access")?;
        self.resources.barrier(r, self.ops.len(), to)
    }
    pub fn barrier(&mut self, b: &Buffer<B>, from: Access, to: Access) -> Result<()> {
        self.release(&b.inner, from, to)?;
        self.ops.push(Op::Barrier(Transfer::Buffer(b.clone()), to));
        Ok(())
    }
    pub fn transition(&mut self, t: &Texture<B>, from: Access, to: Access) -> Result<()> {
        self.release(&t.inner, from, to)?;
        self.ops.push(Op::Barrier(Transfer::Texture(t.clone()), to));
        Ok(())
    }
    pub fn begin_render(&mut self, d: RenderDesc<'_, B>) -> Result<()> {
        self.outside()?;

        require(d.clear.iter().all(|x| x.is_finite()), "clear color")?;
        let (color, format, size) = match &d.color {
            Target::Texture(t) => {
                require(t.desc.usage == TextureUsage::Color, "color target")?;
                (&t.inner, t.desc.format, (t.desc.width, t.desc.height))
            }
            Target::Frame(f) => {
                require(self.frame.is_none(), "second frame")?;
                f.parts()
            }
        };
        color.check(&self.device)?;
        if let Some(t) = d.depth {
            t.inner.check(&self.device)?;
            require(
                t.desc.usage == TextureUsage::Depth && (t.desc.width, t.desc.height) == size,
                "depth attachment",
            )?;
            self.resources
                .record(&t.inner, self.ops.len(), Access::DepthWrite)?
        }
        self.resources
            .record(color, self.ops.len(), Access::ColorWrite)?;
        self.pass = Some(Pass {
            color_id: color.id(),
            color: match &d.color {
                Target::Texture(t) => Attachment::Color((*t).clone()),
                Target::Frame(f) => Attachment::Surface(f.native.clone()),
            },
            format,
            depth: d.depth.cloned(),
            clear: d.clear,
            draws: vec![],
        });
        if let Target::Frame(f) = d.color {
            self.frame = Some(f)
        }
        Ok(())
    }
    fn push(&mut self, d: Draw<B>) -> Result<()> {
        self.pass
            .as_mut()
            .ok_or(Error::Invalid("outside pass"))?
            .draws
            .push(d);
        Ok(())
    }
    pub fn bind_pipeline(&mut self, p: &Pipeline<B>) -> Result<()> {
        p.inner.check(&self.device)?;
        let pass = self.pass.as_ref().ok_or(Error::Invalid("outside pass"))?;
        require(
            p.color == pass.format && p.depth == pass.depth.is_some(),
            "attachment mismatch",
        )?;
        self.state.pipeline = Some(p.clone());
        self.state.bindings = None;
        self.resources.keep(&p.inner);
        self.push(Draw::Pipeline(p.clone()))
    }
    pub fn bind_resources(&mut self, b: &Bindings<B>) -> Result<()> {
        b.inner.check(&self.device)?;
        require(
            self.state
                .pipeline
                .as_ref()
                .is_some_and(|p| p.layout == b.layout),
            "incompatible binding layout",
        )?;
        self.resources.keep(&b.inner);
        for e in b.resources.iter() {
            match e {
                Binding::Uniform(x) => self.resources.keep(&x.inner),
                Binding::Texture(x) => self.resources.keep(&x.inner),
                Binding::Sampler(x) => self.resources.keep(&x.1),
            }
        }
        self.state.bindings = Some(b.clone());
        self.push(Draw::Resources(b.clone()))
    }
    pub fn bind_vertex_buffer(&mut self, b: &Buffer<B>) -> Result<()> {
        self.inside()?;
        b.inner.check(&self.device)?;
        require(b.desc.usage == Usage::Vertex, "not vertices")?;
        self.state.vertices = Some(b.clone());
        self.resources.keep(&b.inner);
        self.push(Draw::Vertices(b.clone()))
    }
    pub fn bind_index_buffer(&mut self, b: &Buffer<B>) -> Result<()> {
        self.inside()?;
        b.inner.check(&self.device)?;
        require(b.desc.usage == Usage::Index, "not indices")?;
        self.state.indices = Some(b.clone());
        self.resources.keep(&b.inner);
        self.push(Draw::Indices(b.clone()))
    }
    pub fn draw_indexed(&mut self, count: u32) -> Result<()> {
        self.inside()?;
        let s = &self.state;
        let p = s
            .pipeline
            .as_ref()
            .ok_or(Error::Invalid("missing pipeline"))?;
        require(
            p.layout.is_empty() || s.bindings.is_some(),
            "missing bindings",
        )?;
        let vertices = s
            .vertices
            .as_ref()
            .filter(|b| b.desc.size >= p.stride)
            .ok_or(Error::Invalid("missing or short vertices"))?;
        let indices = s
            .indices
            .as_ref()
            .filter(|b| b.desc.size >= u64::from(count) * 2)
            .ok_or(Error::Invalid("missing or short indices"))?;
        if count > 0 {
            let geometry = [
                (&vertices.inner, Access::VertexRead),
                (&indices.inner, Access::IndexRead),
            ];
            let bindings = s
                .bindings
                .iter()
                .flat_map(|group| group.resources.iter())
                .filter_map(|binding| match binding {
                    Binding::Uniform(b) => Some((&b.inner, Access::UniformRead)),
                    Binding::Texture(t) => Some((&t.inner, Access::ShaderRead)),
                    Binding::Sampler(_) => None,
                });
            self.resources
                .draw(self.ops.len(), geometry.into_iter().chain(bindings))?;
        }
        self.push(Draw::Indexed(count))
    }
    pub fn end_render(&mut self) -> Result<()> {
        let p = self.pass.take().ok_or(Error::Invalid("outside pass"))?;
        self.ops.push(Op::Render(p));
        self.state = State::default();
        Ok(())
    }
    pub fn finish(mut self) -> Result<CommandBuffer<B>> {
        self.outside()?;
        self.resources.finish()?;
        if let Some(f) = &self.frame {
            self.resources
                .record(f.parts().0, self.ops.len(), Access::Present)?
        }
        let raw = self.device.0.encode(&self.ops)?;
        Ok(CommandBuffer {
            device: self.device,
            raw,
            resources: self.resources,
            frame: self.frame,
        })
    }
}
