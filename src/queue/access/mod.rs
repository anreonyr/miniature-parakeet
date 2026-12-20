//! `Queue`-owned access table encapsulating the pure `Access` leaf state machine.
mod state;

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
pub(in crate::queue) struct AccessTable(HashMap<ResourceId, Tracked>);

pub(in crate::queue) struct AccessTransition<'a> {
    table: &'a mut AccessTable,
    dependencies: Vec<Dependency>,
    updates: Vec<(ResourceId, Weak<Record>, Access)>,
}

impl AccessTransition<'_> {
    pub(in crate::queue) fn dependencies(&self) -> &[Dependency] {
        &self.dependencies
    }

    pub(in crate::queue) fn commit(self) {
        for (id, alive, access) in self.updates {
            self.table.0.insert(id, Tracked { alive, access });
        }
    }
}

impl AccessTable {
    #[cfg(test)]
    pub(in crate::queue) fn get(&self, resource: &Resource) -> Access {
        self.0
            .get(&resource.id())
            .map_or(Access::Empty, |tracked| tracked.access)
    }

    pub(in crate::queue) fn prepare<'a>(
        &mut self,
        entries: impl IntoIterator<Item = (&'a Resource, &'a [(usize, Action)])>,
    ) -> Result<AccessTransition<'_>, AccessError> {
        let mut dependencies = Vec::new();
        let mut updates = Vec::new();
        let mut new_entries = 0;
        for (resource, actions) in entries {
            let id = resource.id();
            let mut access = match self.0.get(&id) {
                Some(tracked) => tracked.access,
                None => {
                    new_entries += 1;
                    Access::Empty
                }
            };
            for &(op, action) in actions {
                let (dependency, next) = access.step(id, op, action)?;
                access = next;
                dependencies.push(dependency);
            }
            updates.push((id, resource.downgrade(), access));
        }
        dependencies.sort_by_key(|dep| dep.op);
        self.0.reserve(new_entries);
        Ok(AccessTransition {
            table: self,
            dependencies,
            updates,
        })
    }

    pub(in crate::queue) fn prune(&mut self) {
        self.0.retain(|_, tracked| tracked.alive.strong_count() > 0);
    }

    #[cfg(test)]
    pub(in crate::queue) fn len(&self) -> usize {
        self.0.len()
    }
}
