//! Pure 4-state resource access lifecycle and dependency edge.
use crate::resource::{Action, ResourceId};
use thiserror::Error;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Access {
    #[default]
    Empty,
    Written,
    Read,
    Presented,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum AccessError {
    #[error("resource read before write")]
    ReadBeforeWrite,
    #[error("partial write requires initialized resource")]
    UninitializedPartialWrite,
    #[error("present requires written target")]
    PresentWithoutWrite,
    #[error("resource already presented")]
    AlreadyPresented,
}

/// Access at an operation boundary. op == operation count denotes release to display.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dependency {
    pub id: ResourceId,
    pub op: usize,
    pub from: Access,
    pub to: Access,
}

impl Access {
    pub fn is_initialized(self) -> bool {
        !matches!(self, Self::Empty)
    }

    pub(crate) fn successor(self, action: Action) -> Result<Self, AccessError> {
        match (self, action) {
            (Self::Presented, _) => Err(AccessError::AlreadyPresented),
            (Self::Empty | Self::Written | Self::Read, Action::WriteFull) => Ok(Self::Written),
            (Self::Written | Self::Read, Action::WritePartial) => Ok(Self::Written),
            (Self::Empty, Action::WritePartial) => Err(AccessError::UninitializedPartialWrite),
            (Self::Written | Self::Read, Action::Read) => Ok(Self::Read),
            (Self::Empty, Action::Read) => Err(AccessError::ReadBeforeWrite),
            (Self::Written, Action::Present) => Ok(Self::Presented),
            (Self::Empty | Self::Read, Action::Present) => Err(AccessError::PresentWithoutWrite),
        }
    }

    pub(super) fn step(
        self,
        id: ResourceId,
        op: usize,
        action: Action,
    ) -> Result<(Dependency, Self), AccessError> {
        let next = self.successor(action)?;
        Ok((
            Dependency {
                id,
                op,
                from: self,
                to: next,
            },
            next,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::{Access::*, AccessError};
    use crate::resource::Action;

    #[test]
    fn access_transitions() {
        assert_eq!(
            Empty.successor(Action::Read),
            Err(AccessError::ReadBeforeWrite)
        );
        assert_eq!(
            Empty.successor(Action::WritePartial),
            Err(AccessError::UninitializedPartialWrite)
        );
        let written = Empty.successor(Action::WriteFull).unwrap();
        assert_eq!(written.successor(Action::WritePartial), Ok(Written));
        assert_eq!(written.successor(Action::Read), Ok(Read));
        assert!(!Empty.is_initialized());
        assert_eq!(
            Empty.successor(Action::Present),
            Err(AccessError::PresentWithoutWrite)
        );
        let shown = Empty
            .successor(Action::WriteFull)
            .unwrap()
            .successor(Action::Present)
            .unwrap();
        assert!(shown.is_initialized());
        assert_eq!(shown, Presented);
        assert_eq!(
            shown.successor(Action::WriteFull),
            Err(AccessError::AlreadyPresented)
        );
    }
}
