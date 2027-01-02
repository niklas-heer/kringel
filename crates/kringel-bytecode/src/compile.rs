//! The inputs and diagnostics shared by the compiler and the engine.

use std::error::Error;
use std::fmt;

/// What the top-level code of a program returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompileMode {
    /// Parse a single expression and return its value.
    Expression,
    /// Execute a suite of statements and return None.
    Statements,
}

/// Why a file cannot be compiled.
///
/// It displays like a `SyntaxError` in `CPython`, without the source line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompileError {
    pub file: String,
    pub line: u32,
    pub kind: CompileErrorKind,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompileErrorKind {
    /// The source is not valid Python 3.12.
    Syntax,
    /// A line has the wrong indentation. In Python, this is an `IndentationError`.
    Indentation,
    /// Tabs and spaces are mixed in a way that has no clear meaning. In Python,
    /// this is a `TabError`.
    Tab,
    /// Kringel cannot compile this yet.
    Unsupported,
}

impl fmt::Display for CompileError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            file,
            line,
            kind,
            message,
        } = self;
        let kind = match kind {
            CompileErrorKind::Syntax => "SyntaxError",
            CompileErrorKind::Indentation => "IndentationError",
            CompileErrorKind::Tab => "TabError",
            CompileErrorKind::Unsupported => "Unsupported",
        };
        write!(
            formatter,
            "  File \"{file}\", line {line}\n{kind}: {message}"
        )
    }
}

impl Error for CompileError {}
