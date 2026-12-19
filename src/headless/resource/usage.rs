//! Per-command use of resources. A trace keeps its resource alive even if empty.
use super::{
    recording::{Recording, RecordingError, RecordingEvent},
    state::{Action, Dependency, StateError},
    Resource, ResourceId, Update,
};
use std::collections::HashMap;

struct Entry {
    resource: Resource,
    current: Recording,
    trace: Vec<(usize, Action)>,
}

impl Entry {
    fn new(resource: Resource) -> Self {
        Self {
            resource,
            current: Recording::default(),
            trace: Vec::new(),
        }
    }

    fn plan(self, dependencies: &mut Vec<Dependency>) -> Result<Update, StateError> {
        self.resource.plan(self.trace.into_iter(), dependencies)
    }
}

#[derive(Default)]
pub(crate) struct Resources(HashMap<ResourceId, Entry>);

impl Resources {
    fn entry(&mut self, resource: &Resource) -> &mut Entry {
        self.0
            .entry(resource.id())
            .or_insert_with(|| Entry::new(resource.clone()))
    }

    fn current(&self, resource: &Resource) -> Recording {
        self.0
            .get(&resource.id())
            .map_or_else(Recording::default, |entry| entry.current)
    }

    fn append(&mut self, resource: &Resource, op: usize, next: Recording, action: Action) {
        let entry = self.entry(resource);
        entry.current = next;
        if entry.trace.last() != Some(&(op, action)) {
            entry.trace.push((op, action));
        }
    }

    pub(crate) fn keep(&mut self, resource: &Resource) {
        self.entry(resource);
    }

    /// Pure successor calculation for a concurrent batch of resource events.
    /// Merges duplicate reads and rejects any other same-resource collision
    /// regardless of event order without mutating `self`.
    pub(crate) fn plan_steps<'a>(
        &self,
        events: impl IntoIterator<Item = (&'a Resource, RecordingEvent)>,
    ) -> Result<StepPlan, RecordingError> {
        let mut merged: Vec<(&'a Resource, RecordingEvent)> = Vec::new();
        for (resource, event) in events {
            let id = resource.id();
            if let Some((_, existing)) = merged.iter().find(|(seen, _)| seen.id() == id) {
                if *existing == RecordingEvent::Use(Action::Read)
                    && event == RecordingEvent::Use(Action::Read)
                {
                    continue;
                }
                return Err(RecordingError::ConflictingUse);
            }
            merged.push((resource, event));
        }
        let mut steps: Vec<(Resource, Recording, Action)> = Vec::with_capacity(merged.len());
        for (resource, event) in merged {
            let (next, action) = self.current(resource).successor(event)?;
            steps.push((resource.clone(), next, action));
        }
        Ok(StepPlan(steps))
    }

    /// Infallible write-back for a validated `StepPlan`.
    pub(crate) fn apply_steps(&mut self, op: usize, plan: StepPlan) {
        for (resource, next, action) in plan.0 {
            self.append(&resource, op, next, action);
        }
    }

    #[cfg(test)]
    pub(crate) fn step(
        &mut self,
        resource: &Resource,
        op: usize,
        event: RecordingEvent,
    ) -> Result<(), RecordingError> {
        let plan = self.plan_steps([(resource, event)])?;
        self.apply_steps(op, plan);
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn step_all<'a>(
        &mut self,
        op: usize,
        events: impl IntoIterator<Item = (&'a Resource, RecordingEvent)>,
    ) -> Result<(), RecordingError> {
        let plan = self.plan_steps(events)?;
        self.apply_steps(op, plan);
        Ok(())
    }

    pub(crate) fn finish(&self) -> Result<(), RecordingError> {
        for entry in self.0.values() {
            entry.current.finish()?;
        }
        Ok(())
    }

    pub(crate) fn prepare(self) -> Result<Prepared, StateError> {
        let mut plan = Vec::new();
        let updates = self
            .0
            .into_values()
            .map(|entry| entry.plan(&mut plan))
            .collect::<Result<Vec<_>, _>>()?;
        plan.sort_by_key(|dep| dep.op);
        Ok(Prepared { plan, updates })
    }
}

/// Validated local recording transitions ready for infallible write-back.
pub(crate) struct StepPlan(Vec<(Resource, Recording, Action)>);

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
