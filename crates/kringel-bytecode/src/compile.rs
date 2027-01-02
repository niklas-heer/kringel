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
    /// Details for Python code that catches a compilation failure. The command
    /// line keeps the original diagnostic above.
    pub location: Option<Box<SyntaxLocation>>,
}

/// The source span in a Python `SyntaxError`. Offsets count characters from
/// one. Python also uses 0 and -1 when there is no token to underline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntaxLocation {
    pub line: u32,
    pub offset: u32,
    pub end_line: u32,
    pub end_offset: i64,
    /// Parser errors include the offending line. Later scope errors omit it.
    pub text: Option<String>,
    /// Python's wording when it differs from the compiler diagnostic.
    pub message: Option<String>,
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
            ..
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
