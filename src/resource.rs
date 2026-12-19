//! Immutable shared resource identity, device ownership, lifetime token, and action alphabet.
use std::{
    rc::{Rc, Weak},
    sync::atomic::{AtomicU64, Ordering},
};

pub(crate) trait Keep {}
impl<T: 'static> Keep for T {}

static NEXT_RESOURCE_ID: AtomicU64 = AtomicU64::new(1);

/// Monotonic opaque identity. Never reused after a resource is dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ResourceId(u64);

impl ResourceId {
    fn next() -> Self {
        Self(NEXT_RESOURCE_ID.fetch_add(1, Ordering::Relaxed))
    }
}

pub(crate) struct Record {
    id: ResourceId,
    device: Rc<()>,
    _native: Rc<dyn Keep>,
}

/// Pure immutable resource handle carrying identity, device ownership, and native lifetime.
#[derive(Clone)]
pub(crate) struct Resource {
    record: Rc<Record>,
}

impl Resource {
    pub(crate) fn new(device: &Rc<()>, native: Rc<dyn Keep>) -> Self {
        Self {
            record: Rc::new(Record {
                id: ResourceId::next(),
                device: device.clone(),
                _native: native,
            }),
        }
    }

    pub(crate) fn id(&self) -> ResourceId {
        self.record.id
    }

    pub(crate) fn belongs_to(&self, token: &Rc<()>) -> bool {
        Rc::ptr_eq(&self.record.device, token)
    }

    pub(crate) fn downgrade(&self) -> Weak<Record> {
        Rc::downgrade(&self.record)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    WriteFull,
    WritePartial,
    Read,
    Present,
}
