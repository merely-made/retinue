use core::fmt;

use crate::control::Response;

#[derive(Clone, PartialEq, Eq)]
pub enum Transition {
    Changed(Response),
    Replayed(Response),
}

impl Transition {
    pub(super) const fn changed(response: Response) -> Self {
        Self::Changed(response)
    }

    pub(super) const fn replayed(response: Response) -> Self {
        Self::Replayed(response)
    }

    pub const fn is_changed(&self) -> bool {
        matches!(self, Self::Changed(_))
    }

    pub const fn response(&self) -> &Response {
        match self {
            Self::Changed(response) | Self::Replayed(response) => response,
        }
    }

    pub fn into_response(self) -> Response {
        match self {
            Self::Changed(response) | Self::Replayed(response) => response,
        }
    }
}

impl fmt::Debug for Transition {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Changed(response) => formatter.debug_tuple("Changed").field(response).finish(),
            Self::Replayed(response) => formatter.debug_tuple("Replayed").field(response).finish(),
        }
    }
}
