//! Pure 4-state resource lifecycle, dependency edge, and local transition error.
use super::ResourceId;
use std::fmt;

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
    Write,
    Read,
    Present,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateError {
    ReadBeforeWrite,
    PresentWithoutWrite,
    AlreadyPresented,
}

impl fmt::Display for StateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for StateError {}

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
            (Self::Empty | Self::Written | Self::Read, Action::Write) => Ok(Self::Written),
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
