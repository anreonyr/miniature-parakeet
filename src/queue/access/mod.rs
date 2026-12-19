//! `Queue`-owned access table encapsulating the pure `Access` leaf state machine.
mod state;

use crate::{
    command::Trace,
    resource::{Action, Record, Resource, ResourceId},
};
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

pub(in crate::queue) struct AccessPlan {
    dependencies: Vec<Dependency>,
    updates: Vec<(ResourceId, Weak<Record>, Access)>,
}

impl AccessPlan {
    pub(in crate::queue) fn dependencies(&self) -> &[Dependency] {
        &self.dependencies
    }
}

impl AccessTable {
    pub(in crate::queue) fn get(&self, resource: &Resource) -> Access {
        self.0
            .get(&resource.id())
            .map_or(Access::Empty, |tracked| tracked.access)
    }

    pub(in crate::queue) fn plan(&self, trace: &Trace) -> Result<AccessPlan, AccessError> {
        let mut dependencies = Vec::new();
        let mut updates = Vec::new();
        for (resource, actions) in trace.entries() {
            let id = resource.id();
            let mut access = self.get(resource);
            for &(op, action) in actions {
                let (dependency, next) = access.step(id, op, action)?;
                access = next;
                dependencies.push(dependency);
            }
            updates.push((id, resource.downgrade(), access));
        }
        dependencies.sort_by_key(|dep| dep.op);
        Ok(AccessPlan {
            dependencies,
            updates,
        })
    }

    pub(in crate::queue) fn plan_single(
        &self,
        resource: &Resource,
        op: usize,
        action: Action,
    ) -> Result<(Dependency, AccessPlan), AccessError> {
        let id = resource.id();
        let (dependency, next) = self.get(resource).step(id, op, action)?;
        Ok((
            dependency,
            AccessPlan {
                dependencies: vec![dependency],
                updates: vec![(id, resource.downgrade(), next)],
            },
        ))
    }

    pub(in crate::queue) fn commit(&mut self, plan: AccessPlan) {
        for (id, alive, access) in plan.updates {
            self.0.insert(id, Tracked { alive, access });
        }
        self.prune();
    }

    pub(in crate::queue) fn prune(&mut self) {
        self.0.retain(|_, tracked| tracked.alive.strong_count() > 0);
    }

    #[cfg(test)]
    pub(in crate::queue) fn len(&self) -> usize {
        self.0.len()
    }
}
