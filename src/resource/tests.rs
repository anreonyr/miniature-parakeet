use super::{
    recording::{Event, Recording},
    state::State,
    Resource, Resources,
};
use crate::{Access::*, Result};
use std::rc::Rc;

#[test]
fn identity_belongs_to_the_logical_record() {
    let owner = Rc::new(());
    let native = Rc::new(());
    let first = Resource::create(&owner, native.clone());
    let second = Resource::create(&owner, native.clone());
    assert_eq!(first.id(), first.clone().id());
    assert_ne!(first.id(), second.id());

    let mut batch = Resources::default();
    batch.keep(&first);
    batch.keep(&first.clone());
    batch.keep(&second);
    let plan = batch.prepare().unwrap();
    assert!(plan.plan().is_empty());
    let weak = Rc::downgrade(&native);
    let id = first.id();
    drop((first, second, native));
    let retained = plan.commit();
    assert_eq!(retained.len(), 2);
    assert!(retained.iter().any(|r| r.id() == id));
    assert!(weak.upgrade().is_some());
    drop(retained);
    assert!(weak.upgrade().is_none());
}

#[test]
fn independent_local_transitions() {
    let start = Recording::START;
    let pending = start.successor(Event::Upload(VertexRead)).unwrap();
    assert!(!pending.can_finish());
    assert!(pending.successor(Event::Use(VertexRead)).is_err());
    assert!(pending.successor(Event::Barrier(IndexRead)).is_err());
    assert!(pending.successor(Event::Upload(VertexRead)).is_err());
    let ready = pending.successor(Event::Barrier(VertexRead)).unwrap();
    assert!(ready.can_finish());
    assert!(ready.successor(Event::Barrier(VertexRead)).is_err());
    assert_eq!(pending.access(), TransferWrite);
    assert_eq!(ready.access(), VertexRead);
    assert!(State::NEW.successor(VertexRead).is_none());
    let written = State::NEW.successor(pending.access()).unwrap();
    assert_eq!(
        written.successor(ready.access()).unwrap().access(),
        VertexRead
    );
    assert!(!State::FRAME.initialized());
    assert!(State::FRAME.successor(Present).is_none());
    let shown = State::FRAME
        .successor(ColorWrite)
        .unwrap()
        .successor(Present)
        .unwrap();
    assert!(shown.initialized());
    assert!(shown.successor(ColorWrite).is_none());
}

#[test]
fn partial_draw_is_not_recorded() -> Result<()> {
    let owner = Rc::new(());
    let make = || Resource::create(&owner, Rc::new(()));
    let (src, vertices, indices) = (make(), make(), make());
    let mut write = Resources::default();
    write.record(&src, 0, TransferWrite)?;
    write.prepare()?.commit();
    let mut recording = Resources::default();
    recording.upload(&src, &indices, 0, IndexRead)?;
    let reads = [(&vertices, VertexRead), (&indices, IndexRead)];
    assert!(recording.draw(1, reads).is_err());
    recording.barrier(&indices, 2, IndexRead)?;
    recording.finish()?;
    let prepared = recording.prepare()?;
    assert!(!prepared.plan().iter().any(|d| d.id == vertices.id()));
    drop(prepared);
    assert_eq!(indices.last(), Undefined);
    assert_eq!(src.last(), TransferWrite);
    Ok(())
}

// Explore the product of the original 0.3.0 summary and the new transitions.
// Histories with the same two states have identical future behavior.
#[test]
fn upload_and_read_equivalence() {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct Pair {
        needs_input: bool,
        writes: bool,
        pending: bool,
        recording: Recording,
        candidate: Option<State>,
    }

    for read in [VertexRead, IndexRead, ShaderRead] {
        for initialized in [false, true] {
            let initial = if initialized {
                State::NEW
                    .successor(TransferWrite)
                    .unwrap()
                    .successor(read)
                    .unwrap()
            } else {
                State::NEW
            };
            let mut seen = vec![Pair {
                needs_input: false,
                writes: false,
                pending: false,
                recording: Recording::START,
                candidate: Some(initial),
            }];
            let mut cursor = 0;
            while cursor < seen.len() {
                let current = seen[cursor];
                cursor += 1;
                assert_eq!(current.recording.can_finish(), !current.pending);
                if !current.pending {
                    let accepted = !current.needs_input || initialized;
                    assert_eq!(current.candidate.is_some(), accepted);
                    if let Some(state) = current.candidate {
                        assert_eq!(state.initialized(), initialized || current.writes);
                        let expected = if initialized || current.writes {
                            read
                        } else {
                            Undefined
                        };
                        assert_eq!(state.access(), expected);
                    }
                }
                for event in [Event::Upload(read), Event::Barrier(read), Event::Use(read)] {
                    let mut next = current;
                    let legal = match event {
                        Event::Use(_) => {
                            next.needs_input |= !next.writes;
                            !current.pending
                        }
                        Event::Upload(_) => {
                            next.pending = true;
                            next.writes = true;
                            !current.pending
                        }
                        Event::Barrier(_) => {
                            next.pending = false;
                            current.pending
                        }
                    };
                    let result = current.recording.successor(event);
                    assert_eq!(result.is_ok(), legal);
                    if let Ok(step) = result {
                        next.recording = step;
                        next.candidate = current.candidate.and_then(|s| s.successor(step.access()));
                        if !seen.contains(&next) {
                            seen.push(next);
                        }
                    }
                }
            }
            eprintln!("{read:?}, initialized={initialized}: {} pairs", seen.len());
        }
    }
}
