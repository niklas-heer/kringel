//! `int`. The arithmetic itself is in `crate::int`.

use std::borrow::Cow;

use num_bigint::{BigInt, Sign};

use crate::error::{ErrorKind, Raised};
use crate::format::{FormatSpec, format_float, format_int};
use crate::heap::{Bytes, Heap, Type, TypeId};
use crate::int::{
    MAX_BITS, check_size, divide_with_rest, int_slot, int_to_string, invert, is_nonzero_int, large,
    negate, power_modulo, read_int, round_to_tens,
};
use crate::native::{Args, NativeSpec, Parameters};
use crate::protocol::avoid_minus_one;
use crate::types::bytes::{self, text_argument};
use crate::types::str::characters::{decimal_digit, is_number_space};
use crate::types::str::{TextBuilder, format_without_spec};
use crate::types::{Comparison, Operator, PropertySpec, Special, TypeSpec, UnaryOperator, methods};
use crate::value::{MaybeBool, MaybeValue, Value};
use crate::vm::Vm;

pub static TYPE: TypeSpec = TypeSpec {
    methods: &[
        // The shared method would write a `bool` as `True`.
        &NativeSpec::new("__repr__", Parameters::SELF, |vm, args| {
            repr(vm, args.receiver(vm))
        }),
        &methods::FORMAT,
        &methods::BOOL,
        &methods::INT,
        &methods::FLOAT,
        &methods::INDEX,
        &methods::HASH,
        &methods::EQ,
        &methods::NE,
        &methods::LT,
        &methods::LE,
        &methods::GT,
        &methods::GE,
        &methods::ADD,
        &methods::RADD,
        &methods::SUB,
        &methods::RSUB,
        &methods::MUL,
        &methods::RMUL,
        &methods::TRUE_DIV,
        &methods::RTRUE_DIV,
        &methods::FLOOR_DIV,
        &methods::RFLOOR_DIV,
        &methods::MOD,
        &methods::RMOD,
        &NativeSpec::new("__pow__", POWER, |vm, args| power_method(vm, args, false)),
        &NativeSpec::new("__rpow__", POWER, |vm, args| power_method(vm, args, true)),
        &NativeSpec::new("__divmod__", OTHER, |vm, args| {
            divmod(vm, args.receiver(vm), args.required(vm, 1))
        }),
        &NativeSpec::new("__rdivmod__", OTHER, |vm, args| {
            divmod(vm, args.required(vm, 1), args.receiver(vm))
        }),
        &methods::LSHIFT,
        &methods::RLSHIFT,
        &methods::RSHIFT,
        &methods::RRSHIFT,
        // The shared methods would give a `bool` for two of them.
        &NativeSpec::new("__and__", OTHER, |vm, args| bits(vm, args, Operator::And)),
        &NativeSpec::new("__rand__", OTHER, |vm, args| bits(vm, args, Operator::And)),
        &NativeSpec::new("__or__", OTHER, |vm, args| bits(vm, args, Operator::Or)),
        &NativeSpec::new("__ror__", OTHER, |vm, args| bits(vm, args, Operator::Or)),
        &NativeSpec::new("__xor__", OTHER, |vm, args| bits(vm, args, Operator::Xor)),
        &NativeSpec::new("__rxor__", OTHER, |vm, args| bits(vm, args, Operator::Xor)),
        &methods::NEG,
        &methods::POS,
        &methods::INVERT,
        &NativeSpec::new("__abs__", Parameters::SELF, |vm, args| {
            let number = args.receiver(vm);
            let is_negative = vm.as_int(number).is_some_and(IntRef::is_negative);
            let positive = if is_negative {
                negate(vm, number)?
            } else {
                vm.try_exact_int(number)?
            };
            positive.ok_or_else(no_integer)
        }),
        &NativeSpec::new(
            "__round__",
            Parameters::positional(&["self", "ndigits"]).optional(1),
            round,
        ),
        &NativeSpec::new("bit_length", Parameters::SELF, |vm, args| {
            let bits = vm.as_int(args.receiver(vm)).map_or(0, IntRef::bits);
            vm.try_int(bits)
        }),
        &NativeSpec::new("is_integer", Parameters::SELF, |_, _| Ok(Value::TRUE)),
        &NativeSpec::new(
            "to_bytes",
            Parameters::positional(&["self", "length", "byteorder"])
                .optional(2)
                .positional_only(1)
                .keyword_only(&["signed"]),
            to_bytes,
        ),
    ],
    class_methods: &[NativeSpec::new(
        "from_bytes",
        Parameters::positional(&["cls", "bytes", "byteorder"])
            .optional(1)
            .positional_only(1)
            .keyword_only(&["signed"]),
        from_bytes,
    )],
    new: Some(NativeSpec::new(
        "__new__",
        Parameters::positional(&["cls", "x", "base"])
            .optional(2)
            .positional_only(2),
        create,
    )),
    properties: &[
        PropertySpec::new("real", exact, None),
        PropertySpec::new("imag", |vm, _| vm.try_int(0), None),
        PropertySpec::new("numerator", exact, None),
        PropertySpec::new("denominator", |vm, _| vm.try_int(1), None),
    ],
    can_be_base: true,
    missing: "__ceil__ __floor__ __getnewargs__ __trunc__ as_integer_ratio bit_count conjugate",
    ..TypeSpec::built_in(TypeId::INT)
};

const OTHER: Parameters = Parameters::positional(&["self", "other"]);

const POWER: Parameters = Parameters::positional(&["self", "other", "modulus"]).optional(1);

/// The same number as an exact `int`.
fn exact(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    (methods::INT.code)(vm, args)
}

/// Any integer, also a `bool` or an instance of a subclass.
#[derive(Debug, Clone, Copy)]
pub enum IntRef<'heap> {
    /// Every number that fits is here.
    Small(i64),
    Big(&'heap BigInt),
}

impl<'heap> IntRef<'heap> {
    #[inline]
    pub fn read(heap: &'heap Heap, value: Value) -> Option<Self> {
        if let Some(number) = value.as_small_int() {
            return Some(Self::Small(number));
        }
        match value {
            Value::FALSE => return Some(Self::Small(0)),
            Value::TRUE => return Some(Self::Small(1)),
            _ => {}
        }
        let number = heap.get::<BigInt>(value)?;
        Some(i64::try_from(number).map_or(Self::Big(number), Self::Small))
    }

    pub fn is_negative(self) -> bool {
        match self {
            Self::Small(number) => number < 0,
            Self::Big(number) => number.sign() == Sign::Minus,
        }
    }
}

/// The error for a value that another function has checked before.
#[cold]
fn no_integer() -> Raised {
    Raised::type_error("an integer is required")
}

/// `int(x, base=10)`
fn create(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let class = args.class(vm, TypeId::INT)?;
    if class == TypeId::BOOL {
        // Only `True` and `False` exist.
        let message = "int.__new__(bool) is not safe, use bool.__new__()";
        return Err(Raised::type_error(message));
    }
    let number = match (args.get(vm, 1), args.get(vm, 2)) {
        (None, None) => Value::from_i32(0),
        (None, Some(_)) => return Err(Raised::type_error("int() missing string argument")),
        (Some(value), Some(base)) => {
            let base = vm.index(base)?;
            let base = match vm.as_int(base) {
                Some(IntRef::Small(base)) => u32::try_from(base).ok(),
                _ => None,
            };
            let base = base.filter(|base| matches!(base, 0 | 2..=36));
            let base =
                base.ok_or_else(|| Raised::value_error("int() base must be >= 2 and <= 36, or 0"))?;
            from_text(vm, value, base)?.ok_or_else(|| {
                Raised::type_error("int() can't convert non-string with explicit base")
            })?
        }
        (Some(value), None) => convert(vm, value)?,
    };
    if class == TypeId::INT {
        return Ok(number);
    }
    let number = match vm.as_int(number) {
        Some(IntRef::Small(number)) => number.into(),
        Some(IntRef::Big(number)) => number.clone(),
        None => return Err(no_integer()),
    };
    vm.try_alloc_as(number, class)
}

/// `int(value)`
fn convert(vm: &mut Vm, value: Value) -> Result<Value, Raised> {
    if !vm.has_special(value, Special::Int) && !vm.has_special(value, Special::Index) {
        // Python 3.12 still accepts this method, and warns that it will not for long.
        let class = vm.type_of(value);
        if let Some(name) = vm.find_symbol("__trunc__")
            && vm.lookup_type(class, name)?.is_some()
        {
            return Err(Raised::not_supported("'int' of an object with '__trunc__'"));
        }
        if let Some(number) = from_text(vm, value, 10)? {
            return Ok(number);
        }
    }
    vm.to_int(value)
}

/// Reads a number from a `str` or from `bytes`. Returns `None` for all other values.
fn from_text(vm: &mut Vm, value: Value, base: u32) -> Result<Option<Value>, Raised> {
    /// `CPython` shows only the start of a long text.
    const SHOWN: usize = 200;

    let number = match number_text(vm, value) {
        Some(text) => read_int(vm, &text, base)?,
        None => return Ok(None),
    };
    if number.is_some() {
        return Ok(number);
    }
    let text = vm.repr(value)?;
    let text = vm.heap.str(text).map_or("", |text| text.as_str());
    let shown: String = text.chars().take(SHOWN).collect();
    Err(Raised::value_error(format!(
        "invalid literal for int() with base {base}: {shown}"
    )))
}

/// The text of a number in a `str` or in `bytes`, for `int` and `float`. It has ASCII
/// digits and no spaces around it. Returns `None` for all other values.
pub fn number_text(vm: &Vm, value: Value) -> Option<Cow<'_, str>> {
    if let Some(text) = vm.heap.str(value) {
        let text = text.as_str().trim_matches(is_number_space);
        if text.is_ascii() {
            return Some(Cow::Borrowed(text));
        }
        let ascii = |character| {
            let digit = decimal_digit(character).and_then(|digit| char::from_digit(digit, 10));
            digit.unwrap_or(character)
        };
        return Some(Cow::Owned(text.chars().map(ascii).collect()));
    }
    let data = &vm.heap.get::<Bytes>(value)?.data;
    // Other scripts have digits in a `str` only. The question mark stands for no number.
    let text = std::str::from_utf8(data)
        .ok()
        .filter(|text| text.is_ascii());
    Some(Cow::Borrowed(
        text.map_or("?", |text| text.trim_matches(is_number_space)),
    ))
}

/// `__pow__` and `__rpow__`, which can get a modulus.
fn power_method(vm: &mut Vm, args: Args, is_reflected: bool) -> Result<Value, Raised> {
    let Some(modulus) = args.get(vm, 2).filter(|&modulus| modulus != Value::NONE) else {
        let method = if is_reflected {
            &methods::RPOW
        } else {
            &methods::POW
        };
        return (method.code)(vm, args);
    };
    let (mut base, mut exponent) = (args.receiver(vm), args.required(vm, 1));
    if is_reflected {
        std::mem::swap(&mut base, &mut exponent);
    }
    let numbers = (vm.as_int(base), vm.as_int(exponent), vm.as_int(modulus));
    let (Some(base), Some(exponent), Some(modulus)) = numbers else {
        return Ok(Value::NOT_IMPLEMENTED);
    };
    power_modulo(vm, base, exponent, modulus)
}

/// `divmod(left, right)`
fn divmod(vm: &Vm, left: Value, right: Value) -> Result<Value, Raised> {
    let (Some(left), Some(right)) = (vm.as_int(left), vm.as_int(right)) else {
        return Ok(Value::NOT_IMPLEMENTED);
    };
    vm.heap.alloc_tuple(&divide_with_rest(vm, left, right)?)
}

/// The methods of `&`, `|` and `^`. The order of the operands does not matter.
fn bits(vm: &mut Vm, args: Args, op: Operator) -> Result<Value, Raised> {
    let answer = binary_operator(vm, op, args.receiver(vm), args.required(vm, 1))?;
    Ok(answer.unwrap_or(Value::NOT_IMPLEMENTED))
}

/// `int.__round__(ndigits)`. Only negative digits change the number.
fn round(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let digits = match args.get(vm, 1) {
        Some(digits) => vm.index(digits)?,
        None => Value::from_i32(0),
    };
    let number = args.receiver(vm);
    let digits = match vm.as_int(digits) {
        Some(IntRef::Small(digits)) if digits < 0 => digits.unsigned_abs(),
        Some(digits) if digits.is_negative() => u64::MAX,
        _ => return vm.try_exact_int(number)?.ok_or_else(no_integer),
    };
    let rounded = match vm.as_int(number) {
        Some(IntRef::Small(number)) => round_to_tens(vm, &number.into(), false, digits)?,
        Some(IntRef::Big(number)) => round_to_tens(vm, number, false, digits)?,
        None => return Err(no_integer()),
    };
    vm.try_big_int(rounded)
}

/// Whether the first byte is the lowest one, for the argument `byteorder`.
fn is_little_endian(order: Option<&str>) -> Result<bool, Raised> {
    match order {
        Some("little") => Ok(true),
        None | Some("big") => Ok(false),
        Some(_) => Err(Raised::value_error(
            "byteorder must be either 'little' or 'big'",
        )),
    }
}

#[cold]
fn overflow(message: &str) -> Raised {
    Raised::new(ErrorKind::OverflowError, message)
}

/// `int.to_bytes(length=1, byteorder='big', *, signed=False)`
fn to_bytes(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let length = bytes::size_argument(vm, args.get(vm, 1))?.unwrap_or(1);
    text_argument(vm, "to_bytes", Some("byteorder"), args.get(vm, 2))?;
    let is_signed = match args.get(vm, 3) {
        Some(signed) => vm.truth(signed)?,
        None => false,
    };
    let order = text_argument(vm, "to_bytes", Some("byteorder"), args.get(vm, 2))?;
    let is_little = is_little_endian(order)?;
    let length = usize::try_from(length)
        .map_err(|_| Raised::value_error("length argument must be non-negative"))?;
    let value = args.receiver(vm);
    let is_negative = vm.as_int(value).ok_or_else(no_integer)?.is_negative();
    if is_negative && !is_signed {
        return Err(overflow("can't convert negative int to unsigned"));
    }
    vm.reserve(length)?;
    vm.charge_items(length)?;
    let number = match vm.as_int(value).ok_or_else(no_integer)? {
        IntRef::Small(number) => Cow::Owned(number.into()),
        IntRef::Big(number) => Cow::Borrowed(number),
    };
    // A negative number is `-number - 1` with all bits inverted. This needs one bit less for a
    // power of two.
    let is_power = number
        .trailing_zeros()
        .is_some_and(|zeros| zeros.saturating_add(1) == number.bits());
    let bits = number
        .bits()
        .saturating_sub((is_negative && is_power).into());
    let room = u64::try_from(length).unwrap_or(u64::MAX).saturating_mul(8);
    // The sign needs a bit too, except for no bytes at all.
    if bits > room.saturating_sub(is_signed.into()) {
        return Err(overflow("int too big to convert"));
    }
    let mut data = bytes::with_capacity(vm, length)?;
    let mut carry = is_negative;
    for (index, mut word) in number.iter_u64_digits().enumerate() {
        if index.is_multiple_of(large::DIGITS) {
            vm.check_stop()?;
        }
        if is_negative {
            (word, carry) = (!word).overflowing_add(carry.into());
        }
        // The last bytes of the last word can be too many.
        let room = length.saturating_sub(data.len()).min(8);
        data.extend(word.to_le_bytes().get(..room).unwrap_or_default());
    }
    data.resize(length, if is_negative { 0xFF } else { 0 });
    if !is_little {
        data.reverse();
    }
    bytes::try_new(vm, data)
}

/// `int.from_bytes(bytes, byteorder='big', *, signed=False)`
fn from_bytes(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    text_argument(vm, "from_bytes", Some("byteorder"), args.get(vm, 2))?;
    let is_signed = match args.get(vm, 3) {
        Some(signed) => vm.truth(signed)?,
        None => false,
    };
    let order = text_argument(vm, "from_bytes", Some("byteorder"), args.get(vm, 2))?;
    let is_little = is_little_endian(order)?;
    let source = args.required(vm, 1);
    let data = bytes::from_object(vm, source)?;
    if vm.heap.get::<Bytes>(source).is_some() {
        vm.charge_items(bytes::len(vm, data)?)?;
    }
    let data = &vm.object::<Bytes>(data)?.data;
    // Bytes without a meaning at the start count too.
    let bits = u64::try_from(data.len())
        .unwrap_or(u64::MAX)
        .saturating_mul(8);
    check_size(bits, MAX_BITS)?;
    vm.check_stop()?;
    let number = match (is_signed, is_little) {
        (false, false) => BigInt::from_bytes_be(Sign::Plus, data),
        (false, true) => BigInt::from_bytes_le(Sign::Plus, data),
        (true, false) => BigInt::from_signed_bytes_be(data),
        (true, true) => BigInt::from_signed_bytes_le(data),
    };
    let number = vm.try_big_int(number)?;
    let class = args.receiver(vm);
    match vm.heap.get::<Type>(class) {
        Some(class) if class.id == TypeId::INT => Ok(number),
        _ => vm.call(class, &[number]),
    }
}

pub fn is_nonzero(vm: &Vm, value: Value) -> bool {
    is_nonzero_int(&vm.heap, value)
}

pub fn repr(vm: &Vm, value: Value) -> Result<Value, Raised> {
    vm.heap.alloc_str_ascii(&int_to_string(&vm.heap, value)?)
}

pub fn write_repr(vm: &Vm, text: &mut TextBuilder, value: Value) -> Result<(), Raised> {
    text.push(vm, &int_to_string(&vm.heap, value)?)
}

pub fn format(vm: &mut Vm, value: Value, spec: Value) -> Result<Value, Raised> {
    if let Some(text) = format_without_spec(vm, value, spec)? {
        return Ok(text);
    }
    let text = vm.heap.str(spec).map_or("", |spec| spec.as_str());
    let spec = FormatSpec::parse(text)?;
    if matches!(spec.kind, Some('e' | 'E' | 'f' | 'F' | 'g' | 'G' | '%')) {
        // A subclass can have a `__float__` of its own.
        let number = vm.to_float(value)?;
        let text = format_float(number, &spec, vm.type_name(value))?;
        return vm.heap.alloc_str(&text);
    }
    if let Some(text) = format_large(vm, value, &spec)? {
        return Ok(text);
    }
    let name = vm.type_name(value);
    let text = match vm.as_int(value) {
        Some(IntRef::Small(number)) => format_int(&number.into(), &spec, name)?,
        Some(IntRef::Big(number)) => format_int(number, &spec, name)?,
        None => return Err(no_integer()),
    };
    vm.heap.alloc_str(&text)
}

/// The formats `b`, `o` and `x` of a large number, whose digits are only some of its bits each.
/// Returns `None` for other formats, and if there is something to fill.
fn format_large(vm: &Vm, value: Value, spec: &FormatSpec) -> Result<Option<Value>, Raised> {
    let digit_bits = match spec.kind {
        Some('b') => 1,
        Some('o') => 3,
        Some('x' | 'X') => 4,
        _ => return Ok(None),
    };
    let number = match vm.as_int(value) {
        Some(number @ IntRef::Big(large)) if large::is_slow(number) => large,
        _ => return Ok(None),
    };
    let digits = number.bits().div_ceil(digit_bits.into());
    let width = u64::try_from(spec.width.unwrap_or(0)).unwrap_or(u64::MAX);
    if width > digits {
        vm.check_stop()?;
        vm.reserve(usize::try_from(digits).unwrap_or(usize::MAX))?;
        return Ok(None);
    }
    // The format of a single digit gives the errors, the sign and the prefix.
    let mut start_spec = spec.clone();
    start_spec.width = None;
    let one = BigInt::from_biguint(number.sign(), 1_u32.into());
    let start = format_int(&one, &start_spec, vm.type_name(value))?;
    let start = start.strip_suffix('1').unwrap_or(&start);
    let (is_upper, has_groups) = (spec.kind == Some('X'), spec.grouping.is_some());
    let magnitude = number.magnitude();
    large::write_digits(vm, magnitude, digit_bits, is_upper, has_groups, start).map(Some)
}

/// The number modulo 2^61 - 1, like in `CPython`. Equal numbers of all types must have
/// the same hash.
pub fn hash(vm: &Vm, value: Value) -> i64 {
    const MODULUS: i64 = (1 << 61) - 1;
    let hash = match vm.as_int(value) {
        Some(IntRef::Small(number)) => number % MODULUS,
        Some(IntRef::Big(number)) => hash_large(number),
        None => 0,
    };
    avoid_minus_one(hash)
}

/// The hash of a large number. This is fast enough to need no check for a request to stop.
#[allow(
    clippy::arithmetic_side_effects,
    reason = "the remainder has at most 62 bits, so that nothing overflows"
)]
fn hash_large(number: &BigInt) -> i64 {
    const MODULUS: u128 = (1 << 61) - 1;
    let mut rest = 0;
    for word in number.iter_u64_digits().rev() {
        // The remainder of 2^61 is 1, so the bits above can be added to the bits below.
        let sum = rest << 64 | u128::from(word);
        let sum = (sum & MODULUS) + (sum >> 61);
        rest = (sum & MODULUS) + (sum >> 61);
    }
    let hash = i64::try_from(rest % MODULUS).unwrap_or_default();
    if number.sign() == Sign::Minus {
        -hash
    } else {
        hash
    }
}

pub fn compare(
    vm: &mut Vm,
    op: Comparison,
    left: Value,
    right: Value,
) -> Result<MaybeBool, Raised> {
    let op = match op {
        Comparison::Eq => BinaryOp::Eq,
        Comparison::Ne => BinaryOp::Ne,
        Comparison::Lt => BinaryOp::Lt,
        Comparison::Le => BinaryOp::Le,
        Comparison::Gt => BinaryOp::Gt,
        Comparison::Ge => BinaryOp::Ge,
    };
    let answer = int_slot(vm, op, left, right)?;
    Ok(MaybeBool::from_bool_value(answer))
}

/// `left op right` for two integers.
pub fn binary_operator(
    vm: &mut Vm,
    op: Operator,
    left: Value,
    right: Value,
) -> Result<MaybeValue, Raised> {
    let op = match op {
        Operator::Add => BinaryOp::Add,
        Operator::Sub => BinaryOp::Sub,
        Operator::Mul => BinaryOp::Mul,
        Operator::FloorDiv => BinaryOp::FloorDiv,
        Operator::Mod => BinaryOp::Mod,
        Operator::Pow => BinaryOp::Pow,
        Operator::TrueDiv => BinaryOp::TrueDiv,
        Operator::LShift => BinaryOp::LShift,
        Operator::RShift => BinaryOp::RShift,
        Operator::And => BinaryOp::And,
        Operator::Or => BinaryOp::Or,
        Operator::Xor => BinaryOp::Xor,
        Operator::MatMul => return Ok(MaybeValue::NONE),
    };
    int_slot(vm, op, left, right)
}

pub fn unary(vm: &mut Vm, op: UnaryOperator, value: Value) -> Result<MaybeValue, Raised> {
    if vm.as_int(value).is_some_and(large::is_slow) {
        vm.check_stop()?;
    }
    Ok(MaybeValue::from_option(match op {
        UnaryOperator::Neg => negate(vm, value)?,
        UnaryOperator::Pos => vm.try_exact_int(value)?,
        UnaryOperator::Invert => invert(vm, value)?,
    }))
}

/// The operators of [`int_slot`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    TrueDiv,
    FloorDiv,
    Mod,
    Pow,
    LShift,
    RShift,
    And,
    Or,
    Xor,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

/// Evaluates `left op right` for two integers. The tests of `crate::int` use it.
#[cfg(test)]
pub fn binary(vm: &Vm, op: BinaryOp, left: Value, right: Value) -> Result<Value, Raised> {
    int_slot(vm, op, left, right).map(|answer| answer.into_option().unwrap())
}

#[cfg(test)]
impl BinaryOp {
    /// The operator as a program writes it.
    const fn symbol(self) -> &'static str {
        match self {
            Self::Add => "+",
            Self::Sub => "-",
            Self::Mul => "*",
            Self::TrueDiv => "/",
            Self::FloorDiv => "//",
            Self::Mod => "%",
            Self::Pow => "**",
            Self::LShift => "<<",
            Self::RShift => ">>",
            Self::And => "&",
            Self::Or => "|",
            Self::Xor => "^",
            Self::Eq => "==",
            Self::Ne => "!=",
            Self::Lt => "<",
            Self::Le => "<=",
            Self::Gt => ">",
            Self::Ge => ">=",
        }
    }
}

/// Evaluates operators on operands that are written like in Python.
#[cfg(test)]
#[allow(
    clippy::arithmetic_side_effects,
    reason = "a test fails if its numbers get too large"
)]
pub mod testing {
    use std::io::Write;
    use std::process::{Command, Stdio};

    use num_bigint::BigInt;

    use super::{BinaryOp, binary};
    use crate::error::Raised;
    use crate::format::float_repr;
    use crate::heap::TypeId;
    use crate::int::{int_to_string, negate, parse_int};
    use crate::value::Value;
    use crate::vm::{Options, Vm};

    pub const ALL_OPS: [BinaryOp; 18] = [
        BinaryOp::Add,
        BinaryOp::Sub,
        BinaryOp::Mul,
        BinaryOp::TrueDiv,
        BinaryOp::FloorDiv,
        BinaryOp::Mod,
        BinaryOp::Pow,
        BinaryOp::LShift,
        BinaryOp::RShift,
        BinaryOp::And,
        BinaryOp::Or,
        BinaryOp::Xor,
        BinaryOp::Eq,
        BinaryOp::Ne,
        BinaryOp::Lt,
        BinaryOp::Le,
        BinaryOp::Gt,
        BinaryOp::Ge,
    ];

    pub struct Sandbox {
        pub vm: Vm,
    }

    impl Sandbox {
        pub fn new() -> Self {
            let vm = Vm::new(Options {
                output: Box::new(std::io::sink()),
                recursion_limit: 1000,
                collect_always: false,
            });
            Self { vm }
        }

        /// Creates the value of a literal, such as `None`, `-5` or `'a'`.
        pub fn value(&self, literal: &str) -> Value {
            if let Some(text) = literal.strip_prefix('\'') {
                let text = text.strip_suffix('\'').unwrap();
                return self.vm.heap.alloc_str(text).unwrap();
            }
            match literal {
                "None" => Value::NONE,
                "False" => Value::FALSE,
                "True" => Value::TRUE,
                number if number.contains(['.', 'n']) => Value::float(number.parse().unwrap()),
                digits => {
                    let number: BigInt = digits.parse().unwrap();
                    parse_int(&self.vm.heap, &number.to_str_radix(16)).unwrap()
                }
            }
        }

        /// Shows a result like the script in [`cpython`] does.
        pub fn show(&self, result: Result<Value, Raised>) -> String {
            let result = result.and_then(|value| match self.vm.heap.type_of(value) {
                TypeId::NONE => Ok("None".to_owned()),
                TypeId::BOOL if value == Value::TRUE => Ok("True".to_owned()),
                TypeId::BOOL => Ok("False".to_owned()),
                TypeId::FLOAT => Ok(float_repr(value.as_float().unwrap())),
                _ => {
                    if let Some(number) = self.vm.heap.get::<BigInt>(value) {
                        let small = i64::try_from(number).ok().and_then(Value::small_int);
                        assert_eq!(small, None, "{number} does not belong on the heap");
                    }
                    int_to_string(&self.vm.heap, value)
                }
            });
            result.unwrap_or_else(|error| {
                format!("{}: {}", error.native().0.class_name(), error.native().1)
            })
        }

        pub fn binary(&self, left: &str, op: BinaryOp, right: &str) -> String {
            let left = self.value(left);
            let right = self.value(right);
            let result = binary(&self.vm, op, left, right);
            self.show(result)
        }

        pub fn negate(&self, operand: &str) -> String {
            let result = negate(&self.vm, self.value(operand));
            self.show(result.map(Option::unwrap))
        }
    }

    pub fn expression(left: &str, op: BinaryOp, right: &str) -> String {
        let symbol = op.symbol();
        format!("({left}) {symbol} ({right})")
    }

    /// The splitmix64 generator, which is enough for test data.
    pub struct Random(pub u64);

    impl Random {
        pub fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut bits = self.0;
            bits = (bits ^ (bits >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            bits = (bits ^ (bits >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            bits ^ (bits >> 31)
        }

        pub fn below(&mut self, limit: u64) -> u64 {
            self.next() % limit
        }

        /// An integer close to a limit, or one with 40 digits.
        pub fn integer(&mut self) -> String {
            let center: i128 = match self.below(8) {
                0 | 1 => 0,
                2 => 1 << 47,
                3 => -(1 << 47),
                4 => 1 << 63,
                5 => -(1 << 63),
                _ => return self.digits(40),
            };
            (center + i128::from(self.below(21)) - 10).to_string()
        }

        pub fn digits(&mut self, count: u64) -> String {
            let sign = if self.below(2) == 0 { "" } else { "-" };
            let first = self.below(9) + 1;
            let rest: String = (1..count).map(|_| self.below(10).to_string()).collect();
            format!("{sign}{first}{rest}")
        }
    }

    /// Evaluates all expressions in one process.
    pub fn cpython(expressions: &[String]) -> Vec<String> {
        // Reading everything first keeps both processes from waiting for each other.
        const SCRIPT: &str = "
import sys
for line in sys.stdin.read().splitlines():
    try:
        print(eval(line))
    except Exception as error:
        print(f'{type(error).__name__}: {error}')
";
        let mut python = Command::new("python3.12")
            .args(["-I", "-X", "utf8", "-W", "ignore", "-c", SCRIPT])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("this test needs python3.12");
        let mut input = python.stdin.take().unwrap();
        input.write_all(expressions.join("\n").as_bytes()).unwrap();
        drop(input);
        let output = python.wait_with_output().unwrap();
        assert!(output.status.success());
        let results: Vec<String> = String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect();
        assert_eq!(results.len(), expressions.len());
        results
    }
}
