//! Pure 2-state recording machine for one resource in one encoder.
use super::state::Action;
use std::fmt;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordingError {
    PreviousUploadNeedsBarrier,
    MissingBarrierBeforeUse,
    NoPendingUpload,
    UnfinishedUpload,
}

impl fmt::Display for RecordingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for RecordingError {}

impl Recording {
    pub(super) fn successor(self, event: RecordingEvent) -> Result<(Self, Action), RecordingError> {
        use RecordingEvent::*;
        match (self, event) {
            (Self::Ready, Use(action)) => Ok((Self::Ready, action)),
            (Self::Ready, Upload) => Ok((Self::Pending, Action::Write)),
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
