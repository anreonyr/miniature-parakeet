//! Deterministic validation backend. It never renders pixels.
use crate::{
    backend::{Backend, BackendError, Display, DisplayError, Fence, Image},
    headless::{
        command::{Draw, Op, Transfer},
        device::{
            Binding, BufferDesc, Device, Format, Pipeline, PipelineDesc, Texture, TextureDesc,
        },
        queue::{Queue, Retained},
        resource::{Access, Dependency, ResourceId},
    },
    presentation::Presenter,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

fn require(ok: bool, msg: &'static str) -> Result<(), BackendError> {
    if ok {
        Ok(())
    } else {
        Err(BackendError::new(msg))
    }
}

#[derive(Clone, Default)]
pub struct Validator {
    pub reject: Cell<bool>,
    pub wait_error: Rc<Cell<bool>>,
    pub operations: Cell<usize>,
    pub barriers: Cell<usize>,
    pub trace: RefCell<Vec<Dependency>>,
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

    fn wait(&self) -> Result<(), BackendError> {
        if self.fail.get() {
            return Err(BackendError::new("wait failed"));
        }
        self.ready.set(true);
        Ok(())
    }

    fn poll(&self) -> Result<bool, BackendError> {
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

    fn buffer(&self, _: BufferDesc) -> Result<(), BackendError> {
        Ok(())
    }

    fn texture(&self, _: TextureDesc) -> Result<(), BackendError> {
        Ok(())
    }

    fn sampler(&self) -> Result<(), BackendError> {
        Ok(())
    }

    fn shader(&self, _: &str) -> Result<(), BackendError> {
        Ok(())
    }

    fn pipeline(&self, _: &PipelineDesc<Self>) -> Result<(), BackendError> {
        Ok(())
    }

    fn bindings(&self, _: &Pipeline<Self>, _: &[Binding<Self>]) -> Result<(), BackendError> {
        Ok(())
    }

    fn encode(&self, ops: &[Op<Self>]) -> Result<(), BackendError> {
        let mut pending: Vec<ResourceId> = Vec::new();
        for op in ops {
            match op {
                Op::Copy(s, o, d) => {
                    require(*o <= s.desc.size, "copy")?;
                    pending.push(d.id());
                }
                Op::Upload(s, o, t, p) => {
                    require(*o <= s.desc.size && *p >= t.desc.width * 4, "upload")?;
                    pending.push(t.id());
                }
                Op::Barrier(x) => {
                    let id = match x {
                        Transfer::Buffer(b) => b.id(),
                        Transfer::Texture(t) => t.id(),
                    };
                    let i = pending
                        .iter()
                        .position(|r| *r == id)
                        .ok_or_else(|| BackendError::new("unmatched barrier"))?;
                    pending.swap_remove(i);
                    self.barriers.set(self.barriers.get() + 1);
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
                            Draw::Vertices(_) => {}
                            Draw::Indices(i) => count = i.desc.size / 2,
                            Draw::Indexed(n) => {
                                require(bound.is_some() && u64::from(*n) <= count, "draw")?
                            }
                        }
                    }
                }
            }
        }
        require(pending.is_empty(), "pending transitions")?;
        self.operations.set(self.operations.get() + ops.len());
        Ok(())
    }

    fn submit(&self, _: (), plan: &[Dependency]) -> Result<Rc<dyn Fence>, BackendError> {
        if self.reject.get() {
            return Err(BackendError::new("rejected"));
        }
        for d in plan {
            require(
                d.to != Access::Presented || d.from == Access::Written,
                "presentation requires written target",
            )?;
        }
        *self.trace.borrow_mut() = plan.to_vec();
        Ok(Rc::new(Pending {
            ready: Cell::new(false),
            retired: self.retired.clone(),
            fail: self.wait_error.clone(),
        }))
    }

    fn read(&self, _: &Texture<Self>, _: Dependency) -> Result<Vec<u8>, BackendError> {
        Err(BackendError::new("validation backend has no pixels"))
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
        self.0.returned.set(self.0.returned.get() + 1);
    }
}

impl Image for Ticket {
    fn present(self: Box<Self>) -> Result<(), DisplayError> {
        if self.0.fail.get() {
            return Err(DisplayError::Failed("present failed".into()));
        }
        self.0.presented.set(self.0.presented.get() + 1);
        Ok(())
    }
}

impl Display<Validator> for Rc<Window> {
    fn acquire(&self) -> Result<((), Box<dyn Image>), DisplayError> {
        Ok(((), Box::new(Ticket(self.clone()))))
    }

    fn close(&self) -> Result<(), DisplayError> {
        if self.display_busy.get() {
            return Err(DisplayError::Busy);
        }
        Ok(())
    }
}

impl Device<Validator> {
    /// No driver needed. Work completes deterministically on wait.
    pub fn validation() -> (Self, Queue<Validator>, Presenter<Validator>) {
        let (d, q) = Self::pair(Rc::new(Validator::default()));
        let s = Presenter::new(
            d.clone(),
            Box::new(Rc::new(Window::default())),
            Format::Rgba8,
            (64, 64),
        );
        (d, q, s)
    }
}
