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

use std::alloc::Layout;
use std::cell::Cell;
use std::mem::{self, MaybeUninit, offset_of};
use std::ptr;
use std::slice;

use super::objects::Attributes;
use super::slab;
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
// `Str` is the part after the header. Creating a string writes a `Prefix`, and reading it uses
// a `Str`.
const _: () = {
    let start = size_of::<Header>();
    assert!(offset_of!(Prefix, lengths) == start + offset_of!(Str, lengths));
    assert!(offset_of!(Prefix, hash) == start + offset_of!(Str, hash));
    // The bytes need no alignment, so they begin right after `hash`.
    let text = offset_of!(Str, hash) + size_of::<Cell<i64>>();
    assert!(size_of::<Prefix>() == start + text);
};
const _: () = assert!(align_of::<Prefix>() == MIN_ALIGNMENT);
const _: () = assert!(align_of::<Attributes>() == MIN_ALIGNMENT);

impl Str {
    #[inline]
    pub const fn as_str(&self) -> &str {
        // SAFETY: Every string constructor copies bytes only from valid `&str`s, and
        // nothing changes them afterwards.
        unsafe { str::from_utf8_unchecked(&self.text) }
    }

    /// The number of characters, which is `len()` in Python.
    ///
    /// This value is a hint (callers of [`Heap::alloc_str_with_chars`] or
    /// [`Heap::alloc_str_with`] may pass an inaccurate count) and is never a reason for
    /// `unsafe` code: index with `as_bytes().get(..)` or `str::get(..)`, check that a
    /// single byte is below `0x80` before `str::from_utf8_unchecked`, and bound loops by
    /// the byte length.
    #[inline]
    pub const fn char_len(&self) -> usize {
        to_usize(self.lengths.chars)
    }

    /// Whether the stored character count equals the byte length.
    ///
    /// When the character count is accurate, every character is one byte. Like
    /// [`Str::char_len`], this is a hint and never a reason for `unsafe` code: index with
    /// `as_bytes().get(..)` or `str::get(..)`, check that a single byte is below `0x80`
    /// before `str::from_utf8_unchecked`, and bound loops by the byte length.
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

/// Returns the layout that `Heap::alloc_text` or `Heap::alloc_str_buffer` used for this
/// object.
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

/// Returns the allocated size in bytes of a plain string without attributes.
///
/// # Safety
///
/// The pointer must belong to a live object of [`Kind::Str`] without `HAS_ATTRIBUTES`.
#[inline]
pub(super) unsafe fn plain_size(object: *mut Header) -> usize {
    // SAFETY: The caller promises this is a live plain string.
    attributes_offset(unsafe { text_bytes(object) })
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
    // with the text after it, and `alloc_text` or `finish_plain_str` initialized them.
    unsafe { &*text }
}

/// Writes UTF-8 chunks directly into a newly allocated heap string.
///
/// Only valid `&str` slices can be appended, so the written prefix is always initialized
/// and valid UTF-8.
pub struct StrWriter<'buf> {
    buffer: &'buf mut [MaybeUninit<u8>],
    written: usize,
}

impl StrWriter<'_> {
    /// Copies `text` into the string buffer. Returns `false` if it does not fit.
    #[inline]
    pub fn push_str(&mut self, text: &str) -> bool {
        let bytes = text.as_bytes();
        let Some(end) = self.written.checked_add(bytes.len()) else {
            return false;
        };
        let Some(target) = self.buffer.get_mut(self.written..end) else {
            return false;
        };
        if bytes.len() <= 32 {
            // SAFETY: `target` has exact length `bytes.len() <= 32` inside a newly
            // allocated unlinked buffer, so it cannot overlap `bytes`.
            unsafe {
                copy_short(
                    bytes.as_ptr(),
                    target.as_mut_ptr().cast::<u8>(),
                    bytes.len(),
                );
            }
        } else {
            target.write_copy_of_slice(bytes);
        }
        self.written = end;
        true
    }

    /// The number of bytes written so far.
    #[cfg(test)]
    pub const fn written(&self) -> usize {
        self.written
    }

    /// The number of bytes still available in the buffer.
    #[cfg(test)]
    pub const fn remaining(&self) -> usize {
        self.buffer.len().saturating_sub(self.written)
    }
}

/// Owns a raw string allocation until it is linked into the heap.
///
/// If an error or panic unwinds before the string joins a heap list, dropping this guard
/// frees the buffer (or returns the slab slot) without leaving uninitialized memory
/// reachable.
struct RawStringAllocation<'heap> {
    heap: &'heap Heap,
    memory: *mut u8,
    layout: Layout,
    slab_flag: u8,
}

impl Drop for RawStringAllocation<'_> {
    fn drop(&mut self) {
        // SAFETY: `self.memory` came from `Heap::alloc_buffer` with `self.layout` and
        // `self.slab_flag`, and was not linked into the heap.
        unsafe {
            self.heap
                .free_unlinked(self.memory, self.layout, self.slab_flag);
        };
    }
}

/// Copies `len <= 32` bytes without calling libc `memcpy`.
///
/// # Safety
///
/// `src` must be valid for reads of `len` bytes, `dst` must be valid for writes of `len`
/// bytes, and the two ranges must not overlap.
#[inline]
unsafe fn copy_short(src: *const u8, dst: *mut u8, len: usize) {
    debug_assert!(len <= 32);
    // SAFETY: Every fixed-width copy stays strictly inside `0..len` on both `src` and
    // `dst`, and the caller guarantees the ranges are valid and non-overlapping.
    unsafe {
        if len >= 16 {
            ptr::copy_nonoverlapping(src, dst, 16);
            ptr::copy_nonoverlapping(src.add(len - 16), dst.add(len - 16), 16);
        } else if len >= 8 {
            ptr::copy_nonoverlapping(src, dst, 8);
            ptr::copy_nonoverlapping(src.add(len - 8), dst.add(len - 8), 8);
        } else if len >= 4 {
            ptr::copy_nonoverlapping(src, dst, 4);
            ptr::copy_nonoverlapping(src.add(len - 4), dst.add(len - 4), 4);
        } else if len >= 2 {
            ptr::copy_nonoverlapping(src, dst, 2);
            ptr::copy_nonoverlapping(src.add(len - 2), dst.add(len - 2), 2);
        } else if len == 1 {
            *dst = *src;
        }
    }
}

/// Two-digit ASCII pairs `00`..`99`, so integer formatting divides by 100 per step.
const TWO_DIGITS: &[u8; 200] = b"\
0001020304050607080910111213141516171819\
2021222324252627282930313233343536373839\
4041424344454647484950515253545556575859\
6061626364656667686970717273747576777879\
8081828384858687888990919293949596979899";

/// Formats `number` into the tail of `buffer` and returns the ASCII slice.
#[inline]
pub fn format_small_int(number: i64, buffer: &mut [u8; 20]) -> &str {
    let mut start = buffer.len();
    let mut rest = number.unsigned_abs();
    while rest >= 100 {
        let pair = usize::try_from(rest % 100).unwrap_or(0) * 2;
        rest /= 100;
        start -= 2;
        if let (Some(dst), Some(src)) = (
            buffer.get_mut(start..start + 2),
            TWO_DIGITS.get(pair..pair + 2),
        ) {
            dst.copy_from_slice(src);
        }
    }
    if rest >= 10 {
        let pair = usize::try_from(rest).unwrap_or(0) * 2;
        start -= 2;
        if let (Some(dst), Some(src)) = (
            buffer.get_mut(start..start + 2),
            TWO_DIGITS.get(pair..pair + 2),
        ) {
            dst.copy_from_slice(src);
        }
    } else {
        start -= 1;
        if let Some(byte) = buffer.get_mut(start) {
            *byte = b'0' + u8::try_from(rest).unwrap_or(0);
        }
    }
    if number < 0 {
        start -= 1;
        if let Some(byte) = buffer.get_mut(start) {
            *byte = b'-';
        }
    }
    let digits = buffer.get(start..).unwrap_or_default();
    // SAFETY: `digits` contains only ASCII `'-'` and `'0'..='9'`.
    unsafe { str::from_utf8_unchecked(digits) }
}

/// Largest text length whose plain `Str` (`Prefix` + rounded text) fits in a 64-byte slab.
const MAX_SLAB_TEXT_BYTES: usize = slab::MAX_SLAB_SIZE - size_of::<Prefix>();

impl Heap {
    /// Allocates and finishes a plain `Str` of at most 32 bytes directly from a slab,
    /// avoiding `Layout` construction and libc `memcpy`.
    ///
    /// # Safety
    ///
    /// `fill` must initialize `byte_len` valid UTF-8 bytes at the given pointer.
    #[inline]
    unsafe fn alloc_short_slab_str(
        &self,
        byte_len: usize,
        chars: u32,
        fill: impl FnOnce(*mut u8),
    ) -> Result<Value, Raised> {
        debug_assert!(slab::USE_SLABS && byte_len <= MAX_SLAB_TEXT_BYTES);
        #[cfg(test)]
        if self.fails_to_allocate.get() {
            return Err(memory_error());
        }
        let size = attributes_offset(byte_len);
        let Some(class) = slab::class_index(size) else {
            return Err(memory_error());
        };
        let raw = self.slabs.alloc(class).ok_or_else(memory_error)?;
        let slab_flag = slab::flag_for_class(class);
        let object = raw.cast::<Prefix>();
        let header = self.new_header(
            TypeId::STR,
            ShapeId::of_type(TypeId::STR),
            Kind::Str,
            slab_flag,
        );
        #[allow(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "byte_len <= MAX_SLAB_TEXT_BYTES (32) always fits in u32"
        )]
        let lengths = Lengths {
            bytes: byte_len as u32,
            chars,
        };
        // SAFETY: `raw` is a fresh slab slot of at least `size >= size_of::<Prefix>() + byte_len`,
        // aligned to `SLAB_ALIGNMENT >= align_of::<Prefix>()`.
        unsafe {
            object.write(Prefix {
                header,
                lengths,
                hash: Cell::new(0),
            });
            fill(raw.add(size_of::<Prefix>()));
        }
        // SAFETY: `Prefix` and all `byte_len` UTF-8 bytes are initialized, and plain
        // strings live in a slab with no attributes and no `Drop`.
        let value = unsafe { self.add_object(object.cast(), size, true) };
        let Some(value) = value else {
            // SAFETY: `raw` is an unlinked slot of `class` in `self.slabs`.
            unsafe { self.slabs.free_slot(raw, class) };
            return Err(memory_error());
        };
        Ok(value)
    }

    /// Copies `text` to the heap.
    ///
    /// # Errors
    ///
    /// Raises `MemoryError` if the text has 4 GiB or more, or if there is not enough
    /// memory.
    pub fn alloc_str(&self, text: &str) -> Result<Value, Raised> {
        self.alloc_str_with_chars(text, text.chars().count())
    }

    /// Copies ASCII `text` to the heap without scanning for multi-byte characters.
    ///
    /// # Errors
    ///
    /// Fails like [`Heap::alloc_str`].
    pub fn alloc_str_ascii(&self, text: &str) -> Result<Value, Raised> {
        debug_assert!(text.is_ascii(), "alloc_str_ascii requires ASCII text");
        self.alloc_str_with_chars(text, text.len())
    }

    /// Formats a small integer directly into a heap string without intermediate UTF-8
    /// validation or heap buffers.
    ///
    /// # Errors
    ///
    /// Raises `MemoryError` if allocation fails.
    pub fn alloc_str_small_int(&self, number: i64) -> Result<Value, Raised> {
        let mut buffer = [0_u8; 20];
        let text = format_small_int(number, &mut buffer);
        self.alloc_str_with_chars(text, text.len())
    }

    /// Copies `text` to the heap using a caller-supplied character count, skipping the
    /// UTF-8 character scan.
    ///
    /// A wrong `chars` value never causes undefined behavior; it only makes
    /// [`Str::char_len`] and [`Str::is_ascii`] inaccurate.
    ///
    /// # Errors
    ///
    /// Fails like [`Heap::alloc_str`].
    #[inline]
    pub fn alloc_str_with_chars(&self, text: &str, chars: usize) -> Result<Value, Raised> {
        let len = text.len();
        if slab::USE_SLABS && len <= MAX_SLAB_TEXT_BYTES {
            let chars = u32::try_from(chars).unwrap_or(u32::MAX);
            // SAFETY: `text` is valid UTF-8 and cannot overlap freshly allocated memory.
            return unsafe {
                self.alloc_short_slab_str(len, chars, |dst| {
                    copy_short(text.as_ptr(), dst, len);
                })
            };
        }
        self.alloc_str_with_chars_slow(text, chars)
    }

    #[inline(never)]
    fn alloc_str_with_chars_slow(&self, text: &str, chars: usize) -> Result<Value, Raised> {
        let (byte_len, allocation) = self.alloc_str_buffer(text.len())?;
        // SAFETY: `allocation` has room for `text.len()` bytes right after `Prefix`, and
        // `text` cannot overlap freshly allocated memory.
        unsafe {
            ptr::copy_nonoverlapping(
                text.as_ptr(),
                allocation.memory.add(size_of::<Prefix>()),
                text.len(),
            );
        }
        // SAFETY: All `text.len()` bytes after `Prefix` are valid UTF-8 from `text`.
        unsafe {
            self.finish_plain_str(
                allocation,
                Lengths {
                    bytes: byte_len,
                    chars: u32::try_from(chars).unwrap_or(u32::MAX),
                },
            )
        }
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

    /// Concatenates two heap strings in one allocation without re-counting characters.
    ///
    /// # Errors
    ///
    /// Fails like [`Heap::alloc_str`].
    pub fn alloc_str_concat(&self, left: &Str, right: &Str) -> Result<Value, Raised> {
        let left_bytes = left.as_str().as_bytes();
        let right_bytes = right.as_str().as_bytes();
        let total = left_bytes
            .len()
            .checked_add(right_bytes.len())
            .ok_or_else(memory_error)?;
        let chars = left.lengths.chars.saturating_add(right.lengths.chars);
        if slab::USE_SLABS && total <= MAX_SLAB_TEXT_BYTES {
            // SAFETY: Both inputs are valid UTF-8, `left_bytes.len() + right_bytes.len() == total <= 32`,
            // and neither slice can overlap the newly allocated slab slot.
            return unsafe {
                self.alloc_short_slab_str(total, chars, |dst| {
                    copy_short(left_bytes.as_ptr(), dst, left_bytes.len());
                    copy_short(
                        right_bytes.as_ptr(),
                        dst.add(left_bytes.len()),
                        right_bytes.len(),
                    );
                })
            };
        }
        let (byte_len, allocation) = self.alloc_str_buffer(total)?;
        // SAFETY: `allocation` has room for `left_bytes.len() + right_bytes.len()` bytes
        // after `Prefix`, and neither slice overlaps freshly allocated memory.
        unsafe {
            let target = allocation.memory.add(size_of::<Prefix>());
            ptr::copy_nonoverlapping(left_bytes.as_ptr(), target, left_bytes.len());
            ptr::copy_nonoverlapping(
                right_bytes.as_ptr(),
                target.add(left_bytes.len()),
                right_bytes.len(),
            );
        }
        // SAFETY: Both inputs are valid UTF-8, so their concatenation is valid UTF-8.
        unsafe {
            self.finish_plain_str(
                allocation,
                Lengths {
                    bytes: byte_len,
                    chars,
                },
            )
        }
    }

    /// Allocates a string of `bytes` bytes and `chars` characters, filling it via `write`.
    ///
    /// Frees the buffer without adding it to the heap on error or panic. Never exposes
    /// uninitialized bytes even if `write` writes fewer than `bytes` bytes. A wrong
    /// `chars` value never causes undefined behavior.
    ///
    /// # Errors
    ///
    /// Raises `MemoryError` if `bytes` is 4 GiB or more or allocation fails, or propagates
    /// an error returned by `write`.
    pub fn alloc_str_with(
        &self,
        bytes: usize,
        chars: usize,
        write: impl FnOnce(&mut StrWriter<'_>) -> Result<(), Raised>,
    ) -> Result<Value, Raised> {
        let (byte_len, allocation) = self.alloc_str_buffer(bytes)?;
        let written = {
            // SAFETY: `allocation` has room for `bytes` bytes right after `Prefix`.
            let text_start = unsafe { allocation.memory.add(size_of::<Prefix>()) };
            // SAFETY: `text_start` points to `bytes` allocated, uniquely owned bytes.
            let buffer =
                unsafe { slice::from_raw_parts_mut(text_start.cast::<MaybeUninit<u8>>(), bytes) };
            let mut writer = StrWriter { buffer, written: 0 };
            write(&mut writer)?;
            writer.written
        };
        if written != bytes {
            return self.finish_short_str(&allocation, written);
        }
        // SAFETY: `write` initialized all `bytes` bytes after `Prefix` from valid `&str`
        // chunks, and `allocation` has not joined the heap list yet.
        unsafe {
            self.finish_plain_str(
                allocation,
                Lengths {
                    bytes: byte_len,
                    chars: u32::try_from(chars).unwrap_or(u32::MAX),
                },
            )
        }
    }

    fn alloc_str_buffer(&self, bytes: usize) -> Result<(u32, RawStringAllocation<'_>), Raised> {
        let byte_len = u32::try_from(bytes).map_err(|_| memory_error())?;
        let layout = layout_for(bytes, false).ok_or_else(memory_error)?;
        let (memory, slab_flag) = self.alloc_buffer(layout)?;
        Ok((
            byte_len,
            RawStringAllocation {
                heap: self,
                memory,
                layout,
                slab_flag,
            },
        ))
    }

    /// Writes `Prefix` for a plain string whose text bytes are initialized and links it
    /// into the heap.
    ///
    /// # Safety
    ///
    /// `allocation` must have layout `layout_for(lengths.bytes, false)` and the
    /// `lengths.bytes` bytes after `Prefix` must be initialized with valid UTF-8.
    unsafe fn finish_plain_str(
        &self,
        allocation: RawStringAllocation<'_>,
        lengths: Lengths,
    ) -> Result<Value, Raised> {
        let object = allocation.memory.cast::<Prefix>();
        let header = self.new_header(
            TypeId::STR,
            ShapeId::of_type(TypeId::STR),
            Kind::Str,
            allocation.slab_flag,
        );
        // SAFETY: `allocation` starts with room for `Prefix`, aligned to `MIN_ALIGNMENT`.
        unsafe {
            object.write(Prefix {
                header,
                lengths,
                hash: Cell::new(0),
            });
        }
        let is_plain_slab = allocation.slab_flag != 0;
        // SAFETY: Both `Prefix` and the text bytes are initialized, and the allocation
        // has the layout `layout_of` will compute (or belongs to `slab_flag`). Plain
        // strings have no attributes and need no `Drop`.
        let value =
            unsafe { self.add_object(object.cast(), allocation.layout.size(), is_plain_slab) };
        let Some(value) = value else {
            // `allocation` drops here and frees the buffer or returns the slab slot.
            return Err(memory_error());
        };
        mem::forget(allocation);
        Ok(value)
    }

    /// Copies the initialized UTF-8 prefix of a short `alloc_str_with` write into an
    /// exact-size string so no uninitialized bytes become visible.
    #[cold]
    #[inline(never)]
    fn finish_short_str(
        &self,
        allocation: &RawStringAllocation<'_>,
        written: usize,
    ) -> Result<Value, Raised> {
        // SAFETY: `StrWriter` initialized `written` bytes after `Prefix` from valid
        // `&str` chunks, and `allocation` stays alive for the whole call.
        let text = unsafe {
            let start = allocation.memory.add(size_of::<Prefix>());
            let bytes = slice::from_raw_parts(start, written);
            str::from_utf8_unchecked(bytes)
        };
        self.alloc_str(text)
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
        let (raw, slab_flag) = self.alloc_buffer(layout)?;
        let object = raw.cast::<Prefix>();
        let (flags, shape) = root_shape.map_or_else(
            || (slab_flag, ShapeId::of_type(type_id)),
            |shape| (HAS_ATTRIBUTES | slab_flag, shape),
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
        let is_plain_slab = slab_flag != 0 && root_shape.is_none();
        // SAFETY: The object is complete, and the pointer may access all of it.
        let value = unsafe { self.add_object(object.cast(), layout.size(), is_plain_slab) };
        value.ok_or_else(|| {
            // SAFETY: `raw` came from `alloc_buffer` with this layout and `slab_flag`,
            // and no value points to it. New attributes own nothing.
            unsafe { self.free_unlinked(raw, layout, slab_flag) };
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
        assert_eq!(error.native(), (ErrorKind::MemoryError, ""));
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
            assert_eq!(result.unwrap_err().native().0, ErrorKind::MemoryError);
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

    #[test]
    fn alloc_str_ascii_and_with_chars_skip_scan_safely() {
        let (mut heap, _) = new_heap();
        let ascii = heap.alloc_str_ascii("item-42").unwrap();
        let ascii_str = heap.str_exact(ascii).unwrap();
        assert_eq!(ascii_str.as_str(), "item-42");
        assert_eq!(ascii_str.char_len(), 7);
        assert!(ascii_str.is_ascii());

        let exact = heap.alloc_str_with_chars("café", 4).unwrap();
        let exact_str = heap.str_exact(exact).unwrap();
        assert_eq!(exact_str.as_str(), "café");
        assert_eq!(exact_str.char_len(), 4);
        assert!(!exact_str.is_ascii());

        // A wrong character count must never cause UB, only a wrong char_len / is_ascii.
        let wrong_small = heap.alloc_str_with_chars("café", 1).unwrap();
        let wrong_large = heap.alloc_str_with_chars("café", usize::MAX).unwrap();
        let wrong_match = heap.alloc_str_with_chars("café", 5).unwrap();
        assert_eq!(heap.str(wrong_small).unwrap().as_str(), "café");
        assert_eq!(heap.str(wrong_small).unwrap().char_len(), 1);
        assert_eq!(heap.str(wrong_large).unwrap().as_str(), "café");
        assert_eq!(
            heap.str(wrong_large).unwrap().char_len(),
            to_usize(u32::MAX)
        );
        assert_eq!(heap.str(wrong_match).unwrap().as_str(), "café");
        assert_eq!(heap.str(wrong_match).unwrap().char_len(), 5);
        assert!(heap.str(wrong_match).unwrap().is_ascii());

        collect(
            &mut heap,
            [ascii, exact, wrong_small, wrong_large, wrong_match].into_iter(),
        );
        assert_eq!(heap.live_objects(), 5);
        collect(&mut heap, iter::empty());
        assert_eq!((heap.live_objects(), heap.bytes()), (0, 0));
    }

    #[test]
    fn alloc_str_concat_combines_heap_strings() {
        let (mut heap, _) = new_heap();
        let empty = heap.alloc_str_ascii("").unwrap();
        let left = heap.alloc_str("größe ").unwrap();
        let right = heap.alloc_str("10 €").unwrap();
        let joined = heap
            .alloc_str_concat(heap.str(left).unwrap(), heap.str(right).unwrap())
            .unwrap();
        let joined_str = heap.str_exact(joined).unwrap();
        assert_eq!(joined_str.as_str(), "größe 10 €");
        assert_eq!(joined_str.char_len(), "größe 10 €".chars().count());
        assert!(!joined_str.is_ascii());

        // Concatenating a string with itself or empty works cleanly.
        let doubled = heap
            .alloc_str_concat(heap.str(left).unwrap(), heap.str(left).unwrap())
            .unwrap();
        assert_eq!(heap.str(doubled).unwrap().as_str(), "größe größe ");
        let with_empty = heap
            .alloc_str_concat(heap.str(empty).unwrap(), heap.str(empty).unwrap())
            .unwrap();
        assert_eq!(heap.str(with_empty).unwrap().as_str(), "");
        assert_eq!(heap.str(with_empty).unwrap().char_len(), 0);
        assert!(heap.str(with_empty).unwrap().is_ascii());

        collect(&mut heap, iter::once(joined));
        assert_eq!(heap.live_objects(), 1);
        assert_eq!(heap.str(joined).unwrap().as_str(), "größe 10 €");
        collect(&mut heap, iter::empty());
        assert_eq!((heap.live_objects(), heap.bytes()), (0, 0));
    }

    #[test]
    fn alloc_str_with_writes_directly_and_handles_short_writes() {
        let (mut heap, _) = new_heap();
        let parts: Vec<Value> = ["alpha", "béta", "γ"]
            .into_iter()
            .map(|text| heap.alloc_str(text).unwrap())
            .collect();
        let sep = heap.alloc_str(", ").unwrap();
        let sep_str = heap.str(sep).unwrap();
        let total_bytes: usize = parts
            .iter()
            .map(|&v| heap.str(v).unwrap().as_str().len())
            .sum::<usize>()
            + sep_str.as_str().len() * (parts.len() - 1);
        let total_chars: usize = parts
            .iter()
            .map(|&v| heap.str(v).unwrap().char_len())
            .sum::<usize>()
            + sep_str.char_len() * (parts.len() - 1);

        let joined = heap
            .alloc_str_with(total_bytes, total_chars, |writer| {
                assert_eq!(writer.written(), 0);
                assert_eq!(writer.remaining(), total_bytes);
                for (index, &part) in parts.iter().enumerate() {
                    if index > 0 {
                        assert!(writer.push_str(sep_str.as_str()));
                    }
                    assert!(writer.push_str(heap.str(part).unwrap().as_str()));
                }
                assert_eq!(writer.written(), total_bytes);
                assert_eq!(writer.remaining(), 0);
                assert!(!writer.push_str("x"));
                assert!(writer.push_str(""));
                Ok(())
            })
            .unwrap();
        let joined_str = heap.str_exact(joined).unwrap();
        assert_eq!(joined_str.as_str(), "alpha, béta, γ");
        assert_eq!(joined_str.char_len(), "alpha, béta, γ".chars().count());

        // Short write copies only initialized UTF-8 bytes into an exact-size string.
        let short = heap
            .alloc_str_with(64, 64, |writer| {
                assert!(writer.push_str("hi "));
                assert!(writer.push_str("é"));
                assert!(!writer.push_str(&"z".repeat(64)));
                Ok(())
            })
            .unwrap();
        let short_str = heap.str_exact(short).unwrap();
        assert_eq!(short_str.as_str(), "hi é");
        assert_eq!(short_str.char_len(), 4);

        // Zero-byte write and empty short write.
        let empty = heap.alloc_str_with(0, 0, |_| Ok(())).unwrap();
        assert_eq!(heap.str(empty).unwrap().as_str(), "");
        let empty_short = heap.alloc_str_with(16, 16, |_| Ok(())).unwrap();
        assert_eq!(heap.str(empty_short).unwrap().as_str(), "");

        collect(&mut heap, [joined, short, empty, empty_short].into_iter());
        assert_eq!(heap.live_objects(), 4);
        collect(&mut heap, iter::empty());
        assert_eq!((heap.live_objects(), heap.bytes()), (0, 0));
    }

    #[test]
    fn alloc_str_with_cleans_up_on_error_panic_and_nested_alloc() {
        let (mut heap, _) = new_heap();
        let kept = heap.alloc_str("kept").unwrap();
        let before = (heap.live_objects(), heap.bytes());

        // Error frees the raw buffer without touching the heap list or counters.
        let err = heap
            .alloc_str_with(32, 32, |writer| {
                assert!(writer.push_str("partial"));
                Err(Raised::new(ErrorKind::ValueError, "boom"))
            })
            .unwrap_err();
        assert_eq!(err.native().0, ErrorKind::ValueError);
        assert_eq!((heap.live_objects(), heap.bytes()), before);

        // Panic unwinds and frees the raw buffer cleanly.
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = heap.alloc_str_with(32, 32, |writer| {
                let _ = writer.push_str("partial");
                panic!("writer panicked");
            });
        }));
        assert!(panicked.is_err());
        assert_eq!((heap.live_objects(), heap.bytes()), before);

        // Nested heap allocation inside the writer preserves the intrusive object list.
        let mut nested = Value::NONE;
        let outer = heap
            .alloc_str_with(4, 4, |writer| {
                nested = heap.alloc_str("inner").unwrap();
                assert!(writer.push_str("abcd"));
                Ok(())
            })
            .unwrap();
        assert_eq!(heap.str(nested).unwrap().as_str(), "inner");
        assert_eq!(heap.str(outer).unwrap().as_str(), "abcd");
        assert_eq!(heap.live_objects(), 3);

        // OOM during alloc_str_with / alloc_str_ascii / alloc_str_concat.
        let snap = (heap.live_objects(), heap.bytes());
        heap.fails_to_allocate.set(true);
        assert_eq!(
            heap.alloc_str_ascii("a").unwrap_err().native().0,
            ErrorKind::MemoryError
        );
        assert_eq!(
            heap.alloc_str_with_chars("a", 1).unwrap_err().native().0,
            ErrorKind::MemoryError
        );
        assert_eq!(
            heap.alloc_str_concat(heap.str(kept).unwrap(), heap.str(outer).unwrap())
                .unwrap_err()
                .native()
                .0,
            ErrorKind::MemoryError
        );
        assert_eq!(
            heap.alloc_str_with(8, 8, |_| Ok(()))
                .unwrap_err()
                .native()
                .0,
            ErrorKind::MemoryError
        );
        assert_eq!((heap.live_objects(), heap.bytes()), snap);
        heap.fails_to_allocate.set(false);

        // Oversized request fails with MemoryError.
        assert_eq!(
            heap.alloc_str_with(to_usize(u32::MAX) + 1, 0, |_| Ok(()))
                .unwrap_err()
                .native()
                .0,
            ErrorKind::MemoryError
        );

        collect(&mut heap, [kept, nested, outer].into_iter());
        assert_eq!(heap.live_objects(), 3);
        collect(&mut heap, iter::empty());
        assert_eq!((heap.live_objects(), heap.bytes()), (0, 0));
    }
}
