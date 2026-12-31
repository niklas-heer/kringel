//! Strings, which keep their text in the same allocation as their header.
//!
//! ```text
//! Header (16) | length in bytes (4) | length in characters (4) | hash (8) | text
//! ```
//!
//! In an instance of a subclass of `str`, [`Attributes`] follow at the next
//! multiple of 8 after the text.

#![allow(
    clippy::cast_ptr_alignment,
    reason = "the memory of every string is aligned to 8 bytes, but passes through `*mut u8`"
)]

use std::alloc::{self, Layout};
use std::cell::Cell;
use std::ptr;

use super::objects::Attributes;
use super::{HAS_ATTRIBUTES, Header, Heap, Kind, TypeId, memory_error, type_matches_kind};
use crate::error::{ErrorKind, Raised};
use crate::types::shape::ShapeId;
use crate::value::{MIN_ALIGNMENT, Value};

/// The text of a string object.
///
/// It never changes, so a reference to one stays correct while others are created.
#[repr(C)]
pub struct Str {
    lengths: Lengths,
    /// 0 until somebody asks for the hash.
    hash: Cell<i64>,
    text: [u8],
}

#[derive(Clone, Copy)]
#[repr(C)]
struct Lengths {
    bytes: u32,
    chars: u32,
}

/// The part of a string object that has a fixed size.
#[repr(C)]
struct Prefix {
    header: Header,
    lengths: Lengths,
    hash: Cell<i64>,
}

const _: () = assert!(size_of::<Prefix>() == 32);
const _: () = assert!(align_of::<Prefix>() == MIN_ALIGNMENT);
const _: () = assert!(align_of::<Attributes>() == MIN_ALIGNMENT);

impl Str {
    #[inline]
    pub const fn as_str(&self) -> &str {
        // SAFETY: `Heap::alloc_text` copied the bytes from whole `&str`s, and nothing
        // changes them.
        unsafe { str::from_utf8_unchecked(&self.text) }
    }

    /// The number of characters, which is `len()` in Python.
    #[inline]
    pub const fn char_len(&self) -> usize {
        to_usize(self.lengths.chars)
    }

    /// Whether every character is one byte, so that a position in characters is also
    /// one in bytes.
    #[inline]
    pub const fn is_ascii(&self) -> bool {
        self.lengths.bytes == self.lengths.chars
    }

    /// The hash of the text. It is computed only once.
    #[inline]
    pub fn hash(&self) -> i64 {
        match self.hash.get() {
            0 => {
                let hash = hash_bytes(&self.text);
                self.hash.set(hash);
                hash
            }
            hash => hash,
        }
    }
}

/// Returns the same result in every run. It is never 0 or -1.
///
/// Dictionaries start their search with the low bits, so each byte must change them.
#[inline(never)]
fn hash_bytes(bytes: &[u8]) -> i64 {
    /// The fraction of the golden ratio. Its bits look random.
    const FACTOR: u64 = 0x9E37_79B9_7F4A_7C15;

    // Folding the upper half of the product into the lower one brings the high bits
    // of the input down.
    #[allow(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "the product is cut into its two halves"
    )]
    const fn mix(state: u64, word: u64) -> u64 {
        // Two factors of 64 bits cannot overflow 128 bits.
        let product = ((state ^ word) as u128).wrapping_mul(FACTOR as u128);
        product as u64 ^ (product >> 64) as u64
    }

    let (words, rest) = bytes.as_chunks::<8>();
    // The length keeps "" and "\0" apart, because the rest is filled with zeros.
    let mut state = FACTOR.wrapping_add(u64::try_from(bytes.len()).unwrap_or_default());
    for &word in words {
        state = mix(state, u64::from_le_bytes(word)).wrapping_add(FACTOR);
    }
    let mut last = [0; 8];
    for (target, &byte) in last.iter_mut().zip(rest) {
        *target = byte;
    }
    let state = mix(state, u64::from_le_bytes(last));
    match mix(state, FACTOR).cast_signed() {
        // 0 marks a missing hash, and -1 an error in CPython.
        hash @ (0 | -1) => hash.wrapping_sub(2),
        hash => hash,
    }
}

/// Kringel needs a 64-bit target, so this never fails.
const fn to_usize(number: u32) -> usize {
    #[allow(clippy::as_conversions, reason = "a `const fn` cannot call `try_from`")]
    {
        number as usize
    }
}

/// The offset of the attributes from the start of the object.
const fn attributes_offset(text_bytes: usize) -> usize {
    // A text has at most `u32::MAX` bytes, so nothing overflows.
    (size_of::<Prefix>() + text_bytes).next_multiple_of(MIN_ALIGNMENT)
}

fn layout_for(text_bytes: usize, has_attributes: bool) -> Option<Layout> {
    let attributes = if has_attributes {
        size_of::<Attributes>()
    } else {
        0
    };
    // Even without attributes, a `Str` ends at a multiple of its alignment.
    let size = attributes_offset(text_bytes) + attributes;
    Layout::from_size_align(size, MIN_ALIGNMENT).ok()
}

/// Returns the length of the text in bytes.
///
/// # Safety
///
/// The pointer must belong to a live object of [`Kind::Str`].
unsafe fn text_bytes(object: *mut Header) -> usize {
    // SAFETY: The object starts with a `Prefix`.
    to_usize(unsafe { (*object.cast::<Prefix>()).lengths.bytes })
}

/// Returns the layout that `Heap::alloc_text` used for this object.
///
/// # Safety
///
/// The pointer must belong to a live object of [`Kind::Str`].
pub(super) unsafe fn layout_of(object: *mut Header) -> Layout {
    // SAFETY: The caller promises what `text_bytes` needs, and the header is live.
    let (bytes, flags) = unsafe { (text_bytes(object), (*object).flags) };
    // The object exists, so its layout was valid.
    layout_for(bytes, flags & HAS_ATTRIBUTES != 0).unwrap_or(Layout::new::<Prefix>())
}

/// Returns where the attributes of a string start, if it has some.
///
/// # Safety
///
/// The pointer must belong to a live object of [`Kind::Str`].
pub(super) unsafe fn offset_of_attributes(object: *mut Header) -> usize {
    // SAFETY: The caller promises the same.
    attributes_offset(unsafe { text_bytes(object) })
}

#[cold]
fn invalid_str_type() -> Raised {
    Raised::new(ErrorKind::TypeError, "invalid type id for str")
}

/// Builds a `&Str` view from a live string header pointer.
///
/// # Safety
///
/// `object` must point to a live object of [`Kind::Str`] that stays alive for `'a`.
#[inline]
unsafe fn as_str_ref<'a>(object: *mut Header) -> &'a Str {
    // SAFETY: By caller contract this is a live string.
    let bytes = unsafe { text_bytes(object) };
    // SAFETY: A `Str` starts right after the header.
    let start = unsafe { object.add(1) }.cast::<u8>();
    // The cast keeps the length, which belongs to `Str::text` then.
    #[allow(
        clippy::as_conversions,
        reason = "only `as` can turn a slice into another type with a length"
    )]
    let text = ptr::slice_from_raw_parts(start, bytes) as *const Str;
    // SAFETY: `Str` has the same fields at the same places as the rest of a `Prefix`
    // with the text after it, and `alloc_text` initialized them.
    unsafe { &*text }
}

impl Heap {
    /// Copies `text` to the heap.
    ///
    /// # Errors
    ///
    /// Raises `MemoryError` if the text has 4 GiB or more, or if there is not enough
    /// memory.
    #[inline]
    pub fn alloc_str(&self, text: &str) -> Result<Value, Raised> {
        self.alloc_text(&[text], TypeId::STR, None)
    }

    /// Like [`Heap::alloc_str`], for an instance of a subclass of `str`.
    ///
    /// # Errors
    ///
    /// Fails like [`Heap::alloc_str`].
    pub fn alloc_str_subclass(
        &self,
        text: &str,
        type_id: TypeId,
        root_shape: ShapeId,
    ) -> Result<Value, Raised> {
        if !type_matches_kind(type_id, Kind::Str) {
            return Err(invalid_str_type());
        }
        self.alloc_text(&[text], type_id, Some(root_shape))
    }

    /// Copies all parts into one string.
    ///
    /// # Errors
    ///
    /// Fails like [`Heap::alloc_str`].
    pub fn alloc_str_joined(&self, parts: &[&str]) -> Result<Value, Raised> {
        self.alloc_text(parts, TypeId::STR, None)
    }

    fn alloc_text(
        &self,
        parts: &[&str],
        type_id: TypeId,
        root_shape: Option<ShapeId>,
    ) -> Result<Value, Raised> {
        let mut bytes: usize = 0;
        for part in parts {
            bytes = bytes.checked_add(part.len()).ok_or_else(memory_error)?;
        }
        // No text has more characters than bytes, so the sum fits too.
        let lengths = Lengths {
            bytes: u32::try_from(bytes).map_err(|_| memory_error())?,
            chars: u32::try_from(parts.iter().map(|part| part.chars().count()).sum::<usize>())
                .map_err(|_| memory_error())?,
        };
        let layout = layout_for(bytes, root_shape.is_some()).ok_or_else(memory_error)?;
        let object = self.allocate(layout)?.cast::<Prefix>();
        let (flags, shape) = root_shape.map_or_else(
            || (0, ShapeId::of_type(type_id)),
            |shape| (HAS_ATTRIBUTES, shape),
        );
        let header = self.new_header(type_id, shape, Kind::Str, flags);
        // SAFETY: The memory is new and large enough for `layout`, which starts with a
        // `Prefix`.
        unsafe {
            object.write(Prefix {
                header,
                lengths,
                hash: Cell::new(0),
            });
        }
        // SAFETY: The text starts right after the prefix, inside the memory.
        let mut target = unsafe { object.add(1) }.cast::<u8>();
        for part in parts {
            // SAFETY: `bytes` is the sum of all parts, so each one fits. A part cannot
            // overlap memory that is new.
            unsafe { ptr::copy_nonoverlapping(part.as_ptr(), target, part.len()) };
            // SAFETY: This points at most to the end of the text.
            target = unsafe { target.add(part.len()) };
        }
        if root_shape.is_some() {
            // SAFETY: `layout` has room for the attributes at this offset, which is a
            // multiple of their alignment.
            unsafe {
                object
                    .byte_add(attributes_offset(bytes))
                    .cast::<Attributes>()
                    .write(Attributes::new());
            }
        }
        // SAFETY: The object is complete, and the pointer may access all of it.
        let value = unsafe { self.add_object(object.cast(), layout.size()) };
        value.ok_or_else(|| {
            // SAFETY: The memory came from `alloc` with this layout, and no value
            // points to it. The attributes are new, so they own nothing.
            unsafe { alloc::dealloc(object.cast(), layout) };
            memory_error()
        })
    }

    /// Returns the string if `value` is one, or an instance of a subclass.
    #[inline]
    pub fn str(&self, value: Value) -> Option<&Str> {
        let object = self.find(value, Kind::Str)?;
        // SAFETY: By rule 2 this is a live string, and by rule 4 it stays alive while
        // the result borrows the heap.
        Some(unsafe { as_str_ref(object) })
    }

    /// Returns the string if `value` is an exact `str` (not a subclass).
    #[inline]
    #[allow(
        clippy::unused_self,
        reason = "the borrow keeps the object alive, as rule 4 needs"
    )]
    pub fn str_exact(&self, value: Value) -> Option<&Str> {
        let object = value.as_heap_pointer()?.cast::<Header>();
        // SAFETY: The object is live by rule 2.
        if unsafe { (*object).type_id } != TypeId::STR {
            return None;
        }
        // SAFETY: By rule 6, `TypeId::STR` guarantees `Kind::Str`. By rule 4 the object
        // stays alive while the result borrows the heap.
        Some(unsafe { as_str_ref(object) })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::iter;

    use super::super::tests::{collect, new_heap};
    use super::*;
    use crate::error::ErrorKind;

    /// Texts with every length modulo 8, and characters of one to four bytes.
    fn texts() -> Vec<String> {
        let mut texts: Vec<String> = (0..=17).map(|length| "x".repeat(length)).collect();
        for character in ["\0", "é", "€", "😀"] {
            texts.extend((1..=8).map(|count| character.repeat(count)));
            texts.push(format!("a{character}b"));
        }
        let long = if cfg!(miri) { 1_000 } else { 100_000 };
        texts.push("y".repeat(long));
        texts.push("ü".repeat(long));
        texts
    }

    #[test]
    fn strings_can_be_read() {
        let (heap, _) = new_heap();
        let texts = texts();
        let values: Vec<Value> = texts
            .iter()
            .map(|text| heap.alloc_str(text).unwrap())
            .collect();
        for (text, &value) in texts.iter().zip(&values) {
            let string = heap.str(value).unwrap();
            assert_eq!(string.as_str(), text);
            assert_eq!(string.char_len(), text.chars().count());
            assert_eq!(string.is_ascii(), text.is_ascii());
            assert_eq!(heap.type_of(value), TypeId::STR);
            assert!(heap.attributes(value).is_none());
        }
    }

    #[test]
    fn a_string_is_one_allocation() {
        for (text, size) in [("", 32), ("a", 40), ("12345678", 40), ("123456789", 48)] {
            let (heap, _) = new_heap();
            heap.alloc_str(text).unwrap();
            assert_eq!(heap.bytes(), size, "{text:?}");
        }
    }

    #[test]
    fn attributes_follow_texts_of_every_length() {
        let (mut heap, _) = new_heap();
        let (type_id, shape) = (TypeId(300), ShapeId(400));
        for text in texts() {
            let value = heap.alloc_str_subclass(&text, type_id, shape).unwrap();
            assert_eq!(heap.type_of(value), type_id);
            assert_eq!(heap.shape(value), shape);
            let attribute = heap.alloc_str("attribute").unwrap();
            let (shape, attributes) = heap.attributes_mut(value).unwrap();
            assert!(ptr::from_ref(attributes).is_aligned());
            attributes.push(attribute).unwrap();
            *shape = ShapeId(401);
            for index in 1..6 {
                attributes.push(Value::from_i32(index)).unwrap();
                *shape = ShapeId(401);
            }

            collect(&mut heap, iter::once(value));
            assert_eq!(heap.live_objects(), 2);
            assert_eq!(heap.str(value).unwrap().as_str(), text);
            let attribute = heap.attributes(value).unwrap().slot(0);
            assert_eq!(heap.str(attribute).unwrap().as_str(), "attribute");
            assert_eq!(heap.attributes(value).unwrap().slot(5), Value::from_i32(5));
            collect(&mut heap, iter::empty());
            assert_eq!((heap.live_objects(), heap.bytes()), (0, 0));
        }
    }

    #[test]
    fn parts_are_joined() {
        let (heap, _) = new_heap();
        for (parts, expected) in [
            (&[][..], ""),
            (&["", ""], ""),
            (&["größe", "", " ", "10 €"], "größe 10 €"),
        ] {
            let value = heap.alloc_str_joined(parts).unwrap();
            let string = heap.str(value).unwrap();
            assert_eq!(string.as_str(), expected);
            assert_eq!(string.char_len(), expected.chars().count());
        }
        // The parts can come from the same heap.
        let first = heap.alloc_str("a").unwrap();
        let text = heap.str(first).unwrap().as_str();
        let twice = heap.alloc_str_joined(&[text, text]).unwrap();
        assert_eq!(heap.str(twice).unwrap().as_str(), "aa");
    }

    #[test]
    fn a_text_of_4_gib_raises_a_memory_error() {
        let (heap, _) = new_heap();
        let part = "x".repeat(1 << 22);
        let parts = vec![part.as_str(); 1 << 10];
        let error = heap.alloc_str_joined(&parts).unwrap_err();
        assert_eq!(
            (error.kind, error.message.as_str()),
            (ErrorKind::MemoryError, "")
        );
        assert_eq!((heap.live_objects(), heap.bytes()), (0, 0));
    }

    #[test]
    fn a_failed_allocation_raises_a_memory_error() {
        let (mut heap, _) = new_heap();
        let kept = heap.alloc_str("kept").unwrap();
        let bytes = heap.bytes();
        heap.fails_to_allocate.set(true);
        let results = [
            heap.alloc_str("a"),
            heap.alloc_str_joined(&["a", "b"]),
            heap.alloc_str_subclass("a", TypeId(300), ShapeId(400)),
        ];
        for result in results {
            assert_eq!(result.unwrap_err().kind, ErrorKind::MemoryError);
        }
        assert_eq!((heap.live_objects(), heap.bytes()), (1, bytes));
        heap.fails_to_allocate.set(false);
        heap.alloc_str("b").unwrap();
        collect(&mut heap, iter::once(kept));
        assert_eq!((heap.live_objects(), heap.bytes()), (1, bytes));
    }

    #[test]
    fn the_hash_depends_only_on_the_text() {
        let (heap, _) = new_heap();
        let mut hashes = HashSet::new();
        for text in texts() {
            let first = heap.alloc_str(&text).unwrap();
            let second = heap
                .alloc_str_subclass(&text, TypeId(300), ShapeId(400))
                .unwrap();
            let hash = heap.str(first).unwrap().hash();
            assert_eq!(heap.str(first).unwrap().hash(), hash);
            assert_eq!(heap.str(second).unwrap().hash(), hash);
            assert!(hash != 0 && hash != -1);
            assert!(hashes.insert(hash), "{text:?} has the hash of another text");
        }
        // This must stay the same in every run and on every machine.
        assert_eq!(hash_bytes(b"spam"), 6_306_115_744_360_125_099);
        assert_eq!(hash_bytes(b"a longer text"), 6_867_900_353_952_776_673);
    }

    /// A dictionary starts with the low bits, so similar names must differ there.
    #[test]
    #[cfg_attr(miri, ignore = "it takes minutes and uses no unsafe code")]
    fn similar_texts_have_different_low_bits() {
        const SLOTS: usize = 1 << 12;
        for prefix in ["", "item-", "a_long_common_prefix_"] {
            let slots: HashSet<i64> = (0..SLOTS)
                .map(|number| hash_bytes(format!("{prefix}{number}").as_bytes()))
                .map(|hash| hash & ((1 << 12) - 1))
                .collect();
            // Random numbers would fill 63 % of the slots.
            assert!(
                slots.len() > SLOTS * 60 / 100,
                "{prefix:?}: {}",
                slots.len()
            );
        }
    }
}
