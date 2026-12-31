//! A Python value in 64 bits.
//!
//! The top 16 bits say what a value is:
//!
//! - `0xFFFE`: a small integer in the low 48 bits.
//! - `0x0000`: a pointer to an object on the heap, or one of the constants.
//! - `0x0002` to `0xFFFC`: reserved for floats. Nothing creates these yet.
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
const PAYLOAD: usize = (1 << PAYLOAD_BITS) - 1;
const SMALL_INT_TAG: usize = 0xFFFE;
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

    #[inline]
    pub const fn bool(value: bool) -> Self {
        if value { Self::TRUE } else { Self::FALSE }
    }

    /// Whether this is a pointer to an object on the heap.
    #[inline]
    pub fn is_heap(self) -> bool {
        (MIN_ALIGNMENT..=PAYLOAD).contains(&self.0.addr())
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
        let value = Self(pointer);
        value.is_heap().then_some(value)
    }

    #[inline]
    pub fn as_heap_pointer(self) -> Option<*mut ()> {
        self.is_heap().then_some(self.0)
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
        for constant in [Value::UNSET, Value::NONE, Value::FALSE, Value::TRUE] {
            assert_eq!(small.shifted_small_ints(constant), None);
            assert_eq!(constant.shifted_small_ints(small), None);
        }
    }

    #[test]
    fn constants_are_distinct() {
        let values = [
            Value::NONE,
            Value::FALSE,
            Value::TRUE,
            Value::UNSET,
            Value::small_int(0).unwrap(),
            Value::small_int(1).unwrap(),
        ];
        for (index, value) in values.iter().enumerate() {
            assert!(!value.is_heap());
            assert!(!values[..index].contains(value), "value {index} repeats");
        }
        for constant in &values[..4] {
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
}
