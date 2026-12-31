//! A Python value in 64 bits.
//!
//! The top 16 bits say what a value is:
//!
//! - `0xFFFE`: a small integer in the low 48 bits.
//! - `0x0000`: a pointer to an object on the heap, or one of the constants.
//! - `0x0002` to `0xFFF2`: a float. Its bits are moved up by `0x0002 << 48`, so that
//!   0.0 does not look like a pointer.
//!
//! A NaN can have any of 2^53 bit patterns, and some would reach the tags of other
//! values. So all of them become the same one first.
//!
//! No value has the tag `0xFFFF`, see [`Value::shifted_small_ints`].

#![allow(
    unsafe_code,
    reason = "a value must be Send although it can hold a pointer"
)]
#![allow(
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    reason = "values are packed into bits, and checked arithmetic would slow down every operation"
)]

use std::ptr;

/// The number of bits below the tag.
const PAYLOAD_BITS: u32 = 48;
#[cfg(test)]
const PAYLOAD: usize = (1 << PAYLOAD_BITS) - 1;
const SMALL_INT_TAG: usize = 0xFFFE;
/// The difference between the bits of a float and those of its value.
const FLOAT_OFFSET: usize = 0x0002 << PAYLOAD_BITS;
/// The bits of the only NaN: positive, quiet and without a payload.
const NAN_BITS: u64 = 0x7FF8 << PAYLOAD_BITS;
/// Moves the payload to the top of 64 bits and drops the tag.
const TAG_BITS: u32 = usize::BITS - PAYLOAD_BITS;

/// Heap objects are aligned to at least this many bytes, so no object has a
/// lower address. All constants are below it.
pub const MIN_ALIGNMENT: usize = 8;

const _: () = assert!(size_of::<Value>() == 8, "Kringel needs a 64-bit target");

/// A Python value, or [`Value::UNSET`].
///
/// Rule for this crate: use a value only with the heap that created it, and only
/// while that heap exists. Breaking it leads to invalid memory access. Neither
/// the compiler nor the heap checks it, because a check would slow down every
/// access. A value also ends at a collection that does not reach it, see
/// [`Heap::collect`](crate::heap::Heap::collect).
///
/// `==` compares identity, like Python's `is`. Two equal integers on the heap
/// can be different values.
//
// This is a pointer and not a `u64`, because a pointer that is rebuilt from a
// number has no permission to access its object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(transparent)]
pub struct Value(*mut ());

// SAFETY: A value gives no access to an object on its own. That needs a
// reference to the heap, which only one thread can use at a time.
unsafe impl Send for Value {}

impl Value {
    /// Marks a register or global that has no value yet. Python code never sees it.
    pub const UNSET: Self = Self(ptr::without_provenance_mut(0));
    pub const NONE: Self = Self(ptr::without_provenance_mut(1));
    pub const FALSE: Self = Self(ptr::without_provenance_mut(2));
    pub const TRUE: Self = Self(ptr::without_provenance_mut(3));
    #[cfg_attr(not(test), expect(dead_code, reason = "Task 10 loads this constant"))]
    pub const ELLIPSIS: Self = Self(ptr::without_provenance_mut(4));
    #[cfg_attr(not(test), expect(dead_code, reason = "Task 10 loads this constant"))]
    pub const NOT_IMPLEMENTED: Self = Self(ptr::without_provenance_mut(5));

    /// Returns `None` unless `value` is in `-2^47 ..= 2^47 - 1`.
    #[inline]
    pub const fn small_int(value: i64) -> Option<Self> {
        if (value << TAG_BITS) >> TAG_BITS != value {
            return None;
        }
        Some(Self::from_shifted_small_int(value << TAG_BITS))
    }

    /// Every `i32` fits into a small integer.
    #[inline]
    pub const fn from_i32(value: i32) -> Self {
        Self::from_shifted_small_int((value as i64) << TAG_BITS)
    }

    /// Returns both integers multiplied by 2^16, or `None` unless both are small.
    ///
    /// The payload then sits at the top of the `i64`. A result that does not fit
    /// into a small integer overflows the `i64`, which the processor detects.
    #[inline]
    pub fn shifted_small_ints(self, other: Self) -> Option<(i64, i64)> {
        let left = self.0.addr();
        let right = other.0.addr();
        // One comparison covers both tags. The result is `0xFFFE` only if each
        // tag is `0xFFFE` or `0xFFFF`, and no value has `0xFFFF`.
        if (left & right) >> PAYLOAD_BITS != SMALL_INT_TAG {
            return None;
        }
        Some(((left << TAG_BITS) as i64, (right << TAG_BITS) as i64))
    }

    /// Creates a small integer from a multiple of 2^16.
    #[inline]
    pub const fn from_shifted_small_int(shifted: i64) -> Self {
        let bits = (SMALL_INT_TAG << PAYLOAD_BITS) | (shifted as usize >> TAG_BITS);
        Self(ptr::without_provenance_mut(bits))
    }

    #[inline]
    pub fn as_small_int(self) -> Option<i64> {
        let bits = self.0.addr();
        if bits >> PAYLOAD_BITS != SMALL_INT_TAG {
            return None;
        }
        // Move the sign to the top bit and back, which fills the tag with it.
        Some(((bits << TAG_BITS) as i64) >> TAG_BITS)
    }

    /// Every float fits. All NaNs become the same value, so `is` cannot tell two of
    /// them apart. This is a known difference to `CPython`.
    #[cfg_attr(not(test), expect(dead_code, reason = "float operators will use this"))]
    #[inline]
    pub const fn float(value: f64) -> Self {
        let bits = if value.is_nan() {
            NAN_BITS
        } else {
            value.to_bits()
        };
        Self(ptr::without_provenance_mut(bits as usize + FLOAT_OFFSET))
    }

    #[cfg_attr(not(test), expect(dead_code, reason = "float operators will use this"))]
    #[inline]
    pub fn as_float(self) -> Option<f64> {
        // One comparison covers both ends of the range.
        let bits = self.0.addr().wrapping_sub(FLOAT_OFFSET);
        if bits >= (SMALL_INT_TAG << PAYLOAD_BITS) - FLOAT_OFFSET {
            return None;
        }
        Some(f64::from_bits(bits as u64))
    }

    #[inline]
    pub const fn bool(value: bool) -> Self {
        if value { Self::TRUE } else { Self::FALSE }
    }

    /// Whether this is a pointer to an object on the heap.
    #[inline]
    pub fn is_heap(self) -> bool {
        // Constants are 0..=5, floats start at tag 0x0002, and small ints use 0xFFFE.
        // No valid `Value` has tag 0x0001, so checking the top 16 bits after subtracting 8
        // separates heap pointers from every other value in one shift.
        self.0.addr().wrapping_sub(MIN_ALIGNMENT) >> PAYLOAD_BITS == 0
    }

    /// Returns `None` if the address cannot be told apart from other values.
    ///
    /// # Safety
    ///
    /// The pointer must be allowed to access a whole object of the heap that the
    /// value is used with, and point to its start. The object must be in the
    /// heap's list before the value is used.
    #[inline]
    pub unsafe fn from_heap_pointer(pointer: *mut ()) -> Option<Self> {
        let addr = pointer.addr();
        (addr >= MIN_ALIGNMENT && addr >> PAYLOAD_BITS == 0).then_some(Self(pointer))
    }

    #[inline]
    pub fn as_heap_pointer(self) -> Option<*mut ()> {
        self.is_heap().then_some(self.0)
    }

    /// Returns the raw address bits without provenance.
    #[inline]
    pub(crate) fn raw_addr(self) -> usize {
        self.0.addr()
    }
}

/// A Python value or nothing, stored in one [`Value`] so `Result<MaybeValue, Raised>`
/// returns in processor registers instead of through memory.
///
/// [`Value::UNSET`] marks absence. Using a wrapper prevents callers from passing an absent
/// value along without checking it first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(transparent)]
pub struct MaybeValue(Value);

const _: () = assert!(size_of::<MaybeValue>() == 8);
const _: () = assert!(size_of::<Result<MaybeValue, crate::error::Raised>>() == 16);

impl MaybeValue {
    pub const NONE: Self = Self(Value::UNSET);

    #[inline]
    pub fn some(value: Value) -> Self {
        debug_assert!(value != Value::UNSET);
        Self(value)
    }

    #[inline]
    pub fn from_option(value: Option<Value>) -> Self {
        value.map_or(Self::NONE, Self::some)
    }

    #[inline]
    pub fn into_option(self) -> Option<Value> {
        (self.0 != Value::UNSET).then_some(self.0)
    }

    #[inline]
    pub fn is_some(self) -> bool {
        self.0 != Value::UNSET
    }

    #[inline]
    pub fn is_none(self) -> bool {
        self.0 == Value::UNSET
    }

    #[inline]
    pub fn unwrap_or(self, default: Value) -> Value {
        if self.0 == Value::UNSET {
            default
        } else {
            self.0
        }
    }

    #[inline]
    pub fn ok_or_else<E>(self, error: impl FnOnce() -> E) -> Result<Value, E> {
        if self.0 == Value::UNSET {
            Err(error())
        } else {
            Ok(self.0)
        }
    }

    #[inline]
    pub fn filter(self, predicate: impl FnOnce(Value) -> bool) -> Self {
        if self.0 != Value::UNSET && predicate(self.0) {
            self
        } else {
            Self::NONE
        }
    }
}

/// A boolean result packed into a [`Value`] so `Result<Truth, Raised>` returns in
/// processor registers instead of through memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(transparent)]
pub struct Truth(Value);

const _: () = assert!(size_of::<Truth>() == 8);
const _: () = assert!(size_of::<Result<Truth, crate::error::Raised>>() == 16);

impl Truth {
    pub const FALSE: Self = Self(Value::FALSE);
    pub const TRUE: Self = Self(Value::TRUE);

    #[inline]
    pub const fn from_bool(value: bool) -> Self {
        if value { Self::TRUE } else { Self::FALSE }
    }

    #[inline]
    pub fn as_bool(self) -> bool {
        self.0 == Value::TRUE
    }

    #[inline]
    pub const fn into_value(self) -> Value {
        self.0
    }
}

/// An optional boolean packed into a [`Value`] (`UNSET`, `FALSE` or `TRUE`) so
/// `Result<MaybeBool, Raised>` returns in processor registers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(transparent)]
pub struct MaybeBool(Value);

const _: () = assert!(size_of::<MaybeBool>() == 8);
const _: () = assert!(size_of::<Result<MaybeBool, crate::error::Raised>>() == 16);

impl MaybeBool {
    pub const NONE: Self = Self(Value::UNSET);
    pub const FALSE: Self = Self(Value::FALSE);
    pub const TRUE: Self = Self(Value::TRUE);

    #[inline]
    pub const fn some(value: bool) -> Self {
        if value { Self::TRUE } else { Self::FALSE }
    }

    /// Interprets `Value::UNSET`, `Value::FALSE` or `Value::TRUE` without branching.
    #[inline]
    pub fn from_bool_value(value: MaybeValue) -> Self {
        debug_assert!(matches!(value.0, Value::UNSET | Value::FALSE | Value::TRUE));
        Self(value.0)
    }

    #[inline]
    pub fn is_none(self) -> bool {
        self.0 == Value::UNSET
    }

    #[inline]
    pub fn into_option(self) -> Option<bool> {
        match self.0 {
            Value::TRUE => Some(true),
            Value::FALSE => Some(false),
            _ => None,
        }
    }

    #[inline]
    pub const fn into_maybe_value(self) -> MaybeValue {
        MaybeValue(self.0)
    }

    #[inline]
    pub fn unwrap_or(self, default: Value) -> Value {
        if self.0 == Value::UNSET {
            default
        } else {
            self.0
        }
    }
}

/// An optional length packed into a `usize` (`usize::MAX` marks absence) so
/// `Result<MaybeLen, Raised>` returns in processor registers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(transparent)]
pub struct MaybeLen(usize);

const _: () = assert!(size_of::<MaybeLen>() == 8);
const _: () = assert!(size_of::<Result<MaybeLen, crate::error::Raised>>() == 16);

impl MaybeLen {
    pub const NONE: Self = Self(usize::MAX);

    #[inline]
    pub const fn some(length: usize) -> Self {
        debug_assert!(length != usize::MAX);
        Self(length)
    }

    #[inline]
    pub const fn into_option(self) -> Option<usize> {
        if self.0 == usize::MAX {
            None
        } else {
            Some(self.0)
        }
    }

    #[inline]
    pub fn ok_or_else<E>(self, error: impl FnOnce() -> E) -> Result<usize, E> {
        if self.0 == usize::MAX {
            Err(error())
        } else {
            Ok(self.0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SMALLEST: i64 = -(1 << 47);
    const LARGEST: i64 = (1 << 47) - 1;

    #[test]
    fn small_ints_round_trip() {
        for int in [0, 1, -1, 42, SMALLEST, SMALLEST + 1, LARGEST - 1, LARGEST] {
            let value = Value::small_int(int).unwrap();
            assert_eq!(value.as_small_int(), Some(int));
            assert!(!value.is_heap(), "{int} looks like a pointer");
        }
        for int in [SMALLEST - 1, LARGEST + 1, 1 << 48, i64::MIN, i64::MAX] {
            assert!(Value::small_int(int).is_none(), "{int} is too large");
        }
    }

    #[test]
    fn every_i32_is_a_small_int() {
        for int in [0, -1, i32::MIN, i32::MAX] {
            assert_eq!(Value::from_i32(int).as_small_int(), Some(int.into()));
        }
    }

    #[test]
    fn shifted_small_ints_need_two_small_ints() {
        let small = Value::small_int(SMALLEST).unwrap();
        let other = Value::small_int(LARGEST).unwrap();
        let (left, right) = small.shifted_small_ints(other).unwrap();
        assert_eq!((left, right), (SMALLEST << 16, LARGEST << 16));
        assert_eq!(Value::from_shifted_small_int(left), small);
        assert_eq!(Value::from_shifted_small_int(right), other);
        for constant in CONSTANTS {
            assert_eq!(small.shifted_small_ints(constant), None);
            assert_eq!(constant.shifted_small_ints(small), None);
        }
    }

    const CONSTANTS: [Value; 6] = [
        Value::UNSET,
        Value::NONE,
        Value::FALSE,
        Value::TRUE,
        Value::ELLIPSIS,
        Value::NOT_IMPLEMENTED,
    ];

    #[test]
    fn floats_keep_every_bit() {
        let mut floats = vec![
            0.0,
            -0.0,
            1.5,
            -1.5,
            f64::MAX,
            f64::MIN,
            f64::MIN_POSITIVE,
            f64::from_bits(1),
            f64::from_bits(1 | 1 << 63),
            f64::INFINITY,
            f64::NEG_INFINITY,
        ];
        // Each bit of the exponent and the fraction, with both signs.
        for bit in 0..63 {
            floats.push(f64::from_bits(1 << bit));
            floats.push(f64::from_bits(1 << bit | 1 << 63));
        }
        for float in floats {
            let value = Value::float(float);
            let bits = value.as_float().map(f64::to_bits);
            assert_eq!(bits, Some(float.to_bits()), "{float}");
            assert_only_a_float(value);
        }
    }

    #[test]
    fn every_nan_is_the_same_value() {
        let nan = Value::float(f64::NAN);
        assert!(nan.as_float().unwrap().is_nan());
        assert_only_a_float(nan);
        let exponent: u64 = 0x7FF << 52;
        let all_payloads = (0..52).map(|bit| 1 << bit).chain([(1 << 52) - 1]);
        for payload in all_payloads {
            for sign in [0, 1 << 63] {
                let float = f64::from_bits(sign | exponent | payload);
                assert!(float.is_nan());
                assert_eq!(Value::float(float), nan, "{:#x}", float.to_bits());
            }
        }
    }

    fn assert_only_a_float(value: Value) {
        assert!(!value.is_heap());
        assert_eq!(value.as_small_int(), None);
        assert!(!CONSTANTS.contains(&value));
        let int = Value::small_int(-1).unwrap();
        assert_eq!(value.shifted_small_ints(int), None);
        assert_eq!(int.shifted_small_ints(value), None);
        assert_eq!(value.shifted_small_ints(value), None);
    }

    #[test]
    fn other_values_are_not_floats() {
        for int in [0, 1, -1, SMALLEST, LARGEST] {
            assert_eq!(Value::small_int(int).unwrap().as_float(), None);
        }
        for constant in CONSTANTS {
            assert_eq!(constant.as_float(), None);
        }
        // The highest and the lowest address that an object can have.
        for address in [PAYLOAD & !7, MIN_ALIGNMENT] {
            let pointer = Value(ptr::without_provenance_mut(address));
            assert!(pointer.is_heap());
            assert_eq!(pointer.as_float(), None);
        }
    }

    #[test]
    fn constants_are_distinct() {
        let values = [
            Value::UNSET,
            Value::NONE,
            Value::FALSE,
            Value::TRUE,
            Value::ELLIPSIS,
            Value::NOT_IMPLEMENTED,
            Value::small_int(0).unwrap(),
            Value::small_int(1).unwrap(),
        ];
        for (index, value) in values.iter().enumerate() {
            assert!(!value.is_heap());
            assert!(!values[..index].contains(value), "value {index} repeats");
        }
        for constant in &CONSTANTS {
            assert_eq!(constant.as_small_int(), None);
        }
    }

    #[test]
    fn bools_are_constants() {
        assert_eq!(Value::bool(false), Value::FALSE);
        assert_eq!(Value::bool(true), Value::TRUE);
    }

    #[test]
    fn value_is_eight_bytes() {
        assert_eq!(size_of::<Value>(), 8);
    }

    /// Checks every 16-bit tag to prove `is_heap` matches the address range on all valid
    /// values and `from_heap_pointer` rejects every non-heap address.
    #[test]
    fn is_heap_is_exact_for_all_tags() {
        const BOUNDARIES: [usize; 7] = [0, 1, 5, 7, 8, PAYLOAD & !7, PAYLOAD];
        for tag in 0_usize..=0xFFFF {
            for payload in BOUNDARIES {
                let address = (tag << PAYLOAD_BITS) | payload;
                let pointer = ptr::without_provenance_mut(address);
                // SAFETY: `from_heap_pointer` never dereferences the pointer, and the
                // returned value is only inspected, never passed to a heap.
                let accepted = unsafe { Value::from_heap_pointer(pointer) }.is_some();
                let in_heap_range = (MIN_ALIGNMENT..=PAYLOAD).contains(&address);
                assert_eq!(
                    accepted, in_heap_range,
                    "tag={tag:#06x} payload={payload:#x}"
                );

                // Tag 0x0001 with payload < 8 is outside every valid value representation.
                let is_unused_gap = tag == 0x0001 && payload < MIN_ALIGNMENT;
                if !is_unused_gap {
                    assert_eq!(
                        Value(pointer).is_heap(),
                        in_heap_range,
                        "tag={tag:#06x} payload={payload:#x}"
                    );
                }
            }
        }
        // Check that no valid float, small int or constant ever hits the unused gap.
        for constant in CONSTANTS {
            assert!(!constant.is_heap());
        }
        for float in [
            0.0,
            -0.0,
            f64::MIN_POSITIVE,
            f64::MAX,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NAN,
        ] {
            let value = Value::float(float);
            assert!(!value.is_heap(), "{float}");
            assert!(value.raw_addr() >= FLOAT_OFFSET);
        }
        for int in [SMALLEST, -1, 0, 1, LARGEST] {
            assert!(!Value::small_int(int).unwrap().is_heap(), "{int}");
        }
    }

    #[test]
    fn register_wrappers_round_trip() {
        assert!(MaybeValue::NONE.is_none());
        assert!(!MaybeValue::NONE.is_some());
        assert_eq!(MaybeValue::NONE.into_option(), None);
        assert_eq!(MaybeValue::NONE.unwrap_or(Value::NONE), Value::NONE);
        assert_eq!(MaybeValue::NONE.ok_or_else(|| 7_u8), Err(7));
        assert_eq!(MaybeValue::from_option(None), MaybeValue::NONE);

        let seven = Value::from_i32(7);
        let some = MaybeValue::some(seven);
        assert!(some.is_some());
        assert_eq!(some.into_option(), Some(seven));
        assert_eq!(some.unwrap_or(Value::NONE), seven);
        assert_eq!(some.ok_or_else(|| 0_u8), Ok(seven));
        assert_eq!(some.filter(|v| v == seven), some);
        assert_eq!(some.filter(|v| v != seven), MaybeValue::NONE);

        assert!(!Truth::FALSE.as_bool());
        assert!(Truth::TRUE.as_bool());
        assert_eq!(Truth::from_bool(false).into_value(), Value::FALSE);
        assert_eq!(Truth::from_bool(true).into_value(), Value::TRUE);

        assert!(MaybeBool::NONE.is_none());
        assert_eq!(MaybeBool::NONE.into_option(), None);
        assert_eq!(
            MaybeBool::NONE.unwrap_or(Value::NOT_IMPLEMENTED),
            Value::NOT_IMPLEMENTED
        );
        assert_eq!(MaybeBool::some(false).into_option(), Some(false));
        assert_eq!(MaybeBool::some(true).into_option(), Some(true));
        assert_eq!(
            MaybeBool::TRUE.into_maybe_value(),
            MaybeValue::some(Value::TRUE)
        );
        assert_eq!(
            MaybeBool::from_bool_value(MaybeValue::NONE),
            MaybeBool::NONE
        );
        assert_eq!(
            MaybeBool::from_bool_value(MaybeValue::some(Value::FALSE)),
            MaybeBool::FALSE
        );

        assert_eq!(MaybeLen::NONE.into_option(), None);
        assert_eq!(MaybeLen::NONE.ok_or_else(|| 1_u8), Err(1));
        assert_eq!(MaybeLen::some(42).into_option(), Some(42));
        assert_eq!(MaybeLen::some(42).ok_or_else(|| 1_u8), Ok(42));
    }
}
