//! Deterministic validation backend. It never renders pixels.
use super::*;
use std::cell::Cell;
#[derive(Clone, Default)]
pub struct Validator {
    pub reject: Cell<bool>,
    pub wait_error: Rc<Cell<bool>>,
    pub operations: Cell<usize>,
    pub barriers: Cell<usize>,
    pub trace: std::cell::RefCell<Vec<Dependency>>,
    pub retired: Rc<Cell<u32>>,
}
struct Pending {
    ready: Cell<bool>,
    retired: Rc<Cell<u32>>,
    fail: Rc<Cell<bool>>,
}
impl Fence for Pending {
    fn retire(&self, _: Retained) {
        self.ready.set(true);
        self.retired.set(self.retired.get() + 1);
    }
    fn wait(&self) -> Result<()> {
        if self.fail.get() {
            return Err(Error::Backend("wait failed".into()));
        }
        self.ready.set(true);
        Ok(())
    }
    fn poll(&self) -> Result<bool> {
        Ok(self.ready.get())
    }
}
impl Backend for Validator {
    type Buffer = ();
    type Texture = ();
    type Shader = ();
    type Pipeline = ();
    type Bindings = ();
    type Sampler = ();
    type Commands = ();
    type Target = ();
    fn buffer(&self, _: BufferDesc) -> Result<()> {
        Ok(())
    }
    fn texture(&self, _: TextureDesc) -> Result<()> {
        Ok(())
    }
    fn sampler(&self) -> Result<()> {
        Ok(())
    }
    fn shader(&self, _: &str) -> Result<()> {
        Ok(())
    }
    fn pipeline(&self, _: &PipelineDesc<Self>) -> Result<()> {
        Ok(())
    }
    fn bindings(&self, _: &Pipeline<Self>, _: &[Binding<Self>]) -> Result<()> {
        Ok(())
    }
    fn encode(&self, ops: &[Op<Self>]) -> Result<()> {
        let mut dependencies: Vec<(ResourceId, Access)> = vec![];
        for op in ops {
            match op {
                Op::Copy(s, o, d) => {
                    require(*o <= s.desc.size, "copy")?;
                    dependencies.push((
                        d.id(),
                        if d.desc.usage == Usage::Vertex {
                            Access::VertexRead
                        } else {
                            Access::IndexRead
                        },
                    ))
                }
                Op::Upload(s, o, t, p) => {
                    require(*o <= s.desc.size && *p >= t.desc.width * 4, "upload")?;
                    dependencies.push((t.id(), Access::ShaderRead))
                }
                Op::Barrier(x, a) => {
                    let h = match x {
                        Transfer::Buffer(b) => b.id(),
                        Transfer::Texture(t) => t.id(),
                    };
                    let i = dependencies
                        .iter()
                        .position(|(r, x)| *r == h && x == a)
                        .ok_or(Error::Invalid("unmatched barrier"))?;
                    dependencies.swap_remove(i);
                    self.barriers.set(self.barriers.get() + 1)
                }
                Op::Write(b, o, data) => require(*o + data.len() as u64 <= b.desc.size, "write")?,
                Op::Render(p) => {
                    require(p.clear.iter().all(|c| c.is_finite()), "render target")?;
                    let mut bound = None;
                    let mut count = 0;
                    for draw in &p.draws {
                        match draw {
                            Draw::Pipeline(p) => bound = Some(&p.layout),
                            Draw::Resources(b) => require(bound == Some(&b.layout), "layout")?,
                            Draw::Vertices(v) => {
                                require(v.desc.usage == Usage::Vertex, "vertices")?
                            }
                            Draw::Indices(i) => count = i.desc.size / 2,
                            Draw::Indexed(n) => {
                                require(bound.is_some() && u64::from(*n) <= count, "draw")?
                            }
                        }
                    }
                }
            }
        }
        require(dependencies.is_empty(), "pending transitions")?;
        self.operations.set(self.operations.get() + ops.len());
        Ok(())
    }
    fn submit(&self, _: (), plan: &[Dependency]) -> Result<Rc<dyn Fence>> {
        if self.reject.get() {
            return Err(Error::Backend("rejected".into()));
        }
        for d in plan {
            require(
                !matches!(d.to, Access::Present) || d.from == Access::ColorWrite,
                "presentation requires color write",
            )?;
        }
        *self.trace.borrow_mut() = plan.to_vec();
        Ok(Rc::new(Pending {
            ready: Cell::new(false),
            retired: self.retired.clone(),
            fail: self.wait_error.clone(),
        }))
    }
    fn read(&self, _: &Texture<Self>, _: Dependency) -> Result<Vec<u8>> {
        Err(Error::Invalid("validation backend has no pixels"))
    }
}
#[derive(Default)]
pub(crate) struct Window {
    pub returned: Cell<u32>,
    pub presented: Cell<u32>,
    pub display_busy: Cell<bool>,
    pub fail: Cell<bool>,
}
struct Ticket(Rc<Window>);
impl Drop for Ticket {
    fn drop(&mut self) {
        self.0.returned.set(self.0.returned.get() + 1)
    }
}
impl Image for Ticket {
    fn present(self: Box<Self>) -> Result<()> {
        if self.0.fail.get() {
            return Err(Error::Backend("present failed".into()));
        }
        self.0.presented.set(self.0.presented.get() + 1);
        Ok(())
    }
}
impl Display<Validator> for Rc<Window> {
    fn acquire(&self) -> Result<((), Box<dyn Image>)> {
        Ok(((), Box::new(Ticket(self.clone()))))
    }
    fn close(&self) -> Result<()> {
        if self.display_busy.get() {
            return Err(Error::Busy);
        }
        Ok(())
    }
}
impl Device<Validator> {
    /// No driver needed. Work completes deterministically on wait.
    pub fn validation() -> (Self, Queue<Validator>, Surface<Validator>) {
        let (d, q) = Self::pair(Rc::new(Validator::default()));
        let s = Surface::new(
            d.clone(),
            Box::new(Rc::new(Window::default())),
            Format::Rgba8,
            (64, 64),
        );
        (d, q, s)
    }
}
