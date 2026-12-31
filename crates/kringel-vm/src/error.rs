//! Python exceptions inside the engine.

/// The built-in exception types that Kringel can raise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(
    clippy::enum_variant_names,
    reason = "these are the names of the Python classes"
)]
pub enum ErrorKind {
    TypeError,
    NameError,
    UnboundLocalError,
    ZeroDivisionError,
    ValueError,
    RecursionError,
    NotImplementedError,
    BrokenPipeError,
    OSError,
}

impl ErrorKind {
    /// The name of the Python class.
    #[must_use]
    pub const fn class_name(self) -> &'static str {
        match self {
            Self::TypeError => "TypeError",
            Self::NameError => "NameError",
            Self::UnboundLocalError => "UnboundLocalError",
            Self::ZeroDivisionError => "ZeroDivisionError",
            Self::ValueError => "ValueError",
            Self::RecursionError => "RecursionError",
            Self::NotImplementedError => "NotImplementedError",
            Self::BrokenPipeError => "BrokenPipeError",
            Self::OSError => "OSError",
        }
    }
}

/// A Python exception on its way to the code that handles it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Raised {
    pub kind: ErrorKind,
    pub message: String,
}

impl Raised {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}
