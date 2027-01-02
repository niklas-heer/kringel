//! Checks indentation with tabs like `CPython`.
//!
//! For Ruff, a tab ends at the next multiple of two columns, and for `CPython` at
//! the next multiple of eight. So Ruff accepts some mixtures of tabs and spaces
//! that `CPython` rejects.

use ruff_python_ast::token::TokenKind;
use ruff_python_parser::Mode;
use ruff_python_parser::lexer::lex;
use ruff_text_size::TextSize;

use crate::{CompileError, CompileErrorKind, Source};

const TAB_SIZE: usize = 8;

/// The space before a line, measured in two ways. Two lines can only be compared
/// if both ways give the same order.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Indentation {
    column: usize,
    /// The column if a tab had the size of a space.
    characters: usize,
}

/// Returns an error for the first line whose indentation is wrong because of tabs.
///
/// Without tabs, Ruff finds the same errors.
pub fn check(source: &Source<'_>) -> Result<(), CompileError> {
    if !source.text.contains('\t') {
        return Ok(());
    }
    let has_mark = source.text.starts_with('\u{feff}');
    let mut start = TextSize::new(if has_mark { 3 } else { 0 });
    // The indentation of all open blocks.
    let mut blocks: Vec<Indentation> = Vec::new();
    let mut brackets: usize = 0;
    let mut tokens = lex(&source.text, Mode::Module);
    loop {
        check_line(source, start, &mut blocks)?;
        // Finds the next line that is not the rest of an expression or a string.
        loop {
            match tokens.next_token() {
                TokenKind::EndOfFile => return Ok(()),
                TokenKind::Lpar | TokenKind::Lsqb | TokenKind::Lbrace => {
                    brackets = brackets.saturating_add(1);
                }
                TokenKind::Rpar | TokenKind::Rsqb | TokenKind::Rbrace => {
                    brackets = brackets.saturating_sub(1);
                }
                TokenKind::Newline => break,
                TokenKind::NonLogicalNewline if brackets == 0 => break,
                _ => {}
            }
        }
        start = tokens.current_range().end();
    }
}

fn check_line(
    source: &Source<'_>,
    start: TextSize,
    blocks: &mut Vec<Indentation>,
) -> Result<(), CompileError> {
    let text = source.text.get(start.to_usize()..).unwrap_or_default();
    let Some((line, length)) = read(text) else {
        return Ok(());
    };
    let position = start.to_usize().saturating_add(length);
    let position = TextSize::try_from(position).unwrap_or(start);

    let mut block = blocks.last().copied().unwrap_or_default();
    if line.column > block.column && line.characters > block.characters {
        blocks.push(line);
        return Ok(());
    }
    if line.column < block.column {
        while blocks.pop_if(|block| block.column > line.column).is_some() {}
        block = blocks.last().copied().unwrap_or_default();
        if line.column != block.column {
            return Err(unknown_level(source, position));
        }
    }
    if line == block {
        return Ok(());
    }
    let mut error = source.error(
        position,
        CompileErrorKind::Tab,
        "inconsistent use of tabs and spaces in indentation",
    );
    if let Some(location) = &mut error.location {
        location.offset = 1;
        location.end_offset = 0;
    }
    Err(error)
}

/// The error for a line that is indented less than the line before it, but not as
/// much as any open block.
pub fn unknown_level(source: &Source<'_>, position: TextSize) -> CompileError {
    let mut error = source.error(
        position,
        CompileErrorKind::Indentation,
        "unindent does not match any outer indentation level",
    );
    if let Some(location) = &mut error.location {
        let line = source.line_text(location.line).trim_end_matches('\n');
        location.offset = u32::try_from(line.chars().count())
            .unwrap_or(u32::MAX)
            .saturating_add(1);
        location.end_offset = -1;
    }
    error
}

/// Measures the space at the start of the text and returns its length in bytes too.
///
/// Returns `None` for a line without code, whose indentation does not count.
fn read(text: &str) -> Option<(Indentation, usize)> {
    let mut indentation = Indentation::default();
    let mut before_backslash = 0;
    let mut bytes = text.bytes().enumerate();
    loop {
        match bytes.next()? {
            (_, b' ') => {
                indentation.column = indentation.column.saturating_add(1);
                indentation.characters = indentation.characters.saturating_add(1);
            }
            (_, b'\t') => {
                let next = indentation.column.saturating_add(1);
                indentation.column = next.next_multiple_of(TAB_SIZE);
                indentation.characters = indentation.characters.saturating_add(1);
            }
            // CPython starts again after a form feed.
            (_, b'\x0c') => indentation = Indentation::default(),
            // The line goes on in the next one, but this indentation counts.
            (_, b'\\') => {
                if before_backslash == 0 {
                    before_backslash = indentation.column;
                }
                bytes.next().filter(|&(_, byte)| byte == b'\n')?;
            }
            (_, b'#' | b'\n') => return None,
            (length, _) => {
                if before_backslash > 0 {
                    // CPython does not keep the other measure here.
                    indentation = Indentation {
                        column: before_backslash,
                        characters: before_backslash,
                    };
                }
                return Some((indentation, length));
            }
        }
    }
}
