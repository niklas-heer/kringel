//! Tuples, which keep their items in the same allocation as their header.
//!
//! ```text
//! Header (16) | length in items (8) | items (8 * len)
//! ```
//!
//! In an instance of a subclass of `tuple`, [`Attributes`] follow right after the items.
//! Both [`Value`] and [`Attributes`] are 8-byte aligned, so no padding is needed.

#![allow(
    clippy::cast_ptr_alignment,
    reason = "every tuple allocation is aligned to 8 bytes, even when passing through `*mut u8`"
)]

use std::alloc::Layout;
use std::ptr;
use std::slice;

use super::objects::Attributes;
use super::{HAS_ATTRIBUTES, Header, Heap, Kind, TypeId, memory_error, type_matches_kind};
use crate::error::{ErrorKind, Raised};
use crate::types::shape::ShapeId;
use crate::value::{MIN_ALIGNMENT, Value};

/// The fixed-size part of a tuple object.
#[repr(C)]
struct Prefix {
    header: Header,
    len: usize,
}

const _: () = assert!(size_of::<Prefix>() == 24);
const _: () = assert!(align_of::<Prefix>() == MIN_ALIGNMENT);
const _: () = assert!(align_of::<Value>() == MIN_ALIGNMENT);
const _: () = assert!(align_of::<Attributes>() == MIN_ALIGNMENT);

/// The offset of the attributes from the start of a tuple object.
const fn attributes_offset(item_count: usize) -> usize {
    // A tuple is at most 4 GiB, so this cannot overflow.
    size_of::<Prefix>() + item_count * size_of::<Value>()
}

fn layout_for(item_count: usize, has_attributes: bool) -> Option<Layout> {
    let items_bytes = item_count.checked_mul(size_of::<Value>())?;
    let attributes = if has_attributes {
        size_of::<Attributes>()
    } else {
        0
    };
    let size = size_of::<Prefix>()
        .checked_add(items_bytes)?
        .checked_add(attributes)?;
    // One object is at most 4 GiB.
    u32::try_from(size).ok()?;
    Layout::from_size_align(size, MIN_ALIGNMENT).ok()
}

/// Returns the number of items in a tuple object.
///
/// # Safety
///
/// The pointer must belong to a live object of [`Kind::Tuple`].
unsafe fn item_count(object: *mut Header) -> usize {
    // SAFETY: The object starts with a `Prefix`.
    unsafe { (*object.cast::<Prefix>()).len }
}

/// Returns the items of a tuple object.
///
/// # Safety
///
/// The pointer must belong to a live object of [`Kind::Tuple`], and stay alive for `'a`.
pub(super) unsafe fn items<'a>(object: *mut Header) -> &'a [Value] {
    // SAFETY: The caller promises this is a live tuple.
    let len = unsafe { item_count(object) };
    // SAFETY: The items start right after `Prefix`, inside the allocation.
    let start = unsafe { object.cast::<Prefix>().add(1) }.cast::<Value>();
    // SAFETY: `alloc_items` initialized all `len` values, and tuples are immutable.
    unsafe { slice::from_raw_parts(start, len) }
}

/// Returns the layout that `Heap::alloc_items` used for this object.
///
/// # Safety
///
/// The pointer must belong to a live object of [`Kind::Tuple`].
pub(super) unsafe fn layout_of(object: *mut Header) -> Layout {
    // SAFETY: The caller promises this is a live tuple, and the header is live.
    let (len, flags) = unsafe { (item_count(object), (*object).flags) };
    // The object exists, so its layout was valid.
    layout_for(len, flags & HAS_ATTRIBUTES != 0).unwrap_or(Layout::new::<Prefix>())
}

/// Returns where the attributes of a tuple start, if it has some.
///
/// # Safety
///
/// The pointer must belong to a live object of [`Kind::Tuple`].
pub(super) unsafe fn offset_of_attributes(object: *mut Header) -> usize {
    // SAFETY: The caller promises the same.
    attributes_offset(unsafe { item_count(object) })
}

#[cold]
fn invalid_tuple_type() -> Raised {
    Raised::new(ErrorKind::TypeError, "invalid type id for tuple")
}

impl Heap {
    /// Copies `items` into a tuple in one allocation.
    ///
    /// # Errors
    ///
    /// Raises `MemoryError` if the tuple would exceed 4 GiB or if there is not enough
    /// memory.
    pub fn alloc_tuple(&self, items: &[Value]) -> Result<Value, Raised> {
        self.alloc_items(items, TypeId::TUPLE, None)
    }

    /// Like [`Heap::alloc_tuple`], for an instance of a subclass of `tuple`.
    ///
    /// # Errors
    ///
    /// Fails like [`Heap::alloc_tuple`].
    pub fn alloc_tuple_subclass(
        &self,
        items: &[Value],
        type_id: TypeId,
        root_shape: ShapeId,
    ) -> Result<Value, Raised> {
        if !type_matches_kind(type_id, Kind::Tuple) {
            return Err(invalid_tuple_type());
        }
        self.alloc_items(items, type_id, Some(root_shape))
    }

    fn alloc_items(
        &self,
        items: &[Value],
        type_id: TypeId,
        root_shape: Option<ShapeId>,
    ) -> Result<Value, Raised> {
        let layout = layout_for(items.len(), root_shape.is_some()).ok_or_else(memory_error)?;
        let (raw, slab_flag) = self.alloc_buffer(layout)?;
        let object = raw.cast::<Prefix>();
        let (flags, shape) = root_shape.map_or_else(
            || (slab_flag, ShapeId::of_type(type_id)),
            |shape| (HAS_ATTRIBUTES | slab_flag, shape),
        );
        let header = self.new_header(type_id, shape, Kind::Tuple, flags);
        // SAFETY: The memory is new and large enough for `layout`, which starts with a
        // `Prefix`.
        unsafe {
            object.write(Prefix {
                header,
                len: items.len(),
            });
        }
        // SAFETY: The items start right after `Prefix`, inside the allocation.
        let target = unsafe { object.add(1) }.cast::<Value>();
        // SAFETY: `layout` has room for `items.len()` values, and `items` cannot overlap
        // freshly allocated memory.
        unsafe { ptr::copy_nonoverlapping(items.as_ptr(), target, items.len()) };
        if root_shape.is_some() {
            // SAFETY: `layout` has room for `Attributes` at this offset, aligned to 8 bytes.
            unsafe {
                object
                    .byte_add(attributes_offset(items.len()))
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

    /// Returns the items if `value` is a `tuple`, or an instance of a subclass.
    #[inline]
    pub fn tuple(&self, value: Value) -> Option<&[Value]> {
        let object = self.find(value, Kind::Tuple)?;
        // SAFETY: By rule 2 this is a live tuple, and by rule 4 it stays alive while the
        // result borrows the heap.
        Some(unsafe { items(object) })
    }

    /// Returns the items if `value` is an exact `tuple` (not a subclass).
    #[inline]
    #[allow(
        clippy::unused_self,
        reason = "the borrow keeps the object alive, as rule 4 needs"
    )]
    pub fn tuple_exact(&self, value: Value) -> Option<&[Value]> {
        let object = value.as_heap_pointer()?.cast::<Header>();
        // SAFETY: The object is live by rule 2.
        if unsafe { (*object).type_id } != TypeId::TUPLE {
            return None;
        }
        // SAFETY: By rule 6, `TypeId::TUPLE` guarantees `Kind::Tuple`. By rule 4 the
        // object stays alive while the result borrows the heap.
        Some(unsafe { items(object) })
    }
}

#[cfg(test)]
mod tests {
    use std::iter;

    use super::super::tests::{collect, new_heap};
    use super::*;
    use crate::error::ErrorKind;
    use crate::heap::List;

    #[test]
    fn tuples_can_be_read() {
        let (heap, _) = new_heap();
        let long = if cfg!(miri) { 100 } else { 1_000 };
        let lengths: Vec<usize> = (0..=17).chain([long]).collect();
        for len in lengths {
            let expected: Vec<Value> = (0..len)
                .map(|index| Value::from_i32(i32::try_from(index).unwrap()))
                .collect();
            let value = heap.alloc_tuple(&expected).unwrap();
            assert_eq!(heap.tuple(value), Some(expected.as_slice()));
            assert_eq!(heap.tuple_exact(value), Some(expected.as_slice()));
            assert_eq!(heap.type_of(value), TypeId::TUPLE);
            assert_eq!(heap.shape(value), ShapeId(u32::from(TypeId::TUPLE.0)));
            assert!(heap.attributes(value).is_none());
        }
    }

    #[test]
    fn a_tuple_is_one_allocation() {
        for (len, size) in [(0, 24), (1, 32), (2, 40), (3, 48), (4, 56)] {
            let (heap, _) = new_heap();
            let items = vec![Value::NONE; len];
            heap.alloc_tuple(&items).unwrap();
            assert_eq!(heap.bytes(), size, "len={len}");
        }
    }

    #[test]
    fn attributes_follow_tuples_of_every_length() {
        let (mut heap, _) = new_heap();
        let (type_id, root_shape) = (TypeId(300), ShapeId(400));
        for len in 0..=17 {
            let items: Vec<Value> = (0..len)
                .map(|index| heap.alloc_str(&index.to_string()).unwrap())
                .collect();
            let value = heap
                .alloc_tuple_subclass(&items, type_id, root_shape)
                .unwrap();
            assert_eq!(heap.type_of(value), type_id);
            assert_eq!(heap.shape(value), root_shape);
            assert_eq!(heap.tuple(value), Some(items.as_slice()));
            assert!(heap.tuple_exact(value).is_none());

            let attribute = heap.alloc_str("attr").unwrap();
            let (shape, attributes) = heap.attributes_mut(value).unwrap();
            assert!(ptr::from_ref(attributes).is_aligned());
            let mut growth = attributes.push(attribute).unwrap();
            *shape = ShapeId(401);
            for index in 1..6 {
                growth += attributes.push(Value::from_i32(index)).unwrap();
                *shape = ShapeId(401);
            }
            heap.grew(growth);

            heap.alloc_str("garbage").unwrap();
            collect(&mut heap, iter::once(value));
            assert_eq!(heap.live_objects(), len + 2);
            let stored = heap.tuple(value).unwrap();
            for (index, &item) in stored.iter().enumerate() {
                assert_eq!(heap.str(item).unwrap().as_str(), index.to_string());
            }
            let kept_attr = heap.attributes(value).unwrap().slot(0);
            assert_eq!(heap.str(kept_attr).unwrap().as_str(), "attr");
            assert_eq!(heap.attributes(value).unwrap().slot(5), Value::from_i32(5));

            collect(&mut heap, iter::empty());
            assert_eq!((heap.live_objects(), heap.bytes()), (0, 0));
        }
    }

    #[test]
    fn tuple_exact_rejects_other_kinds_and_immediates() {
        let (heap, _) = new_heap();
        let list = heap.alloc(List {
            items: vec![Value::NONE],
            is_sorting: false,
        });
        let text = heap.alloc_str("x").unwrap();
        for value in [
            Value::NONE,
            Value::from_i32(1),
            Value::float(1.0),
            list,
            text,
        ] {
            assert!(heap.tuple(value).is_none());
            assert!(heap.tuple_exact(value).is_none());
        }
    }

    #[test]
    fn a_tuple_above_4_gib_has_no_layout() {
        let max_items =
            (usize::try_from(u32::MAX).unwrap() - size_of::<Prefix>()) / size_of::<Value>();
        assert!(layout_for(max_items, false).is_some());
        assert!(layout_for(max_items + 1, false).is_none());
        assert!(layout_for(usize::MAX / size_of::<Value>(), false).is_none());
        assert!(layout_for(usize::MAX, false).is_none());
    }

    #[test]
    fn a_failed_allocation_raises_a_memory_error() {
        let (mut heap, _) = new_heap();
        let kept = heap.alloc_tuple(&[Value::TRUE]).unwrap();
        let bytes = heap.bytes();
        heap.fails_to_allocate.set(true);
        for result in [
            heap.alloc_tuple(&[Value::NONE]),
            heap.alloc_tuple_subclass(&[Value::NONE], TypeId(300), ShapeId(400)),
        ] {
            assert_eq!(result.unwrap_err().native().0, ErrorKind::MemoryError);
        }
        assert_eq!((heap.live_objects(), heap.bytes()), (1, bytes));
        heap.fails_to_allocate.set(false);
        heap.alloc_tuple(&[Value::FALSE]).unwrap();
        collect(&mut heap, iter::once(kept));
        assert_eq!((heap.live_objects(), heap.bytes()), (1, bytes));
    }
}
