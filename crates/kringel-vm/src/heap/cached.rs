//! Direct access to the first attributes of instances, for the caches of the main loop.
//!
//! An attribute that has its place inside the object needs one load. The functions here do
//! not check what the shape of the object already says, so they are unsafe.

use std::marker::PhantomData;

use super::objects::{Attributes, INLINE, Instance};
use super::{HAS_ATTRIBUTES, Header, Heap, Kind, Object};
use crate::types::shape::ShapeId;
use crate::value::Value;

/// Where the attributes of a plain instance start. Rule 5 of this folder says so.
const ATTRIBUTES: usize = size_of::<Object<Instance>>();

const _: () = assert!(ATTRIBUTES == 16);
const _: () = assert!(INLINE == 4);

/// A live object that can be read, without the checks for its type.
///
/// It borrows the heap, so no collection can happen while it exists.
#[derive(Clone, Copy)]
pub struct CachedObject<'heap> {
    object: *mut Header,
    heap: PhantomData<&'heap Heap>,
}

/// Like [`CachedObject`], but it is the only reference into the heap, so it can also change
/// the object.
pub struct CachedObjectMut<'heap> {
    object: *mut Header,
    heap: PhantomData<&'heap mut Heap>,
}

/// Returns where the attribute at a position is.
///
/// # Safety
///
/// The object must be alive, and [`Heap::has_inline_slot`] must be true for the slot and some
/// object with the same shape.
#[inline]
unsafe fn inline_slot(object: *mut Header, slot: u8) -> *mut Value {
    // SAFETY: Objects with the same shape have the same class, see `Shapes::add_root`. A class
    // has either only plain instances or none, because its layout decides, see `Vm::try_alloc_as`.
    // So this is a plain instance with attributes too. They start here, and the first field of
    // `Attributes` is an array with a value for each inline slot.
    unsafe {
        let first = object.byte_add(ATTRIBUTES).cast::<Value>();
        first.add(usize::from(slot))
    }
}

impl CachedObject<'_> {
    #[inline]
    pub fn shape(self) -> ShapeId {
        // SAFETY: The object is live by rule 2, and no collection has happened since.
        unsafe { (*self.object).shape }
    }

    /// The result is unset if nothing is there.
    ///
    /// # Safety
    ///
    /// [`Heap::has_inline_slot`] must be true for the slot and some object with this shape.
    #[inline]
    pub unsafe fn read(self, slot: u8) -> Value {
        // SAFETY: The object is alive as in `shape`. The caller guarantees the rest.
        unsafe { *inline_slot(self.object, slot) }
    }
}

impl CachedObjectMut<'_> {
    #[inline]
    pub fn shape(&self) -> ShapeId {
        // SAFETY: As in `CachedObject::shape`.
        unsafe { (*self.object).shape }
    }

    /// # Safety
    ///
    /// [`Heap::has_inline_slot`] must be true for the slot and some object with this shape,
    /// and the shape must have an attribute there.
    #[inline]
    pub unsafe fn write(self, slot: u8, value: Value) {
        // SAFETY: The object is alive as in `shape`, and nothing else refers to it. The caller
        // guarantees the rest.
        unsafe { *inline_slot(self.object, slot) = value }
    }

    /// Adds the attribute that `shape` has in addition to the shape of the object.
    ///
    /// # Safety
    ///
    /// [`Heap::has_inline_slot`] must be true for the slot and some object with this shape.
    /// The shape must have exactly `slot` attributes, and `shape` must be a child of it.
    #[inline]
    pub unsafe fn add(self, slot: u8, value: Value, shape: ShapeId) {
        // SAFETY: As in `write`. The attributes are not in a table, because the object has a
        // shape. So their number is `slot`, and the next free place is an inline one.
        unsafe {
            *inline_slot(self.object, slot) = value;
            let attributes = self.object.byte_add(ATTRIBUTES).cast::<Attributes>();
            Attributes::set_len(attributes, u32::from(slot).wrapping_add(1));
            (*self.object).shape = shape;
        }
    }
}

#[allow(
    clippy::unused_self,
    reason = "the objects belong to this heap, which keeps them alive"
)]
impl Heap {
    #[inline]
    pub fn cached_object(&self, value: Value) -> Option<CachedObject<'_>> {
        Some(CachedObject {
            object: value.as_heap_pointer()?.cast(),
            heap: PhantomData,
        })
    }

    #[inline]
    #[allow(
        clippy::needless_pass_by_ref_mut,
        reason = "the result needs the only reference"
    )]
    pub fn cached_object_mut(&mut self, value: Value) -> Option<CachedObjectMut<'_>> {
        Some(CachedObjectMut {
            object: value.as_heap_pointer()?.cast(),
            heap: PhantomData,
        })
    }

    /// Whether [`CachedObject`] can reach the attribute at a position. The answer is the same
    /// for all objects with the same shape, because they have the same class. It is `false`
    /// for objects without a shape.
    pub fn has_inline_slot(&self, value: Value, slot: usize) -> bool {
        let Some(object) = value.as_heap_pointer() else {
            return false;
        };
        let object = object.cast::<Header>();
        // SAFETY: The object is live by rule 2.
        let (kind, flags, shape) = unsafe { ((*object).kind, (*object).flags, (*object).shape) };
        kind == Kind::Instance
            && flags & HAS_ATTRIBUTES != 0
            && shape != ShapeId::IN_TABLE
            && slot < INLINE
    }
}
