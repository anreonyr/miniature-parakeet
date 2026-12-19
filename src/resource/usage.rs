//! Per-command use of resources. A trace keeps its resource alive even if empty.
use super::{
    recording::{Event, Recording},
    Resource, ResourceId, Update,
};
use crate::{require, Access, Dependency, Result};
use std::collections::HashMap;

struct Entry {
    resource: Resource,
    trace: Vec<(usize, Recording)>,
}

impl Entry {
    fn current(&self) -> Recording {
        self.trace
            .last()
            .map_or(Recording::START, |&(_, state)| state)
    }

    fn plan(self, dependencies: &mut Vec<Dependency>) -> Result<Update> {
        let accesses = self.trace.into_iter().map(|(op, step)| (op, step.access()));
        self.resource.plan(accesses, dependencies)
    }
}

#[derive(Default)]
pub(crate) struct Resources(HashMap<ResourceId, Entry>);

impl Resources {
    fn entry(&mut self, resource: &Resource) -> &mut Entry {
        self.0.entry(resource.id()).or_insert_with(|| Entry {
            resource: resource.clone(),
            trace: Vec::new(),
        })
    }

    fn successor(&self, resource: &Resource, event: Event) -> Result<Recording> {
        self.0
            .get(&resource.id())
            .map_or(Recording::START, Entry::current)
            .successor(event)
    }

    fn append(&mut self, resource: &Resource, op: usize, next: Recording) {
        let trace = &mut self.entry(resource).trace;
        if trace.last() != Some(&(op, next)) {
            trace.push((op, next));
        }
    }

    pub(crate) fn keep(&mut self, resource: &Resource) {
        self.entry(resource);
    }

    pub(crate) fn record(&mut self, resource: &Resource, op: usize, access: Access) -> Result<()> {
        let next = self.successor(resource, Event::Use(access))?;
        self.append(resource, op, next);
        Ok(())
    }

    pub(crate) fn upload(
        &mut self,
        src: &Resource,
        dst: &Resource,
        op: usize,
        destination: Access,
    ) -> Result<()> {
        let target = self.successor(dst, Event::Upload(destination))?;
        self.record(src, op, Access::TransferRead)?;
        self.append(dst, op, target);
        Ok(())
    }

    pub(crate) fn barrier(
        &mut self,
        resource: &Resource,
        op: usize,
        destination: Access,
    ) -> Result<()> {
        let next = self.successor(resource, Event::Barrier(destination))?;
        self.append(resource, op, next);
        Ok(())
    }

    pub(crate) fn draw<'a>(
        &mut self,
        op: usize,
        reads: impl IntoIterator<Item = (&'a Resource, Access)>,
    ) -> Result<()> {
        // A rejected draw must leave no partial reads, including earlier inputs.
        let steps = reads
            .into_iter()
            .map(|(resource, access)| {
                let next = self.successor(resource, Event::Use(access))?;
                Ok((resource, next))
            })
            .collect::<Result<Vec<_>>>()?;
        for (resource, next) in steps {
            self.append(resource, op, next);
        }
        Ok(())
    }

    pub(crate) fn finish(&self) -> Result<()> {
        require(
            self.0.values().all(|entry| entry.current().can_finish()),
            "missing barrier",
        )
    }

    pub(crate) fn prepare(self) -> Result<Prepared> {
        let mut plan = Vec::new();
        let updates = self
            .0
            .into_values()
            .map(|entry| entry.plan(&mut plan))
            .collect::<Result<Vec<_>>>()?;
        plan.sort_by_key(|dep| dep.op);
        Ok(Prepared { plan, updates })
    }
}

/// Consumed only after acceptance. Dropping the plan publishes nothing.
pub(crate) struct Prepared {
    plan: Vec<Dependency>,
    updates: Vec<Update>,
}

impl Prepared {
    pub(crate) fn plan(&self) -> &[Dependency] {
        &self.plan
    }

    pub(crate) fn commit(self) -> Vec<Resource> {
        self.updates.into_iter().map(Update::commit).collect()
    }
}
