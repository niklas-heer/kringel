//! Python exceptions, and how a program ends early.

use std::error::Error;
use std::fmt;

/// The built-in exception types of Python that Kringel knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(
    clippy::enum_variant_names,
    reason = "these are the names of the Python classes"
)]
pub enum ErrorKind {
    ArithmeticError,
    AssertionError,
    AttributeError,
    BaseException,
    BrokenPipeError,
    BufferError,
    EOFError,
    Exception,
    FloatingPointError,
    GeneratorExit,
    ImportError,
    IndexError,
    KeyError,
    KeyboardInterrupt,
    LookupError,
    MemoryError,
    ModuleNotFoundError,
    NameError,
    NotImplementedError,
    OSError,
    OverflowError,
    RecursionError,
    RuntimeError,
    StopAsyncIteration,
    StopIteration,
    SystemExit,
    TypeError,
    UnboundLocalError,
    UnicodeDecodeError,
    UnicodeEncodeError,
    UnicodeError,
    ValueError,
    ZeroDivisionError,
}

impl ErrorKind {
    /// The name of the Python class.
    #[must_use]
    pub const fn class_name(self) -> &'static str {
        match self {
            Self::ArithmeticError => "ArithmeticError",
            Self::AssertionError => "AssertionError",
            Self::AttributeError => "AttributeError",
            Self::BaseException => "BaseException",
            Self::BrokenPipeError => "BrokenPipeError",
            Self::BufferError => "BufferError",
            Self::EOFError => "EOFError",
            Self::Exception => "Exception",
            Self::FloatingPointError => "FloatingPointError",
            Self::GeneratorExit => "GeneratorExit",
            Self::ImportError => "ImportError",
            Self::IndexError => "IndexError",
            Self::KeyError => "KeyError",
            Self::KeyboardInterrupt => "KeyboardInterrupt",
            Self::LookupError => "LookupError",
            Self::MemoryError => "MemoryError",
            Self::ModuleNotFoundError => "ModuleNotFoundError",
            Self::NameError => "NameError",
            Self::NotImplementedError => "NotImplementedError",
            Self::OSError => "OSError",
            Self::OverflowError => "OverflowError",
            Self::RecursionError => "RecursionError",
            Self::RuntimeError => "RuntimeError",
            Self::StopAsyncIteration => "StopAsyncIteration",
            Self::StopIteration => "StopIteration",
            Self::SystemExit => "SystemExit",
            Self::TypeError => "TypeError",
            Self::UnboundLocalError => "UnboundLocalError",
            Self::UnicodeDecodeError => "UnicodeDecodeError",
            Self::UnicodeEncodeError => "UnicodeEncodeError",
            Self::UnicodeError => "UnicodeError",
            Self::ValueError => "ValueError",
            Self::ZeroDivisionError => "ZeroDivisionError",
        }
    }
}

/// Why a program did not run to its end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunError {
    /// The program raised an exception and did not handle it.
    Python(PythonError),
    /// A [`StopHandle`](crate::StopHandle) stopped the program.
    Stopped,
}

impl fmt::Display for RunError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Python(error) => error.fmt(formatter),
            Self::Stopped => write!(formatter, "the program was stopped"),
        }
    }
}

impl Error for RunError {}

/// A Python exception that a program did not handle.
///
/// It displays like in `CPython`, without the source lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PythonError {
    pub kind: ErrorKind,
    pub message: String,
    /// The calls that led to the error. The outermost one comes first.
    pub traceback: Vec<TraceEntry>,
}

/// One running function in a traceback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceEntry {
    pub file: String,
    pub line: u32,
    pub function: String,
}

/// Equal lines after this many are only counted.
const MAX_EQUAL_LINES: usize = 3;

impl fmt::Display for PythonError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(formatter, "Traceback (most recent call last):")?;
        for equal in self.traceback.chunk_by(|left, right| left == right) {
            for entry in equal.iter().take(MAX_EQUAL_LINES) {
                writeln!(formatter, "{entry}")?;
            }
            let more = equal.len().saturating_sub(MAX_EQUAL_LINES);
            if more > 0 {
                let times = if more == 1 { "time" } else { "times" };
                writeln!(formatter, "  [Previous line repeated {more} more {times}]")?;
            }
        }
        write!(formatter, "{}", self.kind.class_name())?;
        if !self.message.is_empty() {
            write!(formatter, ": {}", self.message)?;
        }
        Ok(())
    }
}

impl Error for PythonError {}

impl fmt::Display for TraceEntry {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            file,
            line,
            function,
        } = self;
        write!(formatter, "  File \"{file}\", line {line}, in {function}")
    }
}

/// Why Rust code ends early. It passes through built-in code like any error.
///
/// Built-in code creates errors with the functions below and asks with [`Raised::is`].
/// It does not need to look inside.
//
// The box makes a `Result<Value, Raised>` fit into two processor registers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Raised {
    /// A Python exception on its way to the code that handles it. The traceback has
    /// only the functions that the exception has left already.
    Error(Box<PythonError>),
    /// Somebody wants to stop the program. Never treat this like an exception that the
    /// program can handle.
    Stopped,
}

impl Raised {
    #[cold]
    #[inline(never)]
    fn error(kind: ErrorKind, message: String) -> Self {
        Self::Error(Box::new(PythonError {
            kind,
            message,
            traceback: Vec::new(),
        }))
    }

    #[cold]
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self::error(kind, message.into())
    }

    #[cold]
    pub fn type_error(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::TypeError, message)
    }

    #[cold]
    pub fn value_error(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::ValueError, message)
    }

    #[cold]
    pub fn attribute_error(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::AttributeError, message)
    }

    /// `CPython` gives this error no message either.
    #[cold]
    pub fn memory_error() -> Self {
        Self::new(ErrorKind::MemoryError, "")
    }

    #[cold]
    pub fn recursion_error() -> Self {
        Self::new(
            ErrorKind::RecursionError,
            "maximum recursion depth exceeded",
        )
    }

    /// The error for something that Python has and Kringel does not have yet.
    #[cold]
    pub fn not_supported(feature: &str) -> Self {
        Self::new(
            ErrorKind::NotImplementedError,
            format!("{feature} is not supported yet"),
        )
    }

    /// The error for a register that was never set. The compiler never creates a program
    /// that leads to it, but a damaged file can.
    #[cold]
    pub fn unset() -> Self {
        Self::type_error("a value of type 'unset' cannot be used")
    }

    /// Whether this is an exception of exactly this kind. A request to stop is none, so
    /// code that handles only what it asked for never swallows one.
    pub fn is(&self, kind: ErrorKind) -> bool {
        matches!(self, Self::Error(error) if error.kind == kind)
    }
}

impl From<Raised> for RunError {
    fn from(raised: Raised) -> Self {
        match raised {
            Raised::Error(error) => Self::Python(*error),
            Raised::Stopped => Self::Stopped,
        }
    }
}

/// Lets tests read `kind` and `message` directly.
#[cfg(test)]
impl std::ops::Deref for Raised {
    type Target = PythonError;

    fn deref(&self) -> &PythonError {
        match self {
            Self::Error(error) => error,
            Self::Stopped => panic!("a request to stop is no exception"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn error(lines: &[u32], message: &str) -> String {
        let entry = |&line| TraceEntry {
            file: "app.py".to_owned(),
            line,
            function: "f".to_owned(),
        };
        let error = PythonError {
            kind: ErrorKind::ValueError,
            message: message.to_owned(),
            traceback: lines.iter().map(entry).collect(),
        };
        error.to_string()
    }

    #[test]
    fn three_equal_lines_are_not_shortened() {
        let line = "  File \"app.py\", line 1, in f\n";
        assert_eq!(
            error(&[1, 1, 1], "text"),
            format!("Traceback (most recent call last):\n{line}{line}{line}ValueError: text")
        );
    }

    #[test]
    fn each_group_of_equal_lines_is_shortened() {
        let text = error(&[1, 1, 1, 1, 2, 1, 1, 1, 1, 1], "text");
        assert_eq!(text.matches("line 1").count(), 6);
        assert!(text.contains("[Previous line repeated 1 more time]\n  File \"app.py\", line 2"));
        assert!(text.ends_with("[Previous line repeated 2 more times]\nValueError: text"));
    }

    #[test]
    fn an_empty_message_shows_only_the_class() {
        assert_eq!(
            error(&[], ""),
            "Traceback (most recent call last):\nValueError"
        );
    }
}
