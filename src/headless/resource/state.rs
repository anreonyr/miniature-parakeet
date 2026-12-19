//! Pure 4-state resource lifecycle, dependency edge, and local transition error.
use super::ResourceId;
use thiserror::Error;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Access {
    #[default]
    Empty,
    Written,
    Read,
    Presented,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    WriteFull,
    WritePartial,
    Read,
    Present,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum StateError {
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
    pub fn initialized(self) -> bool {
        !matches!(self, Self::Empty)
    }

    pub(crate) fn successor(self, action: Action) -> Result<Self, StateError> {
        match (self, action) {
            (Self::Presented, _) => Err(StateError::AlreadyPresented),
            (Self::Empty | Self::Written | Self::Read, Action::WriteFull) => Ok(Self::Written),
            (Self::Written | Self::Read, Action::WritePartial) => Ok(Self::Written),
            (Self::Empty, Action::WritePartial) => Err(StateError::UninitializedPartialWrite),
            (Self::Written | Self::Read, Action::Read) => Ok(Self::Read),
            (Self::Empty, Action::Read) => Err(StateError::ReadBeforeWrite),
            (Self::Written, Action::Present) => Ok(Self::Presented),
            (Self::Empty | Self::Read, Action::Present) => Err(StateError::PresentWithoutWrite),
        }
    }

    pub(super) fn step(
        self,
        id: ResourceId,
        op: usize,
        action: Action,
    ) -> Result<(Dependency, Self), StateError> {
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
