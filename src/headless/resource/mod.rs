mod recording;
mod state;
#[cfg(test)]
mod tests;
mod usage;

pub use recording::RecordingError;
pub(crate) use recording::RecordingEvent;
pub(crate) use state::Action;
pub use state::{Access, Dependency, StateError};
use std::{cell::Cell, rc::Rc};
pub(crate) use usage::{Prepared, Resources};

pub(crate) trait Keep {}
impl<T: 'static> Keep for T {}

/// Opaque identity. Compare only while a strong reference to the resource lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ResourceId(*const ());

struct Record {
    device: Rc<()>,
    _native: Rc<dyn Keep>,
    access: Cell<Access>,
}

#[derive(Clone)]
pub(crate) struct Resource {
    record: Rc<Record>,
}

impl Resource {
    pub(crate) fn create(device: &Rc<()>, native: Rc<dyn Keep>) -> Self {
        Self {
            record: Rc::new(Record {
                device: device.clone(),
                _native: native,
                access: Cell::new(Access::Empty),
            }),
        }
    }

    pub(crate) fn id(&self) -> ResourceId {
        ResourceId(Rc::as_ptr(&self.record).cast())
    }

    pub(crate) fn belongs_to(&self, token: &Rc<()>) -> bool {
        Rc::ptr_eq(&self.record.device, token)
    }

    #[cfg(test)]
    pub(crate) fn initialized(&self) -> bool {
        self.record.access.get().initialized()
    }

    fn plan(
        self,
        actions: impl Iterator<Item = (usize, Action)>,
        dependencies: &mut Vec<Dependency>,
    ) -> Result<Update, StateError> {
        let id = self.id();
        let mut access = self.record.access.get();
        for (op, action) in actions {
            let (dependency, next) = access.step(id, op, action)?;
            access = next;
            dependencies.push(dependency);
        }
        Ok(Update {
            resource: self,
            next: access,
        })
    }

    /// Computes a single-step candidate transition without publishing it.
    pub(crate) fn transition(
        &self,
        op: usize,
        action: Action,
    ) -> Result<(Dependency, Update), StateError> {
        let (dependency, next) = self.record.access.get().step(self.id(), op, action)?;
        Ok((
            dependency,
            Update {
                resource: self.clone(),
                next,
            },
        ))
    }

    #[cfg(test)]
    pub(crate) fn last(&self) -> Access {
        self.record.access.get()
    }
}

/// A candidate state is bound to exactly the record it was calculated from.
pub(crate) struct Update {
    resource: Resource,
    next: Access,
}

impl Update {
    pub(crate) fn commit(self) -> Resource {
        self.resource.record.access.set(self.next);
        self.resource
    }
}
