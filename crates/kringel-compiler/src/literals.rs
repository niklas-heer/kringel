//! Values that are written directly in the source.

use kringel_bytecode::Constant;
use num_bigint::BigUint;
use ruff_python_ast::{Expr, ExprNumberLiteral, ExprStringLiteral, Int, Number, UnaryOp};
use ruff_text_size::Ranged;

use crate::{CompileError, Source};

/// The limit of `CPython` for decimal numbers.
const MAX_DECIMAL_DIGITS: usize = 4300;

// The operands of `Op::LoadSpecial`.
pub const NONE: i32 = 0;
const FALSE: i32 = 1;
const TRUE: i32 = 2;

/// A value that is known when compiling.
pub enum Literal {
    Special(i32),
    Small(i32),
    Large(Constant),
}

/// Returns the value of a literal, or of `-` before a number.
pub fn literal(source: &Source<'_>, expression: &Expr) -> Result<Option<Literal>, CompileError> {
    let literal = match expression {
        Expr::NoneLiteral(_) => Literal::Special(NONE),
        Expr::BooleanLiteral(literal) => Literal::Special(if literal.value { TRUE } else { FALSE }),
        Expr::NumberLiteral(number) => number_value(source, number, false)?,
        Expr::StringLiteral(string) => string_value(source, string)?,
        Expr::UnaryOp(operation) if operation.op == UnaryOp::USub => {
            let Expr::NumberLiteral(number) = &*operation.operand else {
                return Ok(None);
            };
            number_value(source, number, true)?
        }
        _ => return Ok(None),
    };
    Ok(Some(literal))
}

fn string_value(source: &Source<'_>, string: &ExprStringLiteral) -> Result<Literal, CompileError> {
    for part in &string.value {
        let range = part.start().to_usize()..part.end().to_usize();
        let text = source.text.get(range).unwrap_or_default();
        // Ruff replaces these with another character.
        if !part.flags.prefix().is_raw() && has_surrogate(text) {
            return Err(source.unsupported(part.start(), "a string with a surrogate"));
        }
    }
    Ok(Literal::Large(Constant::Str(
        string.value.to_str().to_owned(),
    )))
}

fn number_value(
    source: &Source<'_>,
    number: &ExprNumberLiteral,
    is_negative: bool,
) -> Result<Literal, CompileError> {
    let digits = match &number.value {
        Number::Int(int) => decimal_digits(source, number, int)?,
        Number::Float(_) => {
            return Err(source.unsupported(number.start(), "a floating-point number"));
        }
        Number::Complex { .. } => {
            return Err(source.unsupported(number.start(), "a complex number"));
        }
    };
    let digits = if is_negative {
        format!("-{digits}")
    } else {
        digits
    };
    Ok(digits
        .parse()
        .map_or_else(|_| Literal::Large(Constant::Int(digits)), Literal::Small))
}

/// Returns the decimal digits of an integer.
fn decimal_digits(
    source: &Source<'_>,
    node: &impl Ranged,
    int: &Int,
) -> Result<String, CompileError> {
    // For numbers above 64 bits, this is the text from the source.
    let text = int.to_string().replace('_', "").to_ascii_lowercase();
    let radix = match text.get(..2) {
        Some("0x") => 16,
        Some("0o") => 8,
        Some("0b") => 2,
        _ => {
            if text.len() > MAX_DECIMAL_DIGITS {
                let message = format!(
                    "Exceeds the limit ({MAX_DECIMAL_DIGITS} digits) for integer string \
                     conversion: value has {} digits; use sys.set_int_max_str_digits() to \
                     increase the limit - Consider hexadecimal for huge integer literals to \
                     avoid decimal conversion limits.",
                    text.len()
                );
                return Err(source.syntax(node.start(), message));
            }
            return Ok(text);
        }
    };
    text.get(2..)
        .and_then(|digits| BigUint::parse_bytes(digits.as_bytes(), radix))
        .map(|number| number.to_string())
        .ok_or_else(|| source.syntax(node.start(), "invalid number"))
}

/// Recognizes the test of an endless loop, which needs no instructions.
///
/// This is the only constant condition that the compiler evaluates.
pub fn is_always_true(test: &Expr) -> bool {
    match test {
        Expr::BooleanLiteral(literal) => literal.value,
        Expr::NumberLiteral(number) => {
            matches!(&number.value, Number::Int(int) if int.as_u64() == Some(1))
        }
        _ => false,
    }
}

/// Looks for an escape sequence between U+D800 and U+DFFF.
fn has_surrogate(text: &str) -> bool {
    let mut characters = text.chars();
    while let Some(character) = characters.next() {
        if character != '\\' {
            continue;
        }
        let length = match characters.next() {
            Some('u') => 4,
            Some('U') => 8,
            _ => continue,
        };
        let digits: String = characters.clone().take(length).collect();
        if u32::from_str_radix(&digits, 16).is_ok_and(|code| (0xD800..=0xDFFF).contains(&code)) {
            return true;
        }
    }
    false
}
