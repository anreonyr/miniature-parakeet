use super::{
    recording::{Recording, RecordingError, RecordingEvent},
    state::{Access::*, Action, StateError},
    Resource, Resources,
};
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
    let (pending, write_action) = Recording::default()
        .successor(RecordingEvent::Upload)
        .unwrap();
    assert_eq!(pending.finish(), Err(RecordingError::UnfinishedUpload));
    assert_eq!(
        pending.successor(RecordingEvent::Use(Action::Read)),
        Err(RecordingError::MissingBarrierBeforeUse)
    );
    assert_eq!(
        pending.successor(RecordingEvent::Upload),
        Err(RecordingError::PreviousUploadNeedsBarrier)
    );
    let (ready, read_action) = pending.successor(RecordingEvent::Barrier).unwrap();
    assert!(ready.finish().is_ok());
    assert_eq!(
        ready.successor(RecordingEvent::Barrier),
        Err(RecordingError::NoPendingUpload)
    );
    assert_eq!(write_action, Action::WriteFull);
    assert_eq!(read_action, Action::Read);

    assert_eq!(
        Empty.successor(Action::Read),
        Err(StateError::ReadBeforeWrite)
    );
    assert_eq!(
        Empty.successor(Action::WritePartial),
        Err(StateError::UninitializedPartialWrite)
    );
    let written = Empty.successor(write_action).unwrap();
    assert_eq!(written.successor(Action::WritePartial), Ok(Written));
    assert_eq!(written.successor(read_action), Ok(Read));
    assert!(!Empty.initialized());
    assert_eq!(
        Empty.successor(Action::Present),
        Err(StateError::PresentWithoutWrite)
    );
    let shown = Empty
        .successor(Action::WriteFull)
        .unwrap()
        .successor(Action::Present)
        .unwrap();
    assert!(shown.initialized());
    assert_eq!(shown, Presented);
    assert_eq!(
        shown.successor(Action::WriteFull),
        Err(StateError::AlreadyPresented)
    );
}

#[test]
fn partial_draw_is_not_recorded() -> Result<(), Box<dyn std::error::Error>> {
    let owner = Rc::new(());
    let make = || Resource::create(&owner, Rc::new(()));
    let (src, vertices, indices) = (make(), make(), make());
    let mut write = Resources::default();
    write.step(&src, 0, RecordingEvent::Use(Action::WriteFull))?;
    write.prepare()?.commit();

    let mut recording = Resources::default();
    recording.step_all(
        0,
        [
            (&indices, RecordingEvent::Upload),
            (&src, RecordingEvent::Use(Action::Read)),
        ],
    )?;
    let reads = [
        (&vertices, RecordingEvent::Use(Action::Read)),
        (&indices, RecordingEvent::Use(Action::Read)),
    ];
    assert_eq!(
        recording.step_all(1, reads).err(),
        Some(RecordingError::MissingBarrierBeforeUse)
    );
    recording.step(&indices, 2, RecordingEvent::Barrier)?;
    recording.finish()?;
    let prepared = recording.prepare()?;
    assert!(!prepared.plan().iter().any(|d| d.id == vertices.id()));
    drop(prepared);
    assert_eq!(indices.last(), Empty);
    assert_eq!(src.last(), Written);
    Ok(())
}

#[test]
fn single_resource_transition_publishes_only_on_commit() {
    let owner = Rc::new(());
    let color = Resource::create(&owner, Rc::new(()));
    assert_eq!(
        color.transition(0, Action::Read).err(),
        Some(StateError::ReadBeforeWrite)
    );
    let (dep, update) = color.transition(0, Action::WriteFull).unwrap();
    assert_eq!((dep.from, dep.to), (Empty, Written));
    assert_eq!(color.last(), Empty);
    update.commit();
    assert_eq!(color.last(), Written);

    let (dep, update) = color.transition(0, Action::Read).unwrap();
    assert_eq!((dep.from, dep.to), (Written, Read));
    drop(update);
    assert_eq!(color.last(), Written);
}

#[test]
fn step_all_handles_duplicate_reads_and_commutative_conflicts(
) -> Result<(), Box<dyn std::error::Error>> {
    let owner = Rc::new(());
    let tex = Resource::create(&owner, Rc::new(()));
    let buf = Resource::create(&owner, Rc::new(()));

    let mut init = Resources::default();
    init.step(&tex, 0, RecordingEvent::Use(Action::WriteFull))?;
    init.step(&buf, 0, RecordingEvent::Use(Action::WriteFull))?;
    init.prepare()?.commit();

    let mut recording = Resources::default();
    recording.step_all(
        0,
        [
            (&tex, RecordingEvent::Use(Action::Read)),
            (&tex, RecordingEvent::Use(Action::Read)),
        ],
    )?;
    assert_eq!(
        recording
            .step_all(
                1,
                [
                    (&buf, RecordingEvent::Use(Action::Read)),
                    (&buf, RecordingEvent::Upload),
                ],
            )
            .err(),
        Some(RecordingError::ConflictingUse)
    );
    assert_eq!(
        recording
            .step_all(
                1,
                [
                    (&buf, RecordingEvent::Upload),
                    (&buf, RecordingEvent::Use(Action::Read)),
                ],
            )
            .err(),
        Some(RecordingError::ConflictingUse)
    );
    recording.finish()?;
    let prepared = recording.prepare()?;
    assert_eq!(prepared.plan().len(), 1);
    assert_eq!(prepared.plan()[0].id, tex.id());
    assert_eq!(prepared.plan()[0].to, Read);
    Ok(())
}

// Explore the product of the original 0.3.0 summary and the reduced 4-state transitions.
#[test]
fn upload_and_read_equivalence() {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct Pair {
        needs_input: bool,
        writes: bool,
        pending: bool,
        recording: Recording,
        candidate: Option<super::state::Access>,
    }

    for initialized in [false, true] {
        let initial = if initialized {
            Empty
                .successor(Action::WriteFull)
                .unwrap()
                .successor(Action::Read)
                .unwrap()
        } else {
            Empty
        };
        let mut seen = vec![Pair {
            needs_input: false,
            writes: false,
            pending: false,
            recording: Recording::default(),
            candidate: Some(initial),
        }];
        let mut cursor = 0;
        while cursor < seen.len() {
            let current = seen[cursor];
            cursor += 1;
            assert_eq!(current.recording.finish().is_ok(), !current.pending);
            if !current.pending {
                let accepted = !current.needs_input || initialized;
                assert_eq!(current.candidate.is_some(), accepted);
                if let Some(access) = current.candidate {
                    assert_eq!(access.initialized(), initialized || current.writes);
                    let expected = if initialized || current.writes {
                        Read
                    } else {
                        Empty
                    };
                    assert_eq!(access, expected);
                }
            }
            for event in [
                RecordingEvent::Upload,
                RecordingEvent::Barrier,
                RecordingEvent::Use(Action::Read),
            ] {
                let mut next = current;
                let legal = match event {
                    RecordingEvent::Use(_) => {
                        next.needs_input |= !next.writes;
                        !current.pending
                    }
                    RecordingEvent::Upload => {
                        next.pending = true;
                        next.writes = true;
                        !current.pending
                    }
                    RecordingEvent::Barrier => {
                        next.pending = false;
                        current.pending
                    }
                };
                let result = current.recording.successor(event);
                assert_eq!(result.is_ok(), legal);
                if let Ok((recording, action)) = result {
                    next.recording = recording;
                    next.candidate = current.candidate.and_then(|s| s.successor(action).ok());
                    if !seen.contains(&next) {
                        seen.push(next);
                    }
                }
            }
        }
    }
}
