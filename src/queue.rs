use super::*;
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
};
/// Locked storage passed to the backend on final failure.
pub struct Retained {
    _resources: Vec<Resource>,
    _display: Option<Rc<dyn Keep>>,
}
struct Submission {
    serial: u64,
    fence: Rc<dyn Fence>,
    storage: Retained,
}
#[derive(Default)]
struct Timeline {
    completed: Cell<u64>,
    pending: RefCell<VecDeque<Submission>>,
}
impl Timeline {
    fn advance(&self, n: u64) {
        self.completed.set(self.completed.get().max(n));
        loop {
            let old = {
                let mut p = self.pending.borrow_mut();
                if p.front().is_some_and(|s| s.serial <= n) {
                    p.pop_front()
                } else {
                    None
                }
            };
            if old.is_none() {
                break;
            }
        }
    }
    fn observe(&self, n: u64, wait: bool) -> Result<bool> {
        if n <= self.completed.get() {
            return Ok(true);
        }
        let f = self
            .pending
            .borrow()
            .get((n - self.completed.get() - 1) as usize)
            .ok_or(Error::Invalid("unknown submission"))?
            .fence
            .clone();
        if wait {
            f.wait()?
        } else if !f.poll()? {
            return Ok(false);
        }
        self.advance(n);
        Ok(true)
    }
}
impl Drop for Timeline {
    fn drop(&mut self) {
        for s in self.pending.get_mut().drain(..) {
            if s.fence.wait().is_err() {
                s.fence.retire(s.storage)
            }
        }
    }
}
#[derive(Clone)]
pub struct Completion {
    timeline: Rc<Timeline>,
    serial: u64,
}
impl Completion {
    pub fn wait(&self) -> Result<()> {
        self.timeline.observe(self.serial, true).map(|_| ())
    }
    pub fn is_complete(&self) -> Result<bool> {
        self.timeline.observe(self.serial, false)
    }
}
pub struct Queue<B: Backend> {
    device: Device<B>,
    timeline: Rc<Timeline>,
    serial: u64,
}
impl<B: Backend> Queue<B> {
    pub(crate) fn new(device: Device<B>) -> Self {
        Self {
            device,
            timeline: Default::default(),
            serial: 0,
        }
    }
    pub fn write_buffer(&mut self, b: &Buffer<B>, offset: u64, data: &[u8]) -> Result<Completion> {
        let mut e = self.device.encoder();
        e.write(b, offset, data)?;
        self.submit(e.finish()?)
    }
    pub fn submit(&mut self, c: CommandBuffer<B>) -> Result<Completion> {
        self.commit(c, false)
    }
    pub fn submit_frame(&mut self, c: CommandBuffer<B>) -> Result<Completion> {
        self.commit(c, true)
    }
    fn commit(&mut self, c: CommandBuffer<B>, present: bool) -> Result<Completion> {
        self.device.check(&c.device)?;
        require(c.frame.is_some() == present, "frame submission mismatch")?;
        let prepared = c.resources.prepare()?;
        self.collect()?;
        let serial = self
            .serial
            .checked_add(1)
            .ok_or(Error::Invalid("submission counter exhausted"))?;
        let fence = self.device.0.submit(c.raw, prepared.plan())?;
        self.serial = serial;
        let retained = prepared.commit();
        self.timeline.pending.borrow_mut().push_back(Submission {
            serial,
            fence,
            storage: Retained {
                _resources: retained,
                _display: c.frame.as_ref().map(Frame::retain_display),
            },
        });
        let done = Completion {
            timeline: self.timeline.clone(),
            serial,
        };
        if let Some(f) = c.frame {
            f.present(done.clone())
                .map_err(|e| Error::Presentation(e.to_string()))?
        }
        Ok(done)
    }
    pub fn pending(&self) -> usize {
        self.timeline.pending.borrow().len()
    }
    pub fn collect(&mut self) -> Result<()> {
        for n in (self.timeline.completed.get().saturating_add(1)..=self.serial).rev() {
            if self.timeline.observe(n, false)? {
                break;
            }
        }
        Ok(())
    }
    pub fn drain(&mut self) -> Result<()> {
        self.timeline.observe(self.serial, true).map(|_| ())
    }
    pub fn read_rgba(&mut self, t: &Texture<B>) -> Result<Vec<u8>> {
        t.inner.check(&self.device)?;
        require(
            t.desc.usage == TextureUsage::Color
                && matches!(t.desc.format, Format::Rgba8 | Format::Rgba8Srgb)
                && t.inner.initialized(),
            "expected initialized RGBA target",
        )?;
        self.drain()?;
        t.inner
            .readback(|dependency| self.device.0.read(t, dependency))
    }
}
impl<B: Backend> Drop for Queue<B> {
    fn drop(&mut self) {
        let _ = self.drain();
    }
}
