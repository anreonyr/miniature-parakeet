//! One resource's access history. Intermediate states live only in the planner.
use crate::Access;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct State(Access);

impl State {
    pub(super) const NEW: Self = Self(Access::Undefined);
    pub(super) const FRAME: Self = Self(Access::Acquired);

    pub(super) fn access(self) -> Access {
        self.0
    }

    pub(super) fn initialized(self) -> bool {
        use Access::*;
        match self.0 {
            Undefined | Acquired => false,
            TransferRead | TransferWrite | VertexRead | IndexRead | UniformRead | ShaderRead
            | ColorWrite | DepthWrite | Present | Readback => true,
        }
    }

    // Resource kinds and ranges have already been checked while recording.
    // This rule checks only the predecessor of an access.
    pub(super) fn successor(self, next: Access) -> Option<Self> {
        use Access::*;
        let allowed = match next {
            Undefined | Acquired => false,
            TransferWrite => matches!(
                self.0,
                Undefined
                    | TransferWrite
                    | TransferRead
                    | UniformRead
                    | VertexRead
                    | IndexRead
                    | ShaderRead
            ),
            TransferRead | UniformRead | VertexRead | IndexRead | ShaderRead => {
                self.0 == TransferWrite || self.0 == next
            }
            ColorWrite => matches!(self.0, Undefined | Acquired | ColorWrite | Readback),
            DepthWrite => matches!(self.0, Undefined | DepthWrite),
            Readback => matches!(self.0, ColorWrite | Readback),
            Present => self.0 == ColorWrite,
        };
        allowed.then_some(Self(next))
    }
}
