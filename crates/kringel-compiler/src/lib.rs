//! Compiles Python source to Kringel programs.
//!
//! This is the only crate that uses Ruff's parser. It accepts a part of Python
//! 3.12 and reports everything else as [`CompileErrorKind::Unsupported`].

mod indentation;
mod literals;
mod lower;
mod messages;
mod nesting;
mod scope;

use std::borrow::Cow;
use std::error::Error;
use std::fmt;
use std::thread;

use kringel_bytecode::VerifiedProgram;
use ruff_python_ast::{ModModule, PythonVersion};
use ruff_python_parser::{Mode, ParseOptions, Parsed, parse_unchecked};
use ruff_text_size::{Ranged, TextSize};
use scope::Scopes;

pub use scope::{Place, Preparation, ScopeKind};

/// Parsing, compiling and dropping the syntax tree use recursion. The nesting
/// check limits its depth so that it fits into this stack, even in a debug build.
const STACK_SIZE: usize = 16 * 1024 * 1024;

/// Compiles the source of a Python file.
///
/// # Errors
///
/// Returns an error if the source is not valid Python 3.12, or if it uses a
/// feature that Kringel does not support yet.
pub fn compile(source: &str, file_name: &str) -> Result<VerifiedProgram, CompileError> {
    let failure = |message: String| CompileError {
        file: file_name.to_owned(),
        line: 1,
        kind: CompileErrorKind::Unsupported,
        message,
    };
    thread::scope(|scope| {
        thread::Builder::new()
            .name("kringel-compiler".to_owned())
            .stack_size(STACK_SIZE)
            .spawn_scoped(scope, || compile_here(source, file_name))
            .map_err(|error| failure(format!("the compiler thread cannot start: {error}")))?
            .join()
            // This only helps in debug builds. In the release profile, a panic
            // ends the process at once, because of `panic = "abort"`.
            .unwrap_or_else(|_| {
                Err(failure(
                    "the compiler failed; this is a bug in Kringel".to_owned(),
                ))
            })
    })
}

/// Compiles on the current thread, which needs a stack of [`STACK_SIZE`].
fn compile_here(source: &str, file_name: &str) -> Result<VerifiedProgram, CompileError> {
    let source = Source::new(source, file_name);
    let module = check_and_parse(&source)?;
    lower::lower(&source, module.suite())?
        .verify()
        .map_err(|error| {
            source.error(
                TextSize::new(0),
                CompileErrorKind::Unsupported,
                format!(
                    "the compiler created an invalid program; this is a bug in Kringel: {error}"
                ),
            )
        })
}

/// Reports everything that is wrong with the source before its meaning matters.
fn check_and_parse(source: &Source<'_>) -> Result<Parsed<ModModule>, CompileError> {
    if u32::try_from(source.text.len()).is_err() {
        return Err(source.unsupported(TextSize::new(0), "a file of 4 GB or more"));
    }
    if let Some(position) = source.text.find('\0') {
        // Ruff accepts these in comments and strings.
        let position = TextSize::try_from(position).unwrap_or_default();
        return Err(source.syntax(position, "source code cannot contain null bytes"));
    }
    match (indentation::check(source), parse_module(source)) {
        // The first error in the file counts.
        (Err(error), Err(earlier)) if earlier.line < error.line => Err(earlier),
        (Err(error), _) | (Ok(()), Err(error)) => Err(error),
        (Ok(()), Ok(module)) => Ok(module),
    }
}

/// What the compiler knows about the names in one scope. Only for tests.
#[doc(hidden)]
#[derive(Debug)]
pub struct ScopeNames {
    pub kind: ScopeKind,
    pub name: String,
    pub locals: Vec<String>,
    pub free: Vec<String>,
    pub closure: Vec<u16>,
    /// The index of the scope whose registers this one uses.
    pub function: usize,
    pub preparations: Vec<Preparation>,
    pub places: Vec<(String, Place)>,
}

/// Returns the names of all scopes in a file. Only for tests.
///
/// The tests compare them with `CPython`, also for code that cannot run yet.
#[doc(hidden)]
pub fn scope_names(source: &str, file_name: &str) -> Result<Vec<ScopeNames>, CompileError> {
    let to_strings = |names: &mut dyn Iterator<Item = &Cow<'_, str>>| {
        names.map(|name| name.clone().into_owned()).collect()
    };
    let source = Source::new(source, file_name);
    let module = check_and_parse(&source)?;
    let scopes = Scopes::new(&source, module.suite())?;
    let names = scopes.iter().map(|scope| ScopeNames {
        kind: scope.kind,
        name: scope.name.to_owned(),
        locals: to_strings(&mut scope.locals.iter()),
        free: to_strings(&mut scope.free.iter()),
        closure: scope.closure.clone(),
        function: scope.function.index(),
        preparations: scope.preparations.clone(),
        places: scope
            .places()
            .map(|(name, place)| (name.to_owned(), place))
            .collect(),
    });
    Ok(names.collect())
}

fn parse_module(source: &Source<'_>) -> Result<Parsed<ModModule>, CompileError> {
    nesting::check(source)?;
    let options = ParseOptions::from(Mode::Module).with_target_version(PythonVersion::PY312);
    let parsed = parse_unchecked(&source.text, options);
    if let Some(error) = messages::from_ruff(source, &parsed) {
        return Err(error);
    }
    // Ruff parses newer syntax without an error.
    if let Some(error) = parsed.unsupported_syntax_errors().first() {
        return Err(source.error(
            error.start(),
            CompileErrorKind::Unsupported,
            error.to_string(),
        ));
    }
    parsed
        .try_into_module()
        .ok_or_else(|| source.unsupported(TextSize::new(0), "a file that is not a module"))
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

/// The source of the file, for finding lines and creating errors.
struct Source<'source> {
    file_name: &'source str,
    /// All line ends are `\n`.
    text: Cow<'source, str>,
    /// The positions of all `\n`.
    line_ends: Vec<usize>,
}

impl<'source> Source<'source> {
    fn new(text: &'source str, file_name: &'source str) -> Self {
        // CPython does this too. It matters for strings with several lines.
        let text = if text.contains('\r') {
            Cow::Owned(text.replace("\r\n", "\n").replace('\r', "\n"))
        } else {
            Cow::Borrowed(text)
        };
        let line_ends = text.match_indices('\n').map(|(end, _)| end).collect();
        Self {
            file_name,
            text,
            line_ends,
        }
    }

    /// Returns the line of a position. The first line is 1.
    fn line(&self, position: TextSize) -> u32 {
        let position = position.to_usize();
        let lines_before = self.line_ends.partition_point(|&end| end < position);
        u32::try_from(lines_before).map_or(u32::MAX, |lines| lines.saturating_add(1))
    }

    fn error(
        &self,
        position: TextSize,
        kind: CompileErrorKind,
        message: impl Into<String>,
    ) -> CompileError {
        CompileError {
            file: self.file_name.to_owned(),
            line: self.line(position),
            kind,
            message: message.into(),
        }
    }

    fn syntax(&self, position: TextSize, message: impl Into<String>) -> CompileError {
        self.error(position, CompileErrorKind::Syntax, message)
    }

    /// Creates the error for a feature that is missing in Kringel.
    fn unsupported(&self, position: TextSize, feature: &str) -> CompileError {
        self.error(
            position,
            CompileErrorKind::Unsupported,
            format!("{feature} is not supported yet"),
        )
    }
}
