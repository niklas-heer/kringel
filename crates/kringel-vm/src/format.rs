//! Format specifications and number formatting.
//!
//! This is the core of `format`, f-strings, `%` and `repr` of floats. It works
//! on plain Rust values and does not know the engine.

#![allow(
    dead_code,
    reason = "the types that use this module come in later tasks"
)]

use std::fmt::Write;
use std::iter;
use std::str::Chars;

use num_bigint::{BigInt, Sign as IntSign};

use crate::error::{ErrorKind, Raised};
use crate::types::str::characters::decimal_digit;

/// One object has at most 4 GiB, so that text lengths fit into 32 bits.
const MAX_BYTES: usize = 0xFFFF_FFFF;

/// The largest width that `CPython` can store.
const MAX_WIDTH: usize = isize::MAX.unsigned_abs();

/// The largest precision that `CPython` accepts for floats.
const MAX_FLOAT_PRECISION: usize = 2_147_483_647;

/// No float has more digits than this, so all further ones are zeros. Rust panics
/// if it should write more than 65,535 digits.
const MAX_EXACT_DIGITS: usize = 1100;

/// `CPython` refuses to read and write longer integers, because that takes too long.
pub const MAX_INT_DIGITS: usize = 4300;

/// The size of the largest integer with [`MAX_INT_DIGITS`] digits, in bits.
const MAX_INT_BITS: u64 = 14_285;

fn value_error(message: impl Into<String>) -> Raised {
    Raised::new(ErrorKind::ValueError, message)
}

fn memory_error() -> Raised {
    Raised::new(ErrorKind::MemoryError, "")
}

/// Where the padding goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Right,
    Center,
    /// Between the sign and the digits.
    AfterSign,
}

impl Align {
    const fn read(character: char) -> Option<Self> {
        match character {
            '<' => Some(Self::Left),
            '>' => Some(Self::Right),
            '^' => Some(Self::Center),
            '=' => Some(Self::AfterSign),
            _ => None,
        }
    }
}

/// What to write for the sign of a number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sign {
    /// `+` before positive numbers.
    Plus,
    /// Nothing before positive numbers, which is the default.
    Minus,
    /// A space before positive numbers.
    Space,
}

impl Sign {
    const fn read(character: char) -> Option<Self> {
        match character {
            '+' => Some(Self::Plus),
            '-' => Some(Self::Minus),
            ' ' => Some(Self::Space),
            _ => None,
        }
    }
}

/// The text after the colon in `f'{value:*>+10,.2f}'`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FormatSpec {
    pub fill: Option<char>,
    pub align: Option<Align>,
    pub sign: Option<Sign>,
    /// `z`: a number that rounds to zero has no minus sign.
    pub z: bool,
    /// `#`
    pub alternate: bool,
    /// `0` before the width. It is not set if there is a fill character.
    pub zero: bool,
    pub width: Option<usize>,
    /// The separator, `,` or `_`.
    pub grouping: Option<char>,
    pub precision: Option<usize>,
    pub kind: Option<char>,
    /// The whole text, if it is invalid because it continues after the kind. The
    /// error names the type of the value, which `parse` does not know.
    invalid: Option<String>,
}

impl FormatSpec {
    /// Reads a specification.
    ///
    /// Some mistakes depend on the value. The functions that format report them.
    pub fn parse(text: &str) -> Result<Self, Raised> {
        const TOO_LARGE: &str = "Too many decimal digits in format string";

        let mut spec = Self::default();
        let mut chars = text.chars();

        // An alignment as the second character makes the first one the fill.
        let mut after_fill = chars.clone();
        let fill = after_fill.next();
        if let Some(align) = take(&mut after_fill, Align::read) {
            spec.fill = fill;
            spec.align = Some(align);
            chars = after_fill;
        } else {
            spec.align = take(&mut chars, Align::read);
        }
        spec.sign = take(&mut chars, Sign::read);
        spec.z = take_char(&mut chars, 'z');
        spec.alternate = take_char(&mut chars, '#');
        spec.zero = spec.fill.is_none() && take_char(&mut chars, '0');
        spec.width = take_number(&mut chars, decimal_digit, MAX_WIDTH, TOO_LARGE)?;

        let has_comma = take_char(&mut chars, ',');
        let has_underscore = take_char(&mut chars, '_');
        if has_underscore && (has_comma || chars.as_str().starts_with(',')) {
            return Err(value_error("Cannot specify both ',' and '_'."));
        }
        spec.grouping = match (has_comma, has_underscore) {
            (true, _) => Some(','),
            (_, true) => Some('_'),
            _ => None,
        };

        if take_char(&mut chars, '.') {
            spec.precision = take_number(&mut chars, decimal_digit, MAX_WIDTH, TOO_LARGE)?;
            if spec.precision.is_none() {
                return Err(value_error("Format specifier missing precision"));
            }
        }
        spec.kind = chars.next();
        if chars.next().is_some() {
            spec.invalid = Some(text.to_owned());
        }
        Ok(spec)
    }

    /// Returns the kind after the checks that are the same for all types.
    ///
    /// Like in `CPython`, a float without a kind has the default `\0`.
    fn checked_kind(&self, default: char, type_name: &str) -> Result<char, Raised> {
        if let Some(text) = &self.invalid {
            return Err(value_error(format!(
                "Invalid format specifier '{text}' for object of type '{type_name}'"
            )));
        }
        let kind = self.kind.unwrap_or(default);
        if let Some(separator) = self.grouping {
            let is_allowed = match kind {
                'd' | 'e' | 'E' | 'f' | 'F' | 'g' | 'G' | '%' | '\0' => true,
                'b' | 'o' | 'x' | 'X' => separator == '_',
                _ => false,
            };
            if !is_allowed {
                let kind = show_kind(kind);
                return Err(value_error(format!(
                    "Cannot specify '{separator}' with '{kind}'."
                )));
            }
        }
        Ok(kind)
    }

    /// The fill character of numbers and text.
    fn fill(&self) -> char {
        self.fill.unwrap_or(if self.zero { '0' } else { ' ' })
    }
}

fn unknown_kind(kind: char, type_name: &str) -> Raised {
    let kind = show_kind(kind);
    value_error(format!(
        "Unknown format code '{kind}' for object of type '{type_name}'"
    ))
}

/// Shows a kind in an error message, as `CPython` does.
fn show_kind(kind: char) -> String {
    if matches!(kind, '!'..='\u{7f}') {
        kind.to_string()
    } else {
        format!("\\x{:x}", u32::from(kind))
    }
}

/// Consumes the next character if `read` accepts it.
fn take<T>(chars: &mut Chars<'_>, read: impl Fn(char) -> Option<T>) -> Option<T> {
    let mut rest = chars.clone();
    let value = read(rest.next()?)?;
    *chars = rest;
    Some(value)
}

fn take_char(chars: &mut Chars<'_>, expected: char) -> bool {
    take(chars, |character| (character == expected).then_some(())).is_some()
}

/// Consumes the digits that `read` accepts. A number above `max` raises a `ValueError`.
fn take_number(
    chars: &mut Chars<'_>,
    read: fn(char) -> Option<u32>,
    max: usize,
    message: &str,
) -> Result<Option<usize>, Raised> {
    let mut number = None;
    while let Some(digit) = take(chars, read) {
        let next = usize::try_from(digit)
            .ok()
            .and_then(|digit| {
                let tens = number.unwrap_or(0_usize).checked_mul(10)?;
                tens.checked_add(digit)
            })
            .filter(|&next| next <= max)
            .ok_or_else(|| value_error(message))?;
        number = Some(next);
    }
    Ok(number)
}

/// Creates an empty string with room for `bytes`.
fn text_with_capacity(bytes: usize) -> Result<String, Raised> {
    let mut text = String::new();
    if bytes > MAX_BYTES || text.try_reserve_exact(bytes).is_err() {
        return Err(memory_error());
    }
    Ok(text)
}

/// Appends `character` many times. This is much faster for large counts than to
/// append single characters.
pub fn push_repeated(text: &mut String, character: char, count: usize) {
    const CHUNK: usize = 1024;
    let mut rest = count;
    if rest >= CHUNK {
        let chunk: String = iter::repeat_n(character, CHUNK).collect();
        while let Some(next) = rest.checked_sub(CHUNK) {
            text.push_str(&chunk);
            rest = next;
        }
    }
    text.extend(iter::repeat_n(character, rest));
}

/// Formats a string. The caller handles an empty specification of a subclass.
pub fn format_str(value: &str, spec: &FormatSpec, type_name: &str) -> Result<String, Raised> {
    let kind = spec.checked_kind('s', type_name)?;
    if kind != 's' {
        return Err(unknown_kind(kind, type_name));
    }
    let not_allowed = |what: &str| {
        Err(value_error(format!(
            "{what} not allowed in string format specifier"
        )))
    };
    match spec.sign {
        Some(Sign::Space) => return not_allowed("Space"),
        Some(Sign::Plus | Sign::Minus) => return not_allowed("Sign"),
        None => {}
    }
    if spec.z {
        return not_allowed("Negative zero coercion (z)");
    }
    if spec.alternate {
        return not_allowed("Alternate form (#)");
    }
    if spec.align == Some(Align::AfterSign) {
        return not_allowed("'=' alignment");
    }

    let end = spec
        .precision
        .and_then(|precision| value.char_indices().nth(precision))
        .map_or(value.len(), |(index, _)| index);
    let shown = value.get(..end).unwrap_or(value);
    Number {
        is_negative: false,
        prefix: "",
        digits: "",
        rest: shown,
        group_size: 3,
    }
    .write(spec, Align::Left)
}

/// Formats an integer.
///
/// An empty specification gives the digits. `CPython` uses `str(value)` for it,
/// so the caller must handle `bool` and other subclasses.
pub fn format_int(value: &BigInt, spec: &FormatSpec, type_name: &str) -> Result<String, Raised> {
    let kind = spec.checked_kind('d', type_name)?;
    let (radix, prefix) = match kind {
        'b' => (2, "0b"),
        'o' => (8, "0o"),
        'x' => (16, "0x"),
        'X' => (16, "0X"),
        'c' | 'd' | 'n' => (10, ""),
        'e' | 'E' | 'f' | 'F' | 'g' | 'G' | '%' => {
            return write_float(int_to_float(value)?, spec, kind);
        }
        _ => return Err(unknown_kind(kind, type_name)),
    };
    if spec.precision.is_some() {
        return Err(value_error(
            "Precision not allowed in integer format specifier",
        ));
    }
    if spec.z {
        return Err(value_error(
            "Negative zero coercion (z) not allowed in integer format specifier",
        ));
    }
    if kind == 'c' {
        return format_character(value, spec);
    }

    let mut digits = if radix == 10 {
        decimal_digits(value)?
    } else {
        value.magnitude().to_str_radix(radix)
    };
    if kind == 'X' {
        digits.make_ascii_uppercase();
    }
    Number {
        is_negative: value.sign() == IntSign::Minus,
        prefix: if spec.alternate { prefix } else { "" },
        digits: &digits,
        rest: "",
        group_size: if radix == 10 { 3 } else { 4 },
    }
    .write(spec, Align::Right)
}

/// Writes the character with the number `value`.
fn format_character(value: &BigInt, spec: &FormatSpec) -> Result<String, Raised> {
    if spec.sign.is_some() {
        return Err(value_error(
            "Sign not allowed with integer format specifier 'c'",
        ));
    }
    if spec.alternate {
        return Err(value_error(
            "Alternate form (#) not allowed with integer format specifier 'c'",
        ));
    }
    let overflow = |message| Raised::new(ErrorKind::OverflowError, message);
    let number =
        i64::try_from(value).map_err(|_| overflow("Python int too large to convert to C long"))?;
    let code = u32::try_from(number)
        .ok()
        .filter(|&code| code <= u32::from(char::MAX))
        .ok_or_else(|| overflow("%c arg not in range(0x110000)"))?;
    let character = char::from_u32(code).ok_or_else(|| {
        Raised::new(
            ErrorKind::NotImplementedError,
            "lone surrogates are not supported",
        )
    })?;
    Number {
        is_negative: false,
        prefix: "",
        digits: "",
        rest: character.encode_utf8(&mut [0; 4]),
        group_size: 3,
    }
    .write(spec, Align::Right)
}

/// The decimal digits without a sign.
fn decimal_digits(value: &BigInt) -> Result<String, Raised> {
    // The time to convert a number grows with the square of its size, so check
    // the size first. A number of exactly this size can have one digit too many.
    if value.bits() <= MAX_INT_BITS {
        let digits = value.magnitude().to_string();
        if digits.len() <= MAX_INT_DIGITS {
            return Ok(digits);
        }
    }
    Err(value_error(format!(
        "Exceeds the limit ({MAX_INT_DIGITS} digits) for integer string conversion; \
         use sys.set_int_max_str_digits() to increase the limit"
    )))
}

/// Converts to the nearest float.
fn int_to_float(value: &BigInt) -> Result<f64, Raised> {
    // Larger numbers would only take time. Reading the digits rounds correctly.
    (value.bits() <= 1024)
        .then(|| value.to_string().parse::<f64>().ok())
        .flatten()
        .filter(|float| float.is_finite())
        .ok_or_else(|| {
            Raised::new(
                ErrorKind::OverflowError,
                "int too large to convert to float",
            )
        })
}

/// A number whose digits are known, but not its sign, separators and padding.
///
/// Text uses it too. All of the text is in `rest`.
struct Number<'a> {
    is_negative: bool,
    prefix: &'a str,
    /// The ASCII digits before the point. They get separators.
    digits: &'a str,
    /// Everything after these digits.
    rest: &'a str,
    /// How many digits are between two separators.
    group_size: usize,
}

impl Number<'_> {
    /// Adds the sign, the separators and the padding. A specification without an
    /// alignment uses `default_align`.
    fn write(&self, spec: &FormatSpec, default_align: Align) -> Result<String, Raised> {
        let sign = match spec.sign {
            _ if self.is_negative => "-",
            Some(Sign::Plus) => "+",
            Some(Sign::Space) => " ",
            Some(Sign::Minus) | None => "",
        };
        let width = spec.width.unwrap_or(0);
        let fill = spec.fill();
        let align = spec.align.unwrap_or(match default_align {
            // Only numbers have this default, and `0` pads them after the sign.
            Align::Right if spec.zero => Align::AfterSign,
            other => other,
        });

        let other_chars = sign
            .len()
            .saturating_add(self.prefix.len())
            .saturating_add(self.rest.chars().count());
        // Zeros after the sign count as digits, so they get separators too.
        let digit_width = if fill == '0' && align == Align::AfterSign && !self.digits.is_empty() {
            width.saturating_sub(other_chars)
        } else {
            0
        };
        let digit_count = self
            .digits
            .len()
            .max(self.digits_for_width(digit_width, spec));
        let separators = self.separators(digit_count, spec);
        let digit_chars = digit_count.saturating_add(separators);

        let padding = width.saturating_sub(other_chars.saturating_add(digit_chars));
        let (left, inner) = match align {
            Align::Left => (0, 0),
            Align::Right => (padding, 0),
            Align::Center => (padding / 2, 0),
            Align::AfterSign => (0, padding),
        };
        let right = padding.saturating_sub(left).saturating_sub(inner);

        let bytes = padding
            .saturating_mul(fill.len_utf8())
            .saturating_add(sign.len())
            .saturating_add(self.prefix.len())
            .saturating_add(digit_chars)
            .saturating_add(self.rest.len());
        let mut text = text_with_capacity(bytes)?;
        push_repeated(&mut text, fill, left);
        text.push_str(sign);
        text.push_str(self.prefix);
        push_repeated(&mut text, fill, inner);
        self.push_digits(&mut text, digit_count, spec);
        text.push_str(self.rest);
        push_repeated(&mut text, fill, right);
        Ok(text)
    }

    /// How many digits it takes to fill `width` together with the separators. The
    /// result can be one character wider, because no number starts with a separator.
    fn digits_for_width(&self, width: usize, spec: &FormatSpec) -> usize {
        if spec.grouping.is_none() {
            return width;
        }
        let separators = width
            .saturating_sub(1)
            .checked_div(self.group_size.saturating_add(1));
        width.saturating_sub(separators.unwrap_or(0))
    }

    fn separators(&self, digit_count: usize, spec: &FormatSpec) -> usize {
        if spec.grouping.is_none() {
            return 0;
        }
        digit_count
            .saturating_sub(1)
            .checked_div(self.group_size)
            .unwrap_or(0)
    }

    /// Writes the digits with leading zeros and separators.
    fn push_digits(&self, text: &mut String, digit_count: usize, spec: &FormatSpec) {
        let zeros = digit_count.saturating_sub(self.digits.len());
        let Some(separator) = spec.grouping else {
            push_repeated(text, '0', zeros);
            text.push_str(self.digits);
            return;
        };
        let digits = iter::repeat_n('0', zeros).chain(self.digits.chars());
        for (index, digit) in digits.enumerate() {
            let remaining = digit_count.saturating_sub(index);
            if index > 0 && remaining.is_multiple_of(self.group_size) {
                text.push(separator);
            }
            text.push(digit);
        }
    }
}

/// Formats a float.
///
/// An empty specification gives the same as [`float_repr`]. `CPython` uses
/// `str(value)` for it, so the caller must handle subclasses.
pub fn format_float(value: f64, spec: &FormatSpec, type_name: &str) -> Result<String, Raised> {
    let kind = spec.checked_kind('\0', type_name)?;
    match kind {
        '\0' | 'e' | 'E' | 'f' | 'F' | 'g' | 'G' | 'n' | '%' => write_float(value, spec, kind),
        _ => Err(unknown_kind(kind, type_name)),
    }
}

/// Writes a float with a valid `kind`. `\0` means that there is none.
fn write_float(value: f64, spec: &FormatSpec, kind: char) -> Result<String, Raised> {
    if spec
        .precision
        .is_some_and(|precision| precision > MAX_FLOAT_PRECISION)
    {
        return Err(value_error("precision too big"));
    }
    // Check this before writing the digits, which can take gigabytes. The precision
    // is below this limit already.
    if spec.width.is_some_and(|width| width > MAX_BYTES) {
        return Err(memory_error());
    }
    let value = if kind == '%' { value * 100.0 } else { value };
    let precision = spec.precision.unwrap_or(6);
    let magnitude = value.abs();
    let mut text = if value.is_finite() {
        match kind {
            'f' | 'F' | '%' => fixed(magnitude, precision, spec.alternate)?,
            'e' | 'E' => scientific(magnitude, precision, spec.alternate)?,
            '\0' if spec.precision.is_none() => shortest(magnitude, spec.alternate),
            _ => general(magnitude, precision, spec.alternate, kind == '\0')?,
        }
    } else {
        let name = if value.is_nan() { "nan" } else { "inf" };
        name.to_owned()
    };
    if kind.is_ascii_uppercase() {
        text.make_ascii_uppercase();
    }
    // NaN has no sign in Python.
    let is_negative = value.is_sign_negative()
        && !value.is_nan()
        && !(spec.z && value.is_finite() && is_zero(&text));
    if kind == '%' {
        text.push('%');
    }

    let digits_end = text
        .find(|character: char| !character.is_ascii_digit())
        .unwrap_or(text.len());
    let (digits, rest) = text.split_at_checked(digits_end).unwrap_or((&text, ""));
    Number {
        is_negative,
        prefix: "",
        digits,
        rest,
        group_size: 3,
    }
    .write(spec, Align::Right)
}

/// Whether a written number has only zeros before its exponent.
fn is_zero(text: &str) -> bool {
    text.bytes()
        .take_while(|byte| !byte.eq_ignore_ascii_case(&b'e'))
        .all(|byte| matches!(byte, b'0' | b'.'))
}

/// Writes `12.50`. The number must be finite and not negative, also below.
fn fixed(value: f64, precision: usize, alternate: bool) -> Result<String, Raised> {
    // The largest float has 309 digits before the point.
    let mut text = text_with_capacity(precision.saturating_add(320))?;
    let exact = precision.min(MAX_EXACT_DIGITS);
    // Writing to a string cannot fail.
    let _ = write!(text, "{value:.exact$}");
    push_repeated(&mut text, '0', precision.saturating_sub(exact));
    if alternate && precision == 0 {
        text.push('.');
    }
    Ok(text)
}

/// Writes `1.250000e+01`.
fn scientific(value: f64, precision: usize, alternate: bool) -> Result<String, Raised> {
    let digits = Digits::rounded(value, precision.saturating_add(1), true)?;
    digits.with_exponent(alternate)
}

/// Writes `12.5` with at most `precision` digits.
fn general(
    value: f64,
    precision: usize,
    alternate: bool,
    needs_fraction: bool,
) -> Result<String, Raised> {
    let precision = precision.max(1);
    let digits = Digits::rounded(value, precision, alternate)?;
    let limit = if needs_fraction {
        precision.saturating_sub(1)
    } else {
        precision
    };
    // `None` means that there are no digits before the point.
    let point = usize::try_from(digits.exponent).ok();
    if digits.exponent < -4 || point.is_some_and(|point| point >= limit) {
        digits.with_exponent(alternate)
    } else {
        digits.with_point(alternate, needs_fraction)
    }
}

/// Writes the fewest digits that give the same float again.
fn shortest(value: f64, alternate: bool) -> String {
    let digits = Digits::shortest(value);
    let text = if (-4..16).contains(&digits.exponent) {
        digits.with_point(alternate, true)
    } else {
        digits.with_exponent(alternate)
    };
    // This needs only a few bytes, so it cannot be too large.
    text.unwrap_or_default()
}

/// The value `d.ddd * 10 ** exponent`.
struct Digits {
    /// At least one digit.
    digits: String,
    exponent: i32,
}

impl Digits {
    /// Reads what Rust writes for `{:e}`.
    fn read(text: &str) -> Self {
        let (mantissa, exponent) = text.split_once('e').unwrap_or((text, "0"));
        Self {
            digits: mantissa.chars().filter(char::is_ascii_digit).collect(),
            exponent: exponent.parse().unwrap_or(0),
        }
    }

    /// Finds the fewest digits that give the same float again.
    fn shortest(value: f64) -> Self {
        // Numbers with up to 15 digits are different floats, so below that only
        // one choice of digits is possible.
        const MIN_AMBIGUOUS_DIGITS: usize = 15;

        let text = format!("{value:e}");
        let result = Self::read(&text);
        if result.digits.len() < MIN_AMBIGUOUS_DIGITS {
            return result;
        }
        // If two choices are equally close, Rust takes the larger one and CPython
        // the even one, as in 111017976886654.125. Rust rounds to even only if it
        // knows the number of digits. That can give another float next to a power
        // of two, where the floats below are closer together.
        let after_point = result.digits.len().saturating_sub(1);
        let even = format!("{value:.after_point$e}");
        if even != text && even.parse() == Ok(value) {
            Self::read(&even)
        } else {
            result
        }
    }

    /// Rounds to `count` digits, which must not be 0.
    fn rounded(value: f64, count: usize, keep_zeros: bool) -> Result<Self, Raised> {
        let after_point = count.saturating_sub(1);
        let exact = after_point.min(MAX_EXACT_DIGITS);
        let mut result = Self::read(&format!("{value:.exact$e}"));
        if keep_zeros {
            let mut digits = text_with_capacity(count)?;
            digits.push_str(&result.digits);
            push_repeated(&mut digits, '0', after_point.saturating_sub(exact));
            result.digits = digits;
        } else {
            let length = result.digits.trim_end_matches('0').len();
            result.digits.truncate(length.max(1));
        }
        Ok(result)
    }

    fn with_exponent(&self, alternate: bool) -> Result<String, Raised> {
        let (first, others) = self.digits.split_at_checked(1).unwrap_or(("0", ""));
        let mut text = text_with_capacity(self.digits.len().saturating_add(8))?;
        text.push_str(first);
        if alternate || !others.is_empty() {
            text.push('.');
        }
        text.push_str(others);
        let _ = write!(text, "e{:+03}", self.exponent);
        Ok(text)
    }

    fn with_point(&self, alternate: bool, needs_fraction: bool) -> Result<String, Raised> {
        let shift = usize::try_from(self.exponent.unsigned_abs()).unwrap_or(0);
        let capacity = self.digits.len().saturating_add(shift).saturating_add(3);
        let mut text = text_with_capacity(capacity)?;
        if self.exponent < 0 {
            text.push_str("0.");
            push_repeated(&mut text, '0', shift.saturating_sub(1));
            text.push_str(&self.digits);
            return Ok(text);
        }
        let before_point = shift.saturating_add(1);
        let (whole, fraction) = self
            .digits
            .split_at_checked(before_point)
            .unwrap_or((&self.digits, ""));
        text.push_str(whole);
        push_repeated(&mut text, '0', before_point.saturating_sub(whole.len()));
        if !fraction.is_empty() {
            text.push('.');
            text.push_str(fraction);
        } else if needs_fraction {
            text.push_str(".0");
        } else if alternate {
            text.push('.');
        }
        Ok(text)
    }
}

/// `repr(value)`, which is also `str(value)`.
pub fn float_repr(value: f64) -> String {
    if value.is_nan() {
        return "nan".to_owned();
    }
    let magnitude = if value.is_finite() {
        shortest(value.abs(), false)
    } else {
        "inf".to_owned()
    };
    if value.is_sign_negative() {
        format!("-{magnitude}")
    } else {
        magnitude
    }
}

/// Reads a float like `float(text)`. `None` means that the text is invalid.
///
/// Digits of other scripts, which `CPython` accepts, are invalid here.
pub fn parse_float(text: &str) -> Option<f64> {
    let text = text.trim();
    if !text.contains('_') {
        return text.parse().ok();
    }
    // Every underscore must be between two digits.
    let mut pieces = text.split('_').peekable();
    let mut is_first = true;
    while let Some(piece) = pieces.next() {
        let starts_well = is_first || piece.starts_with(|next: char| next.is_ascii_digit());
        let ends_well =
            pieces.peek().is_none() || piece.ends_with(|last: char| last.is_ascii_digit());
        if !starts_well || !ends_well {
            return None;
        }
        is_first = false;
    }
    text.replace('_', "").parse().ok()
}

/// A number in a `%` format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PercentSize {
    Number(usize),
    /// `*`, which takes the number from the arguments.
    Argument,
}

/// The options between `%` and the kind.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PercentFlags {
    /// `-`: the padding is on the right.
    pub left: bool,
    /// `+` or a space. If both are given, `+` wins.
    pub sign: Option<Sign>,
    /// `#`
    pub alternate: bool,
    /// `0`: numbers are padded with zeros.
    pub zero: bool,
    pub width: Option<PercentSize>,
    pub precision: Option<PercentSize>,
}

/// A part of a format for the `%` operator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PercentPart<'a> {
    /// Text to copy. `%%` becomes the text `%`.
    Text(&'a str),
    Value(PercentValue<'a>),
}

/// A place for an argument, such as `%(key)-5.2f`.
///
/// `CPython` takes the arguments while it reads the format. So after a mistake, this has
/// everything that was read before it, and the caller takes those arguments first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PercentValue<'a> {
    /// Whether there is a `(`. Only then can `key` be set.
    pub has_key: bool,
    pub key: Option<&'a str>,
    pub flags: PercentFlags,
    /// One of `diouxXeEfFgGcrsa`, except after a mistake.
    pub kind: Option<char>,
    pub mistake: Option<Raised>,
}

/// Splits a format for the `%` operator. The iterator ends after the first mistake.
///
/// The caller must format each part before it asks for the next one. `CPython`
/// does the same, so `'%d %y' % 'a'` complains about the argument for `%d` and
/// never reaches the mistake in `%y`.
pub fn parse_percent(format: &str) -> impl Iterator<Item = PercentPart<'_>> {
    let mut rest = format;
    iter::from_fn(move || {
        let text_end = rest.find('%').unwrap_or(rest.len());
        let (text, others) = rest.split_at_checked(text_end)?;
        if !text.is_empty() {
            rest = others;
            return Some(PercentPart::Text(text));
        }
        let mut chars = others.chars();
        // This is the `%`, or the end of the format.
        chars.next()?;
        if take_char(&mut chars, '%') {
            rest = chars.as_str();
            return Some(PercentPart::Text("%"));
        }
        let mut value = PercentValue::default();
        value.mistake = read_percent_value(format, &mut chars, &mut value).err();
        rest = if value.mistake.is_none() {
            chars.as_str()
        } else {
            ""
        };
        Some(PercentPart::Value(value))
    })
}

/// Reads what follows a `%`. `chars` is the end of `format`.
fn read_percent_value<'a>(
    format: &str,
    chars: &mut Chars<'a>,
    value: &mut PercentValue<'a>,
) -> Result<(), Raised> {
    value.has_key = take_char(chars, '(');
    if value.has_key {
        value.key = take_key(chars);
        if value.key.is_none() {
            return Err(value_error("incomplete format key"));
        }
    }

    let flags = &mut value.flags;
    while let Some(flag) = take(chars, |flag| "-+ #0".contains(flag).then_some(flag)) {
        match flag {
            '-' => flags.left = true,
            '+' => flags.sign = Some(Sign::Plus),
            ' ' => flags.sign = flags.sign.or(Some(Sign::Space)),
            '#' => flags.alternate = true,
            _ => flags.zero = true,
        }
    }
    flags.width = take_size(chars, MAX_WIDTH, "width too big")?;
    if take_char(chars, '.') {
        let precision = take_size(chars, MAX_FLOAT_PRECISION, "precision too big")?;
        flags.precision = precision.or(Some(PercentSize::Number(0)));
    }
    // C needs these for the size of the number. Python ignores one of them.
    take(chars, |size| matches!(size, 'h' | 'l' | 'L').then_some(()));

    let from_kind = chars.as_str();
    let kind = chars
        .next()
        .ok_or_else(|| value_error("incomplete format"))?;
    value.kind = Some(kind);
    if !"diouxXeEfFgGcrsa".contains(kind) {
        let shown = if matches!(kind, '\u{1f}'..='~') {
            kind
        } else {
            '?'
        };
        let code = u32::from(kind);
        let index = format
            .chars()
            .count()
            .saturating_sub(from_kind.chars().count());
        return Err(value_error(format!(
            "unsupported format character '{shown}' ({code:#x}) at index {index}"
        )));
    }
    Ok(())
}

/// Reads up to the parenthesis that closes the key. A key can contain pairs of
/// parentheses.
fn take_key<'a>(chars: &mut Chars<'a>) -> Option<&'a str> {
    let text = chars.as_str();
    let mut depth = 0_usize;
    for (index, character) in text.char_indices() {
        match character {
            '(' => depth = depth.saturating_add(1),
            ')' if depth == 0 => {
                let (key, rest) = text.split_at_checked(index)?;
                *chars = rest.chars();
                chars.next();
                return Some(key);
            }
            ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    None
}

fn take_size(
    chars: &mut Chars<'_>,
    max: usize,
    message: &str,
) -> Result<Option<PercentSize>, Raised> {
    if take_char(chars, '*') {
        return Ok(Some(PercentSize::Argument));
    }
    // Unlike in a specification for `format`, only these ten digits count.
    let ascii_digit = |character: char| character.to_digit(10);
    Ok(take_number(chars, ascii_digit, max, message)?.map(PercentSize::Number))
}

#[cfg(test)]
#[allow(
    clippy::arithmetic_side_effects,
    reason = "a panic in a test is a failed test"
)]
mod tests {
    use std::io::Write as _;
    use std::process::{Command, Stdio};

    use super::*;

    const GRINNING: char = '\u{1f600}';

    /// Shows a result like the `show` function of [`cpython`].
    fn show(result: Result<String, Raised>) -> String {
        result.unwrap_or_else(|error| format!("{}: {}", error.kind.class_name(), error.message))
    }

    fn spec(text: &str) -> FormatSpec {
        FormatSpec::parse(text).unwrap()
    }

    /// A value to format.
    #[derive(Debug, Clone)]
    enum Operand {
        Int(BigInt),
        Float(f64),
        Str(&'static str),
    }

    impl Operand {
        fn format(&self, text: &str) -> String {
            show(FormatSpec::parse(text).and_then(|spec| match self {
                Self::Int(value) => format_int(value, &spec, "int"),
                Self::Float(value) => format_float(*value, &spec, "float"),
                Self::Str(value) => format_str(value, &spec, "str"),
            }))
        }

        fn python(&self) -> String {
            match self {
                // Python does not read decimal numbers with more than 4,300 digits.
                Self::Int(value) => format!("{value:#x}"),
                Self::Float(value) => format!("double({})", value.to_bits()),
                Self::Str(value) => python_str(value),
            }
        }
    }

    fn int(digits: &str) -> Operand {
        Operand::Int(digits.parse().unwrap())
    }

    /// A Python literal for `text`.
    fn python_str(text: &str) -> String {
        let mut literal = String::from("'");
        for character in text.chars() {
            write!(literal, "\\U{:08x}", u32::from(character)).unwrap();
        }
        literal + "'"
    }

    fn python_list(items: impl IntoIterator<Item = String>) -> String {
        format!("[{}]", items.into_iter().collect::<Vec<_>>().join(","))
    }

    /// Runs one `CPython` process and returns everything that `body` shows.
    fn cpython(body: &str) -> Vec<String> {
        // No result contains the record separator, but some contain a line break.
        const PRELUDE: &str = "
import struct, sys
results = []
def double(bits):
    return struct.unpack('<d', bits.to_bytes(8, 'little'))[0]
def show(function, *arguments):
    try:
        result = str(function(*arguments))
    except Exception as error:
        result = f'{type(error).__name__}: {error}'
    results.append(result + '\\x1e')
";
        const END: &str = "\nsys.stdout.buffer.write(''.join(results).encode())\n";
        let mut python = Command::new("python3.12")
            .arg("-")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("the tests need python3.12");
        let mut input = python.stdin.take().unwrap();
        write!(input, "{PRELUDE}{body}{END}").unwrap();
        drop(input);
        let output = python.wait_with_output().unwrap();
        assert!(output.status.success());
        let text = String::from_utf8(output.stdout).unwrap();
        let mut results: Vec<_> = text.split('\u{1e}').map(str::to_owned).collect();
        assert_eq!(results.pop().as_deref(), Some(""));
        results
    }

    /// Formats every operand with every specification, here and in `CPython`.
    fn compare_formats(operands: &[Operand], specs: &[String]) {
        let expected = cpython(&format!(
            "specs = {}\nfor value in {}:\n    for spec in specs: show(format, value, spec)",
            python_list(specs.iter().map(|spec| python_str(spec))),
            python_list(operands.iter().map(Operand::python)),
        ));
        assert_eq!(expected.len(), operands.len() * specs.len());
        let mut expected = expected.iter();
        for operand in operands {
            for spec in specs {
                assert_eq!(
                    Some(&operand.format(spec)),
                    expected.next(),
                    "format({operand:?}, {spec:?})"
                );
            }
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "Miri cannot start other programs")]
    fn all_combinations_match_cpython() {
        const PREFIXES: [&str; 12] = [
            "", "<", "*>+", "é^ ", "=-", "+", " ", "#", "z", "x=+z#", "0", "^+#0",
        ];
        const WIDTHS: [&str; 6] = ["", "1", "8", "23", "12,", "9_"];
        const PRECISIONS: [&str; 5] = ["", ".0", ".1", ".3", ".17"];
        const KINDS: [&str; 16] = [
            "", "b", "c", "d", "e", "E", "f", "F", "g", "G", "n", "o", "s", "x", "X", "%",
        ];
        let operands = [
            int("0"),
            int("7"),
            int("-1"),
            int("65"),
            int("-1234"),
            int("8364"),
            int("1234567"),
            int("-140737488355329"),
            int("1267650600228229401496703205376"),
            Operand::Float(0.0),
            Operand::Float(-0.0),
            Operand::Float(1.5),
            Operand::Float(-0.04),
            Operand::Float(99.95),
            Operand::Float(1_234_567.891),
            Operand::Float(-1e16),
            Operand::Float(5e-324),
            Operand::Float(f64::MAX),
            Operand::Float(f64::NEG_INFINITY),
            Operand::Float(f64::NAN),
            Operand::Str(""),
            Operand::Str("aé\u{1f600}b"),
        ];
        let mut specs = Vec::new();
        for prefix in PREFIXES {
            for width in WIDTHS {
                for precision in PRECISIONS {
                    for kind in KINDS {
                        specs.push(format!("{prefix}{width}{precision}{kind}"));
                    }
                }
            }
        }
        // An empty specification means `str(value)`, which is not our task.
        specs.retain(|spec| !spec.is_empty());
        compare_formats(&operands, &specs);
    }

    const UNUSUAL_SPECS: [&str; 82] = [
        ",s",
        ",c",
        "_c",
        ",n",
        "_n",
        ",b",
        "_b",
        ",y",
        "_é",
        ",\n",
        ",\u{7f}",
        "y",
        "é",
        "\n",
        "\u{1}",
        "\u{1f}",
        "\u{7f}",
        "\u{80}",
        "\0",
        ",\0",
        ",_",
        "_,",
        ",,",
        "__",
        ",_d",
        "5.",
        ".",
        ".x",
        "5 5",
        "dd",
        "10xyz",
        ",+c",
        ".3,s",
        "+z#010_.3dé",
        "<<5",
        "==",
        "==5",
        "0<5",
        "<05",
        "=05",
        "00005",
        "000",
        "+#=",
        "z=5",
        "-+5",
        "#z5",
        "zd",
        "zs",
        "z#x",
        "+c",
        "#c",
        "zc",
        ".3c",
        "99999999999999999999",
        ".99999999999999999999f",
        "99999999999999999999.",
        ".9223372036854775808",
        ".2147483648f",
        ".2147483648",
        ".9223372036854775807e",
        ".2147483648d",
        ".2147483648x",
        ".400f",
        ".1200e",
        ".1200g",
        "#.1200g",
        "#.1200",
        ".1200%",
        "010,",
        "011,",
        "012,",
        "013,",
        "04_x",
        "05_x",
        "06_x",
        "#010_X",
        "#010_b",
        "\u{1f600}^9",
        "0=9",
        "0=9,",
        "0>9,",
        "x=9,",
    ];

    #[test]
    #[cfg_attr(miri, ignore = "Miri cannot start other programs")]
    fn unusual_specifications_match_cpython() {
        let operands = [
            int("0"),
            int("-31"),
            int("1114111"),
            int("1114112"),
            int("123456789"),
            Operand::Int(BigInt::from(10).pow(30)),
            Operand::Int(BigInt::from(10).pow(400)),
            Operand::Int(BigInt::from(-10).pow(5001)),
            Operand::Float(-0.0),
            Operand::Float(1.0),
            Operand::Float(-1234.5),
            Operand::Float(0.1),
            Operand::Float(1e100),
            Operand::Float(f64::MIN_POSITIVE),
            Operand::Float(f64::INFINITY),
            Operand::Str("a"),
        ];
        compare_formats(&operands, &UNUSUAL_SPECS.map(str::to_owned));
    }

    #[test]
    #[cfg_attr(miri, ignore = "Miri cannot start other programs")]
    fn large_integers_become_floats_like_in_cpython() {
        let one = BigInt::from(1);
        let mut operands = Vec::new();
        for shift in [53_u32, 54, 63, 64, 100, 970, 1023, 1024] {
            let power: BigInt = one.clone() << shift;
            // Half of the distance between two floats, where rounding is hard.
            let half: BigInt = one.clone() << (shift - 53);
            for number in [
                power.clone(),
                &power - 1,
                &power + &half,
                &power + &half + 1,
                &power + &half * 3,
                &power - &half,
                &power - &half - 1,
            ] {
                operands.push(Operand::Int(-&number));
                operands.push(Operand::Int(number));
            }
        }
        compare_formats(&operands, &["f", ".17g", "e", "%"].map(str::to_owned));
    }

    /// The splitmix64 generator, which is enough for test data.
    struct Random(u64);

    impl Random {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut bits = self.0;
            bits = (bits ^ (bits >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            bits = (bits ^ (bits >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            bits ^ (bits >> 31)
        }

        /// A third of the numbers has any exponent. The others are more usual ones.
        fn float(&mut self) -> f64 {
            let number = i32::try_from(self.next() >> 33).unwrap();
            match self.next() % 3 {
                0 => f64::from_bits(self.next()),
                1 => f64::from(number - (1 << 30)) / 1000.0,
                // These are often exactly between two results.
                _ => f64::from(number % 100_000) / 32.0,
            }
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "Miri cannot start other programs")]
    fn random_floats_match_cpython() {
        let mut random = Random(20_261_231);
        let mut floats: Vec<_> = (0..3_000).map(|_| random.float()).collect();
        // Shortest digits are hard to find next to powers of two.
        floats.extend((-1074..1024).map(|exponent| 2_f64.powi(exponent)));
        // Two choices of digits are equally close to this one.
        floats.push(f64::from_bits(0x42d9_3e18_c4dd_5f88));
        floats.extend([
            0.0,
            -0.0,
            1e16,
            9_999_999_999_999_998.0,
            1e-4,
            9.999e-5,
            1e22,
            1e23,
        ]);

        let expected = cpython(&format!(
            "for value in {}:\n    show(repr, value)\n    \
             for spec in ('.3f', 'e', 'g'): show(format, value, spec)",
            python_list(floats.iter().map(|&value| Operand::Float(value).python())),
        ));
        assert_eq!(expected.len(), floats.len() * 4);
        for (&value, expected) in floats.iter().zip(expected.chunks(4)) {
            let operand = Operand::Float(value);
            let results = [
                float_repr(value),
                operand.format(".3f"),
                operand.format("e"),
                operand.format("g"),
            ];
            assert_eq!(results, expected, "{:#x}", value.to_bits());
            let read = parse_float(&results[0]).unwrap();
            assert!(read.to_bits() == value.to_bits() || value.is_nan());
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "Miri cannot start other programs")]
    fn parse_float_matches_cpython() {
        let texts = [
            "",
            " ",
            ".",
            "+",
            "e5",
            ".e5",
            "1",
            "+1",
            "-1",
            "+-1",
            "- 1",
            "1.",
            ".5",
            "+.5",
            "1.5e3",
            "1.5E+3",
            "1e-3",
            "1e",
            "1e+",
            "1_0",
            "_1",
            "1_",
            "1__0",
            "1_.0",
            "1._0",
            "1_0.0_1e1_0",
            "1e_5",
            "1_e5",
            "-_1",
            "1e999",
            "-1e999",
            "1e-999",
            "1e99999999999999999999999",
            "inf",
            "iNf",
            "+inf",
            "-Infinity",
            "infinit",
            "in_f",
            "nan",
            "+NaN",
            "-nan",
            "nan(1)",
            "0x10",
            "1d5",
            "1f",
            "1 2",
            "é",
            "\0",
            "1\0",
            "\t\n\u{b}\u{c}\r 1 ",
            "\u{1c}1",
            "1\u{1f}",
            "\u{85}1",
            "\u{a0}1\u{3000}",
            "\u{1c}1\u{a0}",
            "\u{200b}1",
            "1\u{7f}",
            "0.1",
            "179769313486231580793e289",
            "2.4703282292062327e-324",
            "2.4703282292062328e-324",
            "9007199254740993",
        ];
        let expected = cpython(&format!(
            "for text in {}: show(float, text)",
            python_list(texts.iter().map(|text| python_str(text))),
        ));
        assert_eq!(expected.len(), texts.len());
        for (text, expected) in texts.iter().zip(expected) {
            match parse_float(text) {
                Some(value) => assert_eq!(float_repr(value), expected, "{text:?}"),
                None => assert!(expected.starts_with("ValueError"), "{text:?}: {expected}"),
            }
        }
    }

    /// The output may have 4 GiB, whatever the characters are.
    #[test]
    fn huge_results_raise_memory_errors() {
        let one = int("1");
        for text in [
            "1000000000000d",
            "01000000000000d",
            "01000000000000,d",
            "<9223372036854775807d",
            "09223372036854775807,d",
            "^1000000000000c",
            "1000000000000f",
            "4294967296x",
            // Each fill character has four bytes.
            "\u{1f600}>1500000000d",
            "\u{1f600}<1500000000",
            "\u{1f600}=1500000000e",
            // Without an early check, this writes gigabytes of digits first.
            "9223372036854775807.2147483647e",
        ] {
            assert_eq!(one.format(text), "MemoryError: ", "int, {text}");
        }
        for text in [
            "1000000000000",
            "\u{1f600}^1500000000.1f",
            "01000000000000,.3f",
            "9223372036854775807.2147483647e",
            "4294967296.2147483647",
        ] {
            assert_eq!(Operand::Float(1.0).format(text), "MemoryError: ", "{text}");
        }
        for text in ["1000000000000", "\u{1f600}^1500000000s", "é<2147483649.0"] {
            assert_eq!(Operand::Str("a").format(text), "MemoryError: ", "{text}");
        }
        // Other errors come first.
        assert_eq!(
            one.format("1000000000000y"),
            "ValueError: Unknown format code 'y' for object of type 'int'"
        );
        assert_eq!(
            one.format("1000000000000.2147483648f"),
            "ValueError: precision too big"
        );
    }

    #[test]
    fn an_impossible_allocation_raises_a_memory_error() {
        assert_eq!(show(text_with_capacity(MAX_BYTES + 1)), "MemoryError: ");
        assert_eq!(show(text_with_capacity(usize::MAX)), "MemoryError: ");
        assert_eq!(show(text_with_capacity(10)), "");
    }

    #[test]
    fn long_padding_is_complete() {
        for count in [0, 1, 1023, 1024, 1025, 5000] {
            let mut text = String::new();
            push_repeated(&mut text, GRINNING, count);
            assert_eq!(text, GRINNING.to_string().repeat(count));
        }
    }

    #[test]
    fn surrogates_are_not_supported() {
        for number in ["55296", "57343"] {
            assert_eq!(
                int(number).format("c"),
                "NotImplementedError: lone surrogates are not supported"
            );
        }
        assert_eq!(int("57344").format("c"), "\u{e000}");
    }

    #[test]
    fn errors_name_the_given_type() {
        let y = spec("y");
        let one = BigInt::from(1);
        let expected = "ValueError: Unknown format code 'y' for object of type 'Thing'";
        assert_eq!(show(format_int(&one, &y, "Thing")), expected);
        assert_eq!(show(format_float(1.0, &y, "Thing")), expected);
        assert_eq!(show(format_str("a", &y, "Thing")), expected);
        assert_eq!(
            show(format_int(&one, &spec("dd"), "Thing")),
            "ValueError: Invalid format specifier 'dd' for object of type 'Thing'"
        );
    }

    fn value(key: Option<&str>, flags: PercentFlags, kind: char) -> PercentPart<'_> {
        PercentPart::Value(PercentValue {
            has_key: key.is_some(),
            key,
            flags,
            kind: Some(kind),
            mistake: None,
        })
    }

    fn mistake_of(part: PercentPart<'_>) -> Option<Raised> {
        match part {
            PercentPart::Text(_) => None,
            PercentPart::Value(value) => value.mistake,
        }
    }

    #[test]
    fn percent_formats_are_split_into_parts() {
        let none = PercentFlags::default();
        let number = |digits| Some(PercentSize::Number(digits));
        for (format, expected) in [
            ("", vec![]),
            ("é a", vec![PercentPart::Text("é a")]),
            (
                "a%%%sé%d",
                vec![
                    PercentPart::Text("a"),
                    PercentPart::Text("%"),
                    value(None, none, 's'),
                    PercentPart::Text("é"),
                    value(None, none, 'd'),
                ],
            ),
            ("%(a(é)c)s", vec![value(Some("a(é)c"), none, 's')]),
            ("%()r", vec![value(Some(""), none, 'r')]),
            (
                "%-+ #05.3d",
                vec![value(
                    None,
                    PercentFlags {
                        left: true,
                        sign: Some(Sign::Plus),
                        alternate: true,
                        zero: true,
                        width: number(5),
                        precision: number(3),
                    },
                    'd',
                )],
            ),
            (
                "% *.*f",
                vec![value(
                    None,
                    PercentFlags {
                        sign: Some(Sign::Space),
                        width: Some(PercentSize::Argument),
                        precision: Some(PercentSize::Argument),
                        ..none
                    },
                    'f',
                )],
            ),
            (
                "%.lx",
                vec![value(
                    None,
                    PercentFlags {
                        precision: number(0),
                        ..none
                    },
                    'x',
                )],
            ),
            (
                "%9223372036854775807.2147483647hi",
                vec![value(
                    None,
                    PercentFlags {
                        width: number(9_223_372_036_854_775_807),
                        precision: number(2_147_483_647),
                        ..none
                    },
                    'i',
                )],
            ),
        ] {
            let parts: Vec<_> = parse_percent(format).collect();
            assert_eq!(parts, expected, "{format:?}");
        }
        for kind in "diouxXeEfFgGcrsa".chars() {
            let format = format!("%{kind}");
            let mut parts = parse_percent(&format);
            assert_eq!(parts.next(), Some(value(None, none, kind)));
            assert_eq!(parts.next(), None);
        }
    }

    /// The caller can use an argument before the next part turns out to be wrong.
    #[test]
    fn a_percent_mistake_comes_after_the_parts_before_it() {
        let none = PercentFlags::default();
        for (mistake, message) in [
            (
                "%y %s",
                "unsupported format character 'y' (0x79) at index 7",
            ),
            ("%(a %s", "incomplete format key"),
            ("%99999999999999999999d %s", "width too big"),
            ("%", "incomplete format"),
        ] {
            let format = format!("é%d%% {mistake}");
            let mut parts = parse_percent(&format);
            for expected in [
                PercentPart::Text("é"),
                value(None, none, 'd'),
                PercentPart::Text("%"),
                PercentPart::Text(" "),
            ] {
                assert_eq!(parts.next(), Some(expected), "{format:?}");
            }
            let error = parts.next().and_then(mistake_of);
            assert_eq!(error, Some(value_error(message)), "{format:?}");
            assert_eq!(parts.next(), None, "{format:?}");
            assert_eq!(parts.next(), None, "{format:?}");
        }
    }

    /// `CPython` takes these arguments before it finds the mistake.
    #[test]
    fn a_percent_mistake_has_what_was_read_before_it() {
        let star = Some(PercentSize::Argument);
        for (format, key, width, precision, kind) in [
            ("%(k)*.*y", Some("k"), star, star, Some('y')),
            ("%*", None, star, None, None),
            ("%*.99999999999d", None, star, None, None),
            ("%(k", None, None, None, None),
        ] {
            let Some(PercentPart::Value(value)) = parse_percent(format).next() else {
                panic!("{format:?} has no value");
            };
            assert!(value.mistake.is_some(), "{format:?}");
            assert_eq!(value.has_key, format.contains('('), "{format:?}");
            assert_eq!(value.key, key, "{format:?}");
            assert_eq!(value.flags.width, width, "{format:?}");
            assert_eq!(value.flags.precision, precision, "{format:?}");
            assert_eq!(value.kind, kind, "{format:?}");
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "Miri cannot start other programs")]
    fn invalid_percent_formats_match_cpython() {
        let formats = [
            "%",
            "é%",
            "%5",
            "%-",
            "%.",
            "%.5",
            "%*",
            "%.*",
            "%l",
            "%h",
            "%(a",
            "%(a(b)",
            "%(",
            "%(a)",
            "%y",
            "é%\n",
            "%lld",
            "%b",
            "%5%",
            "%(a)%",
            "%é",
            "%\u{7f}",
            "%\u{1f}",
            "%.-3d",
            "%(a)(b)s",
            "%5 d",
            "%\u{663}d",
            "%.99999999999d",
            "%.2147483648f",
            "%99999999999999999999d",
            "%9223372036854775808d",
            "%%%",
            "%d é%s %y %d",
        ];
        // Every key exists, so only the format can be wrong.
        let expected = cpython(&format!(
            "class Any(dict):\n    __missing__ = lambda self, key: 5\n\
             for text in {}: show(lambda: text % (Any() if '(' in text else (5, 5, 5)))",
            python_list(formats.iter().map(|format| python_str(format))),
        ));
        assert_eq!(expected.len(), formats.len());
        for (format, expected) in formats.iter().zip(expected) {
            let error = parse_percent(format).last().and_then(mistake_of);
            let error = error.map_or_else(|| Ok("no mistake".to_owned()), Err);
            assert_eq!(show(error), expected, "{format:?}");
        }
    }
}
