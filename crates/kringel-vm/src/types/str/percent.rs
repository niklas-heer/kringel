//! The `%` operator of a text.

use num_bigint::BigInt;

use crate::error::{ErrorKind, Raised};
use crate::format::{
    FormatSpec, PercentFlags, PercentPart, PercentSize, PercentValue, format_float, format_int,
    parse_percent,
};
use crate::types::int::IntRef;
use crate::types::str::{TextBuilder, copy_text, index_argument, own_class, read, too_large};
use crate::types::{Special, is_built_in};
use crate::value::Value;
use crate::vm::Vm;

/// `template % value`
pub fn format(vm: &mut Vm, template: Value, value: Value) -> Result<Value, Raised> {
    // The values can run any code, so this cannot borrow the text.
    let whole = template;
    let template = copy_text(vm, read(vm, whole)?.as_str())?;
    let mut arguments = Arguments::new(vm, value);
    let mut result = TextBuilder::new();
    for part in parse_percent(&template) {
        vm.check_stop()?;
        vm.charge_step()?;
        arguments.whole = None;
        match part {
            PercentPart::Text(text) => {
                if text.len() == template.len() {
                    arguments.whole = own_class(vm, whole);
                }
                result.push(vm, text)?;
            }
            PercentPart::Value(part) => push_value(vm, &mut result, part, &mut arguments)?,
        }
    }
    if !arguments.is_mapping && arguments.next < arguments.count {
        return Err(Raised::type_error(
            "not all arguments converted during string formatting",
        ));
    }
    arguments.whole.map_or_else(|| result.finish(vm), Ok)
}

/// The values on the right side of the operator.
struct Arguments {
    /// What the program gave.
    given: Value,
    /// Whether keys such as `%(name)s` can be read from it.
    is_mapping: bool,
    /// A tuple with several values, or one value. A key replaces it by its value.
    values: Value,
    is_tuple: bool,
    next: usize,
    count: usize,
    /// The result, if it is one whole string of a subclass of `str`.
    whole: Option<Value>,
}

impl Arguments {
    fn new(vm: &Vm, given: Value) -> Self {
        let tuple = vm.tuple(given);
        let is_text = vm.heap.str(given).is_some();
        Self {
            given,
            is_mapping: tuple.is_none() && !is_text && vm.has_special(given, Special::GetItem),
            values: given,
            is_tuple: tuple.is_some(),
            next: 0,
            count: tuple.map_or(1, <[Value]>::len),
            whole: None,
        }
    }

    fn take(&mut self, vm: &Vm) -> Result<Value, Raised> {
        let value = if self.is_tuple {
            vm.tuple(self.values)
                .and_then(|items| items.get(self.next).copied())
        } else {
            (self.next == 0).then_some(self.values)
        };
        self.next = self.next.saturating_add(1);
        value.ok_or_else(|| Raised::type_error("not enough arguments for format string"))
    }

    /// Takes the number for a `*`.
    fn take_size(&mut self, vm: &mut Vm) -> Result<isize, Raised> {
        let value = self.take(vm)?;
        if vm.as_int(value).is_none() {
            return Err(Raised::type_error("* wants int"));
        }
        index_argument(vm, value)
    }
}

/// Adds one value. The order of the steps decides which mistake a program sees first.
fn push_value(
    vm: &mut Vm,
    result: &mut TextBuilder,
    part: PercentValue<'_>,
    arguments: &mut Arguments,
) -> Result<(), Raised> {
    let mut flags = part.flags;
    if part.has_key {
        if !arguments.is_mapping {
            return Err(Raised::type_error("format requires a mapping"));
        }
        if let Some(key) = part.key {
            let key = vm.heap.alloc_str(key)?;
            arguments.values = vm.get_item(arguments.given, key)?;
            arguments.is_tuple = false;
            arguments.next = 0;
            arguments.count = 1;
        }
    }
    let width = match flags.width {
        None => 0,
        Some(PercentSize::Number(width)) => width,
        Some(PercentSize::Argument) => {
            let width = arguments.take_size(vm)?;
            flags.left |= width < 0;
            width.unsigned_abs()
        }
    };
    let precision = match flags.precision {
        None => None,
        Some(PercentSize::Number(precision)) => Some(precision),
        Some(PercentSize::Argument) => {
            let precision = arguments.take_size(vm).map_err(|raised| {
                if vm.is_error(&raised, ErrorKind::OverflowError) {
                    too_large("int")
                } else {
                    raised
                }
            })?;
            let precision = i32::try_from(precision).map_err(|_| too_large("int"))?;
            Some(usize::try_from(precision).unwrap_or(0))
        }
    };
    let value = if part.kind.is_some() {
        arguments.take(vm)?
    } else {
        Value::NONE
    };
    if let Some(mistake) = part.mistake {
        return Err(mistake);
    }
    let kind = part.kind.unwrap_or('s');
    let shown = match kind {
        's' | 'r' | 'a' => {
            if width == 0 && precision.is_none() && kind == 's' && is_built_in(vm.type_of(value)) {
                // For these types, this is the same. It needs no new string.
                return result.push_format(vm, value, "").map(drop);
            }
            let shown = match kind {
                's' => vm.str(value)?,
                'r' => vm.repr(value)?,
                _ => vm.ascii(value)?,
            };
            let text = read(vm, shown)?.as_str();
            let end = precision.and_then(|precision| text.char_indices().nth(precision));
            if result.as_str().is_empty()
                && end.is_none()
                && flags.sign.is_none()
                && width <= read(vm, shown)?.char_len()
            {
                arguments.whole = own_class(vm, shown);
            }
            let end = end.map_or(text.len(), |(end, _)| end);
            return push_padded(
                vm,
                result,
                text.get(..end).unwrap_or(text),
                width,
                flags.left,
            );
        }
        'c' => return push_character(vm, result, value, width, flags.left),
        'd' | 'i' | 'u' | 'o' | 'x' | 'X' => {
            if let (Some(number), PercentFlags { sign: None, .. }) = (value.as_small_int(), flags)
                && matches!(kind, 'd' | 'i' | 'u')
                && width == 0
                && precision.is_none()
            {
                return result.push_int(vm, number);
            }
            let number = integer(vm, value, kind)?;
            show_integer(&number, kind, flags, width, precision)?
        }
        _ => {
            let number = float(vm, value)?;
            let mut spec = FormatSpec::default();
            spec.sign = flags.sign;
            spec.alternate = flags.alternate;
            spec.zero = flags.zero && !flags.left;
            spec.width = (flags.zero && !flags.left).then_some(width);
            spec.precision = Some(precision.unwrap_or(6));
            spec.kind = Some(kind);
            format_float(number, &spec, "float")?
        }
    };
    push_padded(vm, result, &shown, width, flags.left)
}

/// Adds a text with spaces up to the width.
fn push_padded(
    vm: &Vm,
    result: &mut TextBuilder,
    text: &str,
    width: usize,
    left: bool,
) -> Result<(), Raised> {
    let padding = width.saturating_sub(text.chars().count());
    if !left {
        result.push_repeated(vm, ' ', padding)?;
    }
    result.push(vm, text)?;
    if left {
        result.push_repeated(vm, ' ', padding)?;
    }
    Ok(())
}

/// `%c`: a character or its number.
fn push_character(
    vm: &mut Vm,
    result: &mut TextBuilder,
    value: Value,
    width: usize,
    left: bool,
) -> Result<(), Raised> {
    let wrong = || Raised::type_error("%c requires int or char");
    if let Some(text) = vm.heap.str(value) {
        if text.as_str().chars().count() != 1 {
            return Err(wrong());
        }
        return push_padded(vm, result, text.as_str(), width, left);
    }
    let number = vm.index(value).map_err(|raised| {
        if vm.is_error(&raised, ErrorKind::TypeError) {
            wrong()
        } else {
            raised
        }
    })?;
    let number = match vm.as_int(number) {
        Some(IntRef::Small(number)) => u32::try_from(number).ok(),
        _ => None,
    };
    let number = number.filter(|&number| number <= u32::from(char::MAX));
    let number = number
        .ok_or_else(|| Raised::new(ErrorKind::OverflowError, "%c arg not in range(0x110000)"))?;
    let character = char::from_u32(number).ok_or_else(|| {
        Raised::new(
            ErrorKind::NotImplementedError,
            "lone surrogates are not supported",
        )
    })?;
    push_padded(vm, result, character.encode_utf8(&mut [0; 4]), width, left)
}

/// The number for `%d` or `%x`. `%d` accepts everything that is a number, and `%x` only
/// integers.
fn integer(vm: &mut Vm, value: Value, kind: char) -> Result<BigInt, Raised> {
    let needs_integer = matches!(kind, 'o' | 'x' | 'X');
    let number = if vm.as_int(value).is_some() {
        Ok(value)
    } else if needs_integer {
        vm.index(value)
    } else {
        vm.to_int(value)
    };
    let number = number.map_err(|raised| {
        if !vm.is_error(&raised, ErrorKind::TypeError) {
            return raised;
        }
        let name = vm.type_name(value);
        let expected = if needs_integer {
            "an integer"
        } else {
            "a real number"
        };
        Raised::type_error(format!(
            "%{kind} format: {expected} is required, not {name}"
        ))
    })?;
    Ok(match vm.as_int(number) {
        Some(IntRef::Small(number)) => BigInt::from(number),
        Some(IntRef::Big(number)) => number.clone(),
        None => BigInt::ZERO,
    })
}

/// The digits with the sign, the prefix and leading zeros. The precision is the lowest number
/// of digits.
fn show_integer(
    number: &BigInt,
    kind: char,
    flags: PercentFlags,
    width: usize,
    precision: Option<usize>,
) -> Result<String, Raised> {
    /// `INT_MAX - 3`, like in `CPython`.
    const MAX_PRECISION: usize = 0x7FFF_FFFC;
    if precision.is_some_and(|precision| precision > MAX_PRECISION) {
        return Err(Raised::new(ErrorKind::OverflowError, "precision too large"));
    }
    let kind = if matches!(kind, 'i' | 'u') { 'd' } else { kind };
    let has_sign = flags.sign.is_some() || number.sign() == num_bigint::Sign::Minus;
    let has_prefix = flags.alternate && kind != 'd';
    let before = usize::from(has_sign).saturating_add(if has_prefix { 2 } else { 0 });
    let for_digits = precision.map_or(0, |precision| precision.saturating_add(before));
    let for_zeros = if flags.zero && !flags.left { width } else { 0 };
    let mut spec = FormatSpec::default();
    spec.sign = flags.sign;
    spec.alternate = flags.alternate;
    spec.zero = true;
    spec.width = Some(for_digits.max(for_zeros));
    spec.kind = Some(kind);
    format_int(number, &spec, "int")
}

fn float(vm: &mut Vm, value: Value) -> Result<f64, Raised> {
    let is_number = vm.as_float(value).is_some()
        || vm.as_int(value).is_some()
        || vm.has_special(value, Special::Float)
        || vm.has_special(value, Special::Index);
    if !is_number {
        let name = vm.type_name(value);
        return Err(Raised::type_error(format!(
            "must be real number, not {name}"
        )));
    }
    vm.to_float(value)
}
