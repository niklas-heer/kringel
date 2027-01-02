//! Turns the bytes of a source file into text.

use std::str;

use kringel::{CompileError, CompileErrorKind};

const BYTE_ORDER_MARK: &[u8] = b"\xef\xbb\xbf";

/// Returns the text of a source file, without a byte order mark.
///
/// Like `CPython`, this follows an encoding comment in the first two lines. Only
/// UTF-8 and ASCII are supported.
pub fn decode<'bytes>(bytes: &'bytes [u8], file_name: &str) -> Result<&'bytes str, CompileError> {
    let error = |line, kind, message| CompileError {
        file: file_name.to_owned(),
        line,
        kind,
        message,
        location: None,
    };
    let undecodable = |bytes: &[u8], position: usize, encoding: &str| {
        let byte = bytes.get(position).copied().unwrap_or_default();
        error(
            line_at(bytes, position),
            CompileErrorKind::Syntax,
            format!("'{encoding}' codec can't decode byte {byte:#04x}"),
        )
    };
    let without_mark = bytes.strip_prefix(BYTE_ORDER_MARK);
    let text = without_mark.unwrap_or(bytes);
    if text.starts_with(BYTE_ORDER_MARK) {
        let message = "invalid non-printable character U+FEFF".to_owned();
        return Err(error(1, CompileErrorKind::Syntax, message));
    }

    if let Some((line, name)) = named_encoding(text) {
        let normal_name = name.to_ascii_lowercase().replace('_', "-");
        let is_ascii = matches!(normal_name.as_str(), "ascii" | "us-ascii");
        let is_utf_8 = normal_name == "utf-8" || normal_name.starts_with("utf-8-");
        if !is_ascii && !is_utf_8 && normal_name != "utf8" {
            let message = format!("the source encoding '{name}' is not supported yet");
            return Err(error(line, CompileErrorKind::Unsupported, message));
        }
        // CPython does not accept the spelling `utf8` here either.
        if without_mark.is_some() && !is_utf_8 {
            let message = format!("encoding problem: {name} with BOM");
            return Err(error(line, CompileErrorKind::Syntax, message));
        }
        if is_ascii && let Some(position) = text.iter().position(|byte| !byte.is_ascii()) {
            return Err(undecodable(text, position, "ascii"));
        }
    }
    str::from_utf8(text).map_err(|error| undecodable(text, error.valid_up_to(), "utf-8"))
}

/// Finds the encoding comment and returns its line and the name in it.
fn named_encoding(text: &[u8]) -> Option<(u32, String)> {
    let mut rest = text;
    for number in 1..=2 {
        let (line, after) = split_line(rest);
        let line = String::from_utf8_lossy(line);
        let comment = line.trim_start_matches([' ', '\t', '\x0c']);
        // The second line only counts if the first one has no code.
        if !comment.is_empty() && !comment.starts_with('#') {
            return None;
        }
        if let Some(name) = encoding_name(comment) {
            return Some((number, name.to_owned()));
        }
        rest = after?;
    }
    None
}

/// Finds a part like `coding: NAME` or `coding=NAME`.
fn encoding_name(comment: &str) -> Option<&str> {
    comment.match_indices("coding").find_map(|(start, _)| {
        let value = comment
            .get(start..)?
            .strip_prefix("coding")?
            .strip_prefix([':', '='])?
            .trim_start_matches([' ', '\t']);
        let is_part = |character: char| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.')
        };
        let end = value
            .find(|character| !is_part(character))
            .unwrap_or(value.len());
        value.get(..end).filter(|name| !name.is_empty())
    })
}

/// Returns the first line and the text after its end. The line can end with
/// `\n`, `\r` or both.
fn split_line(text: &[u8]) -> (&[u8], Option<&[u8]>) {
    let end = text.iter().position(|byte| matches!(byte, b'\n' | b'\r'));
    let (line, rest) = text.split_at(end.unwrap_or(text.len()));
    let after = rest.strip_prefix(b"\r\n").or_else(|| rest.get(1..));
    (line, after)
}

/// Returns the line of a position. The first line is 1.
fn line_at(text: &[u8], position: usize) -> u32 {
    let mut line: u32 = 1;
    let mut rest = text.get(..position).unwrap_or(text);
    while let (_, Some(after)) = split_line(rest) {
        line = line.saturating_add(1);
        rest = after;
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    fn error(bytes: &[u8]) -> String {
        decode(bytes, "app.py").unwrap_err().to_string()
    }

    // The integration tests compare more files with CPython.

    #[test]
    fn the_byte_order_mark_is_removed() {
        assert_eq!(decode(b"\xef\xbb\xbfx = 1", "app.py").unwrap(), "x = 1");
    }

    #[test]
    fn errors_name_the_line() {
        assert_eq!(
            error(b"a\nb\r\nc\rd = '\xe9'\n"),
            "  File \"app.py\", line 4\nSyntaxError: 'utf-8' codec can't decode byte 0xe9"
        );
        assert_eq!(
            error(b"# coding: ascii\n\n'\xc3\xa9'\n"),
            "  File \"app.py\", line 3\nSyntaxError: 'ascii' codec can't decode byte 0xc3"
        );
        assert_eq!(
            error(b"\n# coding: Latin_1\n"),
            "  File \"app.py\", line 2\n\
             Unsupported: the source encoding 'Latin_1' is not supported yet"
        );
        assert_eq!(
            error(b"\xef\xbb\xbf# coding: utf8\n"),
            "  File \"app.py\", line 1\nSyntaxError: encoding problem: utf8 with BOM"
        );
    }
}
