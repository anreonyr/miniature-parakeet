//! Pure lifecycle state machine for a surface lease, independent of Display and Completion.
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeaseError {
    Busy,
    Closed,
}

impl fmt::Display for LeaseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for LeaseError {}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Lease {
    #[default]
    Idle,
    Acquired,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SurfaceEvent {
    Acquire,
    Release,
    Close { gpu_done: bool },
}

impl Lease {
    pub(super) const START: Self = Self::Idle;

    pub(super) fn is_closed(self) -> bool {
        matches!(self, Self::Closed)
    }

    pub(super) fn successor(self, event: SurfaceEvent) -> Result<Self, LeaseError> {
        use Lease::*;
        use SurfaceEvent::*;
        match (self, event) {
            (Idle, Acquire) => Ok(Acquired),
            (Acquired, Acquire) => Err(LeaseError::Busy),
            (Closed, Acquire) => Err(LeaseError::Closed),
            (Acquired, Release) => Ok(Idle),
            (Idle | Closed, Release) => Ok(self),
            (Closed, Close { .. }) => Ok(Closed),
            (Idle, Close { gpu_done: true }) => Ok(Closed),
            (Idle, Close { gpu_done: false }) | (Acquired, Close { .. }) => Err(LeaseError::Busy),
        }
    }
}
