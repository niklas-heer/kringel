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
