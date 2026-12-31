//! Turns the errors of Ruff's parser into those of Kringel.

use ruff_python_ast::token::TokenKind;
use ruff_python_parser::{LexicalErrorType, ParseError, ParseErrorType};

use crate::{CompileError, CompileErrorKind, Source, indentation};

/// Returns the error with the class that `CPython` would use.
///
/// Most messages stay as they are. This replaces those that contain names from the
/// source code of Ruff or Rust, or that do not say what is wrong.
pub fn from_ruff(source: &Source<'_>, error: &ParseError) -> CompileError {
    let start = error.location.start();
    let message = match &error.error {
        ParseErrorType::UnexpectedIndentation => {
            // The location is the space before the code. It can have several lines.
            let end = error.location.end();
            return source.error(end, CompileErrorKind::Indentation, "unexpected indent");
        }
        ParseErrorType::Lexical(LexicalErrorType::IndentationError) => {
            return indentation::unknown_level(source, start);
        }
        // Ruff has no type for this error. A test notices if the text changes.
        ParseErrorType::OtherError(text) if text.starts_with("Expected an indented block") => {
            return source.error(start, CompileErrorKind::Indentation, text);
        }
        ParseErrorType::ExpectedToken { expected, found } => {
            format!("Expected {}, found {}", name(*expected), name(*found))
        }
        ParseErrorType::Lexical(LexicalErrorType::UnicodeError) => {
            "invalid escape sequence in a string".to_owned()
        }
        ParseErrorType::Lexical(LexicalErrorType::OtherError(text)) => {
            let number = source.text.get(start.to_usize()..).unwrap_or_default();
            wrong_number(number).unwrap_or_else(|| text.to_string())
        }
        other => other.to_string(),
    };
    source.syntax(start, message)
}

/// Returns the name of a token for users.
fn name(token: TokenKind) -> String {
    match token {
        TokenKind::FStringStart | TokenKind::FStringMiddle => "f-string".to_owned(),
        TokenKind::FStringEnd => "end of f-string".to_owned(),
        TokenKind::TStringStart | TokenKind::TStringMiddle => "t-string".to_owned(),
        TokenKind::TStringEnd => "end of t-string".to_owned(),
        TokenKind::Unknown => "invalid text".to_owned(),
        TokenKind::NonLogicalNewline => "newline".to_owned(),
        _ => token.to_string(),
    }
}

/// Describes a number like `CPython`. The text starts where Ruff found the problem.
fn wrong_number(text: &str) -> Option<String> {
    // Ruff reports `1._5` at the underscore.
    if text.starts_with('_') {
        return Some("invalid decimal literal".to_owned());
    }
    let digits = text.strip_prefix('0')?;
    let kind = match digits.chars().next()? {
        'x' | 'X' => "hexadecimal",
        'o' | 'O' => "octal",
        'b' | 'B' => "binary",
        _ => return None,
    };
    let digits = digits.get(1..)?;
    let first = digits.strip_prefix('_').unwrap_or(digits).chars().next();
    Some(match first {
        // Ruff only stops at a digit that is too large.
        Some(digit) if digit.is_ascii_digit() && kind != "hexadecimal" => {
            format!("invalid digit '{digit}' in {kind} literal")
        }
        _ => format!("invalid {kind} literal"),
    })
}
