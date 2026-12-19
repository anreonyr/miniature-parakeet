//! Pure 2-state recording machine for one resource in one encoder.
use super::state::Action;
use thiserror::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RecordingEvent {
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
