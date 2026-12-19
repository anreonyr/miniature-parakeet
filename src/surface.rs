use super::*;
use std::cell::Cell;
struct Owner<B: Backend> {
    display: Rc<Box<dyn Display<B>>>,
    busy: Cell<bool>,
    closed: Cell<bool>,
    last: std::cell::RefCell<Option<Completion>>,
}
pub struct Surface<B: Backend> {
    owner: Rc<Owner<B>>,
    device: Device<B>,
    format: Format,
    size: (u32, u32),
}
/// Unique acquisition. Moving it into a pass transfers return responsibility.
pub struct Frame<B: Backend> {
    image: Option<Box<dyn Image>>,
    owner: Rc<Owner<B>>,
    target: Resource,
    pub(crate) native: Rc<B::Target>,
    format: Format,
    size: (u32, u32),
}
impl<B: Backend> Surface<B> {
    pub fn new(
        d: Device<B>,
        display: Box<dyn Display<B>>,
        format: Format,
        size: (u32, u32),
    ) -> Self {
        Self {
            device: d,
            owner: Rc::new(Owner {
                display: Rc::new(display),
                busy: Cell::new(false),
                closed: Cell::new(false),
                last: Default::default(),
            }),
            format,
            size,
        }
    }
    pub fn format(&self) -> Format {
        self.format
    }
    pub fn acquire(&mut self) -> Result<Frame<B>> {
        if self.owner.closed.get() {
            return Err(Error::Closed);
        }
        if self.owner.busy.get() {
            return Err(Error::Busy);
        }
        let (raw, image) = self.owner.display.acquire()?;
        let raw = Rc::new(raw);
        self.owner.busy.set(true);
        let target = Resource::acquired(&self.device.1, raw.clone());
        Ok(Frame {
            owner: self.owner.clone(),
            image: Some(image),
            target,
            native: raw,
            format: self.format,
            size: self.size,
        })
    }
    pub fn close(&mut self) -> Result<()> {
        if self.owner.busy.get() {
            return Err(Error::Busy);
        }
        if let Some(done) = self.owner.last.borrow().as_ref() {
            if !done.is_complete()? {
                return Err(Error::Busy);
            }
        }
        self.owner.last.borrow_mut().take();
        if !self.owner.closed.get() {
            self.owner.display.close()?;
            self.owner.closed.set(true)
        }
        Ok(())
    }
}
impl<B: Backend> Frame<B> {
    pub(crate) fn retain_display(&self) -> Rc<dyn Keep> {
        self.owner.display.clone()
    }
    pub(crate) fn parts(&self) -> (&Resource, Format, (u32, u32)) {
        (&self.target, self.format, self.size)
    }
    pub(crate) fn present(mut self, done: Completion) -> Result<()> {
        *self.owner.last.borrow_mut() = Some(done);
        self.image.take().ok_or(Error::Closed)?.present()
    }
}
impl<B: Backend> Drop for Frame<B> {
    fn drop(&mut self) {
        drop(self.image.take());
        self.owner.busy.set(false)
    }
}
