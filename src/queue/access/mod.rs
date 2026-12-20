//! `Queue`-owned access table encapsulating the pure `Access` leaf state machine.
mod state;
#[cfg(test)]
mod tests;

use crate::resource::{Action, Record, Resource, ResourceId};
pub use state::{Access, AccessError, Dependency};
use std::{collections::HashMap, rc::Weak};

struct Tracked {
    alive: Weak<Record>,
    access: Access,
}

/// Single-timeline source of truth for published resource access states.
/// Owned directly by `Queue` (no interior mutability); dead entries are pruned via `Weak`.
#[derive(Default)]
pub(super) struct Table(HashMap<ResourceId, Tracked>);

/// An exclusive borrow couples the backend dependencies to their unpublished changes.
/// Dropping a transition leaves all published accesses unchanged.
#[must_use = "apply the transition only after the backend accepts the commands"]
pub(super) struct Transition<'a> {
    table: &'a mut Table,
    dependencies: Vec<Dependency>,
    changes: Vec<(ResourceId, Tracked)>,
}

impl Transition<'_> {
    pub(super) fn dependencies(&self) -> &[Dependency] {
        &self.dependencies
    }

    pub(super) fn apply(self) {
        for (id, tracked) in self.changes {
            self.table.0.insert(id, tracked);
        }
    }
}

impl Table {
    #[cfg(test)]
    pub(super) fn get(&self, resource: &Resource) -> Access {
        self.0
            .get(&resource.id())
            .map_or(Access::Empty, |tracked| tracked.access)
    }

    pub(super) fn transition<'a>(
        &mut self,
        entries: impl IntoIterator<Item = (&'a Resource, &'a [(usize, Action)])>,
    ) -> Result<Transition<'_>, AccessError> {
        let mut dependencies = Vec::new();
        let mut changes = Vec::new();
        let mut new_entries = 0;
        // Trace yields one entry per identity. Held-only resources have no
        // access to publish and stay alive independently through Retained.
        for (resource, actions) in entries {
            if actions.is_empty() {
                continue;
            }
            let id = resource.id();
            let mut access = match self.0.get(&id) {
                Some(tracked) => tracked.access,
                None => {
                    new_entries += 1;
                    Access::Empty
                }
            };
            for &(op, action) in actions {
                let dependency = access.step(id, op, action)?;
                access = dependency.to;
                dependencies.push(dependency);
            }
            changes.push((
                id,
                Tracked {
                    alive: resource.downgrade(),
                    access,
                },
            ));
        }
        dependencies.sort_by_key(|dep| dep.op);
        self.0.reserve(new_entries);
        Ok(Transition {
            table: self,
            dependencies,
            changes,
        })
    }

    /// A read can only succeed on an existing initialized entry.
    /// Keep the entry unchanged if the synchronous operation fails.
    pub(super) fn with_read<T, E>(
        &mut self,
        resource: &Resource,
        read: impl FnOnce(Dependency) -> Result<T, E>,
    ) -> Result<T, E>
    where
        E: From<AccessError>,
    {
        let id = resource.id();
        let tracked = self.0.get_mut(&id).ok_or(AccessError::ReadBeforeWrite)?;
        let dep = tracked.access.step(id, 0, Action::Read)?;
        let result = read(dep)?;
        tracked.access = dep.to;
        Ok(result)
    }

    pub(super) fn prune(&mut self) {
        self.0.retain(|_, tracked| tracked.alive.strong_count() > 0);
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.0.len()
    }
}
