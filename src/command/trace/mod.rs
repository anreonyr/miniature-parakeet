//! Per-command recording trace. Purely tracks `Recording` state and kept handles,
//! with zero knowledge of published execution `Access`.
mod recording;

use crate::resource::{Action, Resource, ResourceId};
use recording::Recording;
pub use recording::RecordingError;
pub(in crate::command) use recording::RecordingEvent;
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
}

#[derive(Default)]
pub(crate) struct Trace(HashMap<ResourceId, Entry>);

impl Trace {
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

    pub(in crate::command) fn keep(&mut self, resource: &Resource) {
        self.entry(resource);
    }

    /// Atomically validates and records a concurrent batch of resource events.
    /// Merges duplicate reads and rejects any other same-resource collision
    /// regardless of event order without mutating `self`.
    pub(in crate::command) fn record<'a>(
        &mut self,
        op: usize,
        events: impl IntoIterator<Item = (&'a Resource, RecordingEvent)>,
    ) -> Result<(), RecordingError> {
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
        for (resource, next, action) in steps {
            self.append(&resource, op, next, action);
        }
        Ok(())
    }

    pub(in crate::command) fn finish(&self) -> Result<(), RecordingError> {
        for entry in self.0.values() {
            entry.current.finish()?;
        }
        Ok(())
    }

    pub(crate) fn entries(&self) -> impl Iterator<Item = (&Resource, &[(usize, Action)])> {
        self.0
            .values()
            .map(|entry| (&entry.resource, entry.trace.as_slice()))
    }

    pub(crate) fn into_resources(self) -> Vec<Resource> {
        self.0.into_values().map(|entry| entry.resource).collect()
    }
}
