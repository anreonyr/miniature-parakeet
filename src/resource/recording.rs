//! State of one resource in one recording. It cannot observe other encoders.
use crate::{Access, Error, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Event {
    Use(Access),
    Upload(Access),
    Barrier(Access),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Recording {
    Ready(Access),
    Pending(Access),
}

impl Recording {
    pub(super) const START: Self = Self::Ready(Access::Undefined);

    pub(super) fn successor(self, event: Event) -> Result<Self> {
        use Event::*;
        match (self, event) {
            (Self::Ready(_), Use(access)) => Ok(Self::Ready(access)),
            (Self::Ready(_), Upload(to)) => Ok(Self::Pending(to)),
            (Self::Pending(expected), Barrier(to)) if expected == to => Ok(Self::Ready(to)),
            (_, Barrier(_)) => Err(Error::Invalid("no matching transfer")),
            (Self::Pending(_), Upload(_)) => Err(Error::Invalid("previous transfer needs barrier")),
            (Self::Pending(_), Use(_)) => Err(Error::Invalid("missing barrier before draw")),
        }
    }

    pub(super) fn can_finish(self) -> bool {
        matches!(self, Self::Ready(_))
    }

    pub(super) fn access(self) -> Access {
        match self {
            Self::Ready(access) => access,
            Self::Pending(_) => Access::TransferWrite,
        }
    }
}
