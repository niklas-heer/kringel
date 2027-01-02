//! Rejects deeply nested source before Ruff's parser sees it.
//!
//! The parser, the compiler and dropping the syntax tree all use recursion. This
//! check reads only tokens, without recursion, and limits how deep they can go.

use std::fmt::Write;

use ruff_python_ast::token::TokenKind;
use ruff_python_parser::Mode;
use ruff_python_parser::lexer::lex;
use ruff_text_size::{TextRange, TextSize};

use crate::{CompileError, CompileErrorKind, Source};

/// The limit of `CPython`.
const MAX_BRACKETS: usize = 200;
/// The limit of `CPython`, whose table of 100 levels includes the outermost one.
const MAX_INDENTATION: usize = 99;
/// How many operators, keywords and brackets can depend on each other.
const MAX_OPERATORS: usize = 1000;
/// How many characters the indentation of a line inside brackets can have.
const MAX_INDENTATION_IN_BRACKETS: usize = 1000;

/// The tokens in one pair of brackets, or outside of all brackets.
#[derive(Default)]
struct Level {
    /// Tokens since the last separator that can make the syntax tree deeper.
    operators: usize,
    /// How many `lambda` still wait for their colon.
    lambdas: usize,
    /// If there was a `yield` since the last separator.
    has_yield: bool,
}

/// An open bracket and the tokens before it.
struct OpenBracket {
    token: TokenKind,
    position: TextSize,
    outside: Level,
}

impl Level {
    /// Parameters of a `lambda` and values of a `yield` can contain commas, and
    /// the next `lambda` or `yield` after a comma is still inside the first one.
    const fn comma_separates(&self) -> bool {
        self.lambdas == 0 && !self.has_yield
    }
}

/// Returns an error if the source is nested too deeply.
///
/// Most other invalid source passes, because the parser reports it better.
pub fn check(source: &Source<'_>) -> Result<(), CompileError> {
    let too_deep = |position| {
        source.error(
            position,
            CompileErrorKind::Unsupported,
            "expression is too deeply nested",
        )
    };
    let mut tokens = lex(&source.text, Mode::Module);
    let mut level = Level::default();
    let mut brackets: Vec<OpenBracket> = Vec::new();
    // The sum of the operators of all levels.
    let mut operators: usize = 0;
    let mut indentation: usize = 0;

    loop {
        let token = tokens.next_token();
        let range = tokens.current_range();
        if level.lambdas > 0 && ends_expression(token) {
            // The parser would look for the colon in the code after this token, and
            // could find the next `lambda` there.
            return Err(source.syntax(range.start(), "invalid syntax"));
        }
        match token {
            TokenKind::EndOfFile => {
                return brackets
                    .last()
                    .map_or(Ok(()), |open| Err(unclosed(source, open)));
            }
            // The parser continues after a wrong bracket as if it was missing. The
            // brackets before it would then still be open.
            TokenKind::Rpar | TokenKind::Rsqb | TokenKind::Rbrace => {
                let bracket = brackets.pop();
                check_bracket(source, bracket.as_ref(), token, range.start())?;
                operators = operators.saturating_sub(level.operators);
                level = bracket.map_or_default(|open| open.outside);
            }
            TokenKind::Comma if !level.comma_separates() => {}
            TokenKind::Comma | TokenKind::Semi | TokenKind::Newline => {
                operators = operators.saturating_sub(level.operators);
                level = Level::default();
            }
            TokenKind::NonLogicalNewline => {
                // This does not end an expression. But after an error in brackets,
                // the parser can read the next lines like normal code. A block is
                // indented further than the block around it, so this limits how
                // deep the parser can find blocks there.
                if !brackets.is_empty() && is_indented_too_far(source, range.end()) {
                    return Err(too_deep(range.end()));
                }
            }
            TokenKind::Indent => {
                indentation = indentation.saturating_add(1);
                if indentation > MAX_INDENTATION {
                    return Err(source.error(
                        range.end(),
                        CompileErrorKind::Indentation,
                        "too many levels of indentation",
                    ));
                }
            }
            TokenKind::Dedent => indentation = indentation.saturating_sub(1),
            TokenKind::String => check_closed(source, range)?,
            TokenKind::Identifier
            | TokenKind::Int
            | TokenKind::Float
            | TokenKind::Complex
            | TokenKind::Ellipsis
            | TokenKind::True
            | TokenKind::False
            | TokenKind::None
            | TokenKind::FStringStart
            | TokenKind::FStringMiddle
            | TokenKind::FStringEnd
            | TokenKind::TStringStart
            | TokenKind::TStringMiddle
            | TokenKind::TStringEnd
            | TokenKind::Comment => {}
            // This includes tokens that a new version of Ruff may add.
            _ => {
                level.operators = level.operators.saturating_add(1);
                operators = operators.saturating_add(1);
                if operators > MAX_OPERATORS {
                    return Err(too_deep(range.start()));
                }
                match token {
                    TokenKind::Lambda => level.lambdas = level.lambdas.saturating_add(1),
                    TokenKind::Colon => level.lambdas = level.lambdas.saturating_sub(1),
                    TokenKind::Yield => level.has_yield = true,
                    // An opening bracket counts outside, so that `f()()()` adds up.
                    TokenKind::Lpar | TokenKind::Lsqb | TokenKind::Lbrace => {
                        if brackets.len() >= MAX_BRACKETS {
                            return Err(source.syntax(range.start(), "too many nested parentheses"));
                        }
                        brackets.push(OpenBracket {
                            token,
                            position: range.start(),
                            outside: std::mem::take(&mut level),
                        });
                    }
                    _ => {}
                }
            }
        }
    }
}

fn unclosed(source: &Source<'_>, open: &OpenBracket) -> CompileError {
    let message = format!("'{}' was never closed", text(open.token));
    let mut error = source.syntax(open.position, message);
    // In a malformed call or definition like `def f(:`, Python rejects the
    // colon before it reaches the end of the input.
    if let Some(location) = &mut error.location {
        location.end_offset = 0;
        if let Some(rest) = source.text.get(open.position.to_usize()..)
            && let Some(after) = rest.strip_prefix('(').map(str::trim_ascii_start)
            && after.starts_with(':')
            && let Ok(position) = TextSize::try_from(source.text.len().saturating_sub(after.len()))
        {
            **location = source.location(position);
            location.message = Some("invalid syntax".to_owned());
        }
    }
    error
}

/// Compares a closing bracket with the last open one.
fn check_bracket(
    source: &Source<'_>,
    open: Option<&OpenBracket>,
    close: TokenKind,
    position: TextSize,
) -> Result<(), CompileError> {
    let message = match open {
        Some(open) if closing(open.token) == Some(close) => return Ok(()),
        Some(open) => {
            let mut message = format!(
                "closing parenthesis '{}' does not match opening parenthesis '{}'",
                text(close),
                text(open.token)
            );
            let line = source.line(open.position);
            if line != source.line(position) {
                // Writing to a string cannot fail.
                let _ = write!(message, " on line {line}");
            }
            message
        }
        None => format!("unmatched '{}'", text(close)),
    };
    Err(source.token_error(position, message))
}

const fn closing(open: TokenKind) -> Option<TokenKind> {
    match open {
        TokenKind::Lpar => Some(TokenKind::Rpar),
        TokenKind::Lsqb => Some(TokenKind::Rsqb),
        TokenKind::Lbrace => Some(TokenKind::Rbrace),
        _ => None,
    }
}

const fn text(bracket: TokenKind) -> &'static str {
    match bracket {
        TokenKind::Lpar => "(",
        TokenKind::Lsqb => "[",
        TokenKind::Lbrace => "{",
        TokenKind::Rpar => ")",
        TokenKind::Rsqb => "]",
        TokenKind::Rbrace => "}",
        _ => "",
    }
}

/// Returns true for tokens that always end the expression before them.
const fn ends_expression(token: TokenKind) -> bool {
    matches!(
        token,
        TokenKind::Rpar
            | TokenKind::Rsqb
            | TokenKind::Rbrace
            | TokenKind::Semi
            | TokenKind::Newline
            | TokenKind::EndOfFile
    )
}

/// Checks the start of a line inside brackets.
fn is_indented_too_far(source: &Source<'_>, line_start: TextSize) -> bool {
    let line = source.text.get(line_start.to_usize()..).unwrap_or_default();
    // A backslash at the start continues the indentation in the next line.
    line.chars()
        .take_while(|character| matches!(character, ' ' | '\t' | '\x0c' | '\\' | '\n'))
        // Empty lines are not indented.
        .scan(' ', |previous, character| {
            let ends_line = character == '\n' && *previous != '\\';
            *previous = character;
            (!ends_line).then_some(())
        })
        .nth(MAX_INDENTATION_IN_BRACKETS)
        .is_some()
}

/// Returns an error for a string without an end.
///
/// The parser would do this too. But in an f-string it takes the first quotes as
/// the end of the f-string and reads the rest as code that this check did not see.
fn check_closed(source: &Source<'_>, string: TextRange) -> Result<(), CompileError> {
    let text = source
        .text
        .get(string.start().to_usize()..string.end().to_usize())
        .unwrap_or_default();
    let text = text.trim_start_matches(|character: char| character.is_ascii_alphabetic());
    let (quotes, kind) = match text.get(..3) {
        Some(quotes @ ("\"\"\"" | "'''")) => (quotes, "triple-quoted string"),
        _ => (text.get(..1).unwrap_or_default(), "string"),
    };
    let content = text
        .strip_prefix(quotes)
        .and_then(|rest| rest.strip_suffix(quotes));
    let is_closed = content.is_some_and(|content| {
        // An odd number means that the last quotes belong to the string.
        let backslashes = content.chars().rev().take_while(|&last| last == '\\');
        backslashes.count().is_multiple_of(2)
    });
    if is_closed {
        return Ok(());
    }
    // A line end counts as part of the line before it.
    let last = string.end().checked_sub(TextSize::new(1));
    let line = source.line(last.unwrap_or_default());
    let message = format!("unterminated {kind} literal (detected at line {line})");
    Err(source.token_error(string.start(), message))
}
