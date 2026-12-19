//! Pure lifecycle state machine for a surface lease, independent of Display and Completion.
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum LeaseError {
    #[error("presenter is busy")]
    Busy,
    #[error("presenter is closed")]
    Closed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Lease {
    #[default]
    Idle,
    Acquired,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LeaseEvent {
    Acquire,
    Release,
    Close { gpu_done: bool },
}

impl Lease {
    pub(super) const START: Self = Self::Idle;

    pub(super) fn is_closed(self) -> bool {
        matches!(self, Self::Closed)
    }

    pub(super) fn successor(self, event: LeaseEvent) -> Result<Self, LeaseError> {
        use Lease::*;
        use LeaseEvent::*;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lease_transitions() {
        let idle = Lease::START;
        assert!(!idle.is_closed());
        assert_eq!(idle.successor(LeaseEvent::Release), Ok(Lease::Idle));
        assert_eq!(
            idle.successor(LeaseEvent::Close { gpu_done: false }),
            Err(LeaseError::Busy)
        );

        let acquired = idle.successor(LeaseEvent::Acquire).unwrap();
        assert_eq!(
            acquired.successor(LeaseEvent::Acquire),
            Err(LeaseError::Busy)
        );
        assert_eq!(
            acquired.successor(LeaseEvent::Close { gpu_done: false }),
            Err(LeaseError::Busy)
        );
        assert_eq!(
            acquired.successor(LeaseEvent::Close { gpu_done: true }),
            Err(LeaseError::Busy)
        );

        let released = acquired.successor(LeaseEvent::Release).unwrap();
        assert_eq!(released, Lease::Idle);

        let closed = released
            .successor(LeaseEvent::Close { gpu_done: true })
            .unwrap();
        assert!(closed.is_closed());
        assert_eq!(
            closed.successor(LeaseEvent::Acquire),
            Err(LeaseError::Closed)
        );
        assert_eq!(closed.successor(LeaseEvent::Release), Ok(Lease::Closed));
        assert_eq!(
            closed.successor(LeaseEvent::Close { gpu_done: false }),
            Ok(Lease::Closed)
        );
    }
}
