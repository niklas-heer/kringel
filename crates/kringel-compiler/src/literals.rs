//! Values that are written directly in the source.

use kringel_bytecode::Constant;
use num_bigint::{BigInt, BigUint, Sign};
use ruff_python_ast::{
    Expr, ExprNumberLiteral, ExprStringLiteral, Int, Number, StringLiteral, UnaryOp,
};
use ruff_text_size::{Ranged, TextRange};

use crate::{CompileError, Source};

/// The limit of `CPython` for decimal numbers.
const MAX_DECIMAL_DIGITS: usize = 4300;

// The operands of `Op::LoadSpecial`.
pub const NONE: i32 = 0;
pub const FALSE: i32 = 1;
pub const TRUE: i32 = 2;
const ELLIPSIS: i32 = 3;

/// A value that is known when compiling.
pub enum Literal {
    Special(i32),
    Small(i32),
    Large(Constant),
    Tuple(Vec<Self>),
}

/// Returns the constant for an operand of `Op::LoadSpecial`.
pub const fn special_constant(value: i32) -> Constant {
    match value {
        FALSE => Constant::False,
        TRUE => Constant::True,
        ELLIPSIS => Constant::Ellipsis,
        _ => Constant::None,
    }
}

/// Returns the value of a literal, of `-` before a number, or of a tuple of these.
///
/// Nothing else is computed when compiling.
pub fn literal(source: &Source<'_>, expression: &Expr) -> Result<Option<Literal>, CompileError> {
    let literal = match expression {
        Expr::NoneLiteral(_) => Literal::Special(NONE),
        Expr::BooleanLiteral(literal) => Literal::Special(if literal.value { TRUE } else { FALSE }),
        Expr::NumberLiteral(number) => number_value(source, number, false)?,
        Expr::StringLiteral(string) => string_value(source, string)?,
        Expr::BytesLiteral(bytes) => Literal::Large(Constant::Bytes(bytes.value.bytes().collect())),
        Expr::EllipsisLiteral(_) => Literal::Special(ELLIPSIS),
        Expr::Tuple(tuple) => {
            let mut entries = Vec::with_capacity(tuple.elts.len());
            for entry in &tuple.elts {
                let Some(entry) = self::literal(source, entry)? else {
                    return Ok(None);
                };
                entries.push(entry);
            }
            Literal::Tuple(entries)
        }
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
        check_string(source, part)?;
    }
    Ok(Literal::Large(Constant::Str(
        string.value.to_str().to_owned(),
    )))
}

/// Checks one part of a string.
pub fn check_string(source: &Source<'_>, string: &StringLiteral) -> Result<(), CompileError> {
    check_text(source, string.range, string.flags.prefix().is_raw())
}

/// Returns an error for text that Ruff changes, because it replaces surrogates with
/// another character.
pub fn check_text(source: &Source<'_>, range: TextRange, is_raw: bool) -> Result<(), CompileError> {
    let text = source
        .text
        .get(range.start().to_usize()..range.end().to_usize());
    if !is_raw && has_surrogate(text.unwrap_or_default()) {
        return Err(source.unsupported(range.start(), "a string with a surrogate"));
    }
    Ok(())
}

fn number_value(
    source: &Source<'_>,
    number: &ExprNumberLiteral,
    is_negative: bool,
) -> Result<Literal, CompileError> {
    let number = match &number.value {
        Number::Int(int) => integer(source, number, int)?,
        Number::Float(value) => {
            // `-value` changes only the sign, also for `0.0`.
            let value = if is_negative { -value } else { *value };
            return Ok(Literal::Large(Constant::Float(value.to_bits())));
        }
        Number::Complex { .. } => {
            return Err(source.unsupported(number.start(), "a complex number"));
        }
    };
    let sign = if is_negative { Sign::Minus } else { Sign::Plus };
    let number = BigInt::from_biguint(sign, number);
    Ok(i32::try_from(&number).map_or_else(
        |_| Literal::Large(Constant::Int(number.to_str_radix(16))),
        Literal::Small,
    ))
}

fn integer(source: &Source<'_>, node: &impl Ranged, int: &Int) -> Result<BigUint, CompileError> {
    // For numbers above 64 bits, this is the text from the source.
    let text = int.to_string().replace('_', "").to_ascii_lowercase();
    let (digits, radix) = match text.get(..2) {
        Some("0x") => (text.get(2..), 16),
        Some("0o") => (text.get(2..), 8),
        Some("0b") => (text.get(2..), 2),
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
            (Some(text.as_str()), 10)
        }
    };
    digits
        .and_then(|digits| BigUint::parse_bytes(digits.as_bytes(), radix))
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
