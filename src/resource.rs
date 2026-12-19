mod recording;
mod state;
#[cfg(test)]
mod tests;
mod usage;

use crate::{Access, Dependency, Error, Keep, Result};
use state::State;
use std::{cell::Cell, rc::Rc};
pub(crate) use usage::Resources;

/// Opaque identity. Compare only while a strong reference to the resource lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ResourceId(*const ());

struct Record {
    device: Rc<()>,
    _native: Rc<dyn Keep>,
    state: Cell<State>,
}

#[derive(Clone)]
pub(crate) struct Resource(Rc<Record>);

impl Resource {
    fn new(device: &Rc<()>, native: Rc<dyn Keep>, state: State) -> Self {
        Self(Rc::new(Record {
            device: device.clone(),
            _native: native,
            state: Cell::new(state),
        }))
    }

    pub(crate) fn create(device: &Rc<()>, native: Rc<dyn Keep>) -> Self {
        Self::new(device, native, State::NEW)
    }

    pub(crate) fn acquired(device: &Rc<()>, native: Rc<dyn Keep>) -> Self {
        Self::new(device, native, State::FRAME)
    }

    pub(crate) fn id(&self) -> ResourceId {
        ResourceId(Rc::as_ptr(&self.0).cast())
    }

    pub(crate) fn check<B: crate::Backend>(&self, d: &crate::Device<B>) -> Result<()> {
        if Rc::ptr_eq(&self.0.device, &d.1) {
            Ok(())
        } else {
            Err(Error::ForeignDevice)
        }
    }

    pub(crate) fn initialized(&self) -> bool {
        self.0.state.get().initialized()
    }

    fn plan(
        self,
        accesses: impl Iterator<Item = (usize, Access)>,
        dependencies: &mut Vec<Dependency>,
    ) -> Result<Update> {
        let id = self.id();
        let mut state = self.0.state.get();
        for (op, to) in accesses {
            let from = state.access();
            state = state
                .successor(to)
                .ok_or(Error::Invalid("read before initialization"))?;
            dependencies.push(Dependency { id, op, from, to });
        }
        Ok(Update {
            resource: self,
            next: state,
        })
    }

    pub(crate) fn readback(
        &self,
        read: impl FnOnce(Dependency) -> Result<Vec<u8>>,
    ) -> Result<Vec<u8>> {
        let current = self.0.state.get();
        let next = current
            .successor(Access::Readback)
            .ok_or(Error::Invalid("invalid readback"))?;
        let pixels = read(Dependency {
            id: self.id(),
            op: 0,
            from: current.access(),
            to: next.access(),
        })?;
        self.0.state.set(next);
        Ok(pixels)
    }

    #[cfg(test)]
    pub(crate) fn last(&self) -> Access {
        self.0.state.get().access()
    }
}

/// A candidate state is bound to exactly the record it was calculated from.
struct Update {
    resource: Resource,
    next: State,
}

impl Update {
    fn commit(self) -> Resource {
        self.resource.0.state.set(self.next);
        self.resource
    }
}
