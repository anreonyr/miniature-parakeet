//! Pure 2-state recording machine for one resource in one encoder.
use crate::resource::Action;
use thiserror::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::command) enum RecordingEvent {
    Use(Action),
    Upload,
    Barrier,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Recording {
    #[default]
    Ready,
    Pending,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum RecordingError {
    #[error("previous upload needs barrier")]
    PreviousUploadNeedsBarrier,
    #[error("missing barrier before use")]
    MissingBarrierBeforeUse,
    #[error("no pending upload for barrier")]
    NoPendingUpload,
    #[error("unfinished upload at command buffer completion")]
    UnfinishedUpload,
    #[error("conflicting accesses to the same resource in one operation")]
    ConflictingUse,
}

impl Recording {
    pub(super) fn successor(self, event: RecordingEvent) -> Result<(Self, Action), RecordingError> {
        use RecordingEvent::*;
        match (self, event) {
            (Self::Ready, Use(action)) => Ok((Self::Ready, action)),
            (Self::Ready, Upload) => Ok((Self::Pending, Action::WriteFull)),
            (Self::Pending, Barrier) => Ok((Self::Ready, Action::Read)),
            (Self::Ready, Barrier) => Err(RecordingError::NoPendingUpload),
            (Self::Pending, Upload) => Err(RecordingError::PreviousUploadNeedsBarrier),
            (Self::Pending, Use(_)) => Err(RecordingError::MissingBarrierBeforeUse),
        }
    }

    pub(super) fn finish(self) -> Result<(), RecordingError> {
        match self {
            Self::Ready => Ok(()),
            Self::Pending => Err(RecordingError::UnfinishedUpload),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::Access;

    #[test]
    fn recording_transitions() {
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
            candidate: Option<Access>,
        }

        for initialized in [false, true] {
            let initial = if initialized {
                Access::Empty
                    .successor(Action::WriteFull)
                    .unwrap()
                    .successor(Action::Read)
                    .unwrap()
            } else {
                Access::Empty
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
                        assert_eq!(access.is_initialized(), initialized || current.writes);
                        let expected = if initialized || current.writes {
                            Access::Read
                        } else {
                            Access::Empty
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
}
