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
use std::thread;

use kringel_bytecode::VerifiedProgram;
use ruff_python_ast::{Mod, ModModule, PythonVersion};
use ruff_python_parser::{Mode, ParseOptions, Parsed, parse_unchecked};
use ruff_text_size::{Ranged, TextRange, TextSize};
use scope::Scopes;

pub use kringel_bytecode::{CompileError, CompileErrorKind, CompileMode, SyntaxLocation};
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
    compile_on_stack(source, file_name, CompileMode::Statements, false)
}

/// Compiles a Python expression or a suite for `eval`, `exec` or `compile`.
/// The caller can supply separate local and global namespaces at run time.
///
/// # Errors
///
/// Returns the same diagnostics as [`compile`] for the selected grammar.
pub fn compile_with_mode(
    source: &str,
    file_name: &str,
    mode: CompileMode,
) -> Result<VerifiedProgram, CompileError> {
    compile_on_stack(source, file_name, mode, true)
}

fn compile_on_stack(
    source: &str,
    file_name: &str,
    mode: CompileMode,
    dynamic: bool,
) -> Result<VerifiedProgram, CompileError> {
    let failure = |message: String| CompileError {
        file: file_name.to_owned(),
        line: 1,
        kind: CompileErrorKind::Unsupported,
        message,
        location: None,
    };
    thread::scope(|scope| {
        thread::Builder::new()
            .name("kringel-compiler".to_owned())
            .stack_size(STACK_SIZE)
            .spawn_scoped(scope, || compile_here(source, file_name, mode, dynamic))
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
fn compile_here(
    source: &str,
    file_name: &str,
    mode: CompileMode,
    dynamic: bool,
) -> Result<VerifiedProgram, CompileError> {
    let source = Source::new(source, file_name);
    let grammar = match mode {
        CompileMode::Expression => Mode::Expression,
        CompileMode::Statements => Mode::Module,
    };
    let parsed = parse(&source, grammar)?;
    lower::lower(&source, parsed.into_syntax(), dynamic)?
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

fn check_and_parse(source: &Source<'_>) -> Result<Parsed<ModModule>, CompileError> {
    parse(source, Mode::Module)?
        .try_into_module()
        .ok_or_else(|| source.unsupported(TextSize::new(0), "a file that is not a module"))
}

/// Reports everything that is wrong with the source before its meaning matters.
fn parse(source: &Source<'_>, mode: Mode) -> Result<Parsed<Mod>, CompileError> {
    if u32::try_from(source.text.len()).is_err() {
        return Err(source.unsupported(TextSize::new(0), "a file of 4 GB or more"));
    }
    if let Some(position) = source.text.find('\0') {
        // Ruff accepts these in comments and strings.
        let position = TextSize::try_from(position).unwrap_or_default();
        let mut error = source.syntax(position, "source code cannot contain null bytes");
        error.location = None;
        return Err(error);
    }
    match (indentation::check(source), parse_syntax(source, mode)) {
        // The first error in the file counts.
        (Err(error), Err(earlier)) if earlier.line < error.line => Err(earlier),
        (Err(error), _) | (Ok(()), Err(error)) => Err(error),
        (Ok(()), Ok(module)) => Ok(module),
    }
    .map_err(|mut error| {
        if let Some(location) = &mut error.location
            && location.text.is_none()
        {
            let mut text = source.line_text(location.line).to_owned();
            // The file grammar adds a final newline even for a string that
            // ends in the middle of a statement.
            if mode == Mode::Module && !text.ends_with('\n') {
                text.push('\n');
            }
            location.text = Some(text);
        }
        error
    })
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

fn parse_syntax(source: &Source<'_>, mode: Mode) -> Result<Parsed<Mod>, CompileError> {
    nesting::check(source)?;
    let options = ParseOptions::from(mode).with_target_version(PythonVersion::PY312);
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
    Ok(parsed)
}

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

    fn line_start(&self, line: u32) -> usize {
        line.checked_sub(2)
            .and_then(|index| self.line_ends.get(usize::try_from(index).ok()?))
            .map_or(0, |end| end.saturating_add(1))
    }

    fn line_text(&self, line: u32) -> &str {
        self.text
            .get(self.line_start(line)..)
            .unwrap_or_default()
            .split_inclusive('\n')
            .next()
            .unwrap_or_default()
    }

    fn offset(&self, line: u32, position: TextSize) -> u32 {
        let prefix = self
            .text
            .get(self.line_start(line)..position.to_usize())
            .unwrap_or_default();
        u32::try_from(prefix.chars().count())
            .unwrap_or(u32::MAX)
            .saturating_add(1)
    }

    fn error(
        &self,
        position: TextSize,
        kind: CompileErrorKind,
        message: impl Into<String>,
    ) -> CompileError {
        let line = self.line(position);
        let location =
            (kind != CompileErrorKind::Unsupported).then(|| Box::new(self.location(position)));
        CompileError {
            file: self.file_name.to_owned(),
            line,
            kind,
            message: message.into(),
            location,
        }
    }

    fn location(&self, position: TextSize) -> SyntaxLocation {
        let line = self.line(position);
        let offset = self.offset(line, position);
        SyntaxLocation {
            line,
            offset,
            end_line: line,
            end_offset: i64::from(offset).saturating_add(1),
            text: None,
            message: None,
        }
    }

    fn syntax_range(&self, range: TextRange, message: impl Into<String>) -> CompileError {
        let mut error = self.syntax(range.start(), message);
        if !range.is_empty()
            && let Some(location) = &mut error.location
        {
            let last = range
                .end()
                .checked_sub(TextSize::new(1))
                .unwrap_or_default();
            location.end_line = self.line(last);
            location.end_offset = i64::from(self.offset(location.end_line, range.end()));
        }
        error
    }

    /// Tokenizer errors quote the line without its newline.
    fn token_error(&self, position: TextSize, message: String) -> CompileError {
        let mut error = self.syntax(position, message);
        if let Some(location) = &mut error.location {
            location.end_offset = i64::from(location.offset);
            location.text = Some(
                self.line_text(location.line)
                    .trim_end_matches('\n')
                    .to_owned(),
            );
        }
        error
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
