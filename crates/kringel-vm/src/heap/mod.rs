//! The objects of one engine and the garbage collector that frees them.
//!
//! The collector marks every object that the roots reach, then frees the rest.
//! It runs only when [`Heap::collect`] is called, never during an allocation.
//!
//! An object is one allocation: a [`Header`], then the data of its [`Kind`]. An
//! instance of a class has [`Attributes`] after that. So an instance of a subclass of
//! `list` has its items at the same place as a `list`.
//!
//! The safety comments in this file and in `text.rs` rely on these rules:
//!
//! 1. Every object in the list that starts at `Heap::first` was added by
//!    `Heap::add_object` and is not freed yet. Objects leave the list before they are
//!    freed.
//! 2. A heap value points to an object in the list of the heap it is used with.
//!    The rule at [`Value`] and the contracts of [`Heap::collect`] and [`Trace`] keep
//!    this true.
//! 3. A pointer to an object may access the whole object, and starts at its header.
//! 4. Objects are freed only through `&mut Heap`, so no reference from
//!    [`Heap::get`] or [`Heap::str`] exists then. For the same reason, a reference from
//!    [`Heap::get_mut`] is the only one to any object.
//! 5. The kind and the flags of an object never change, and they say what is in its
//!    memory: the data type that `match_kind!` names for the kind, or a string for
//!    [`Kind::Str`], then `Attributes` if the flags contain `HAS_ATTRIBUTES`.

#![allow(
    unsafe_code,
    reason = "the collector decides when an object ends, which Rust cannot check"
)]
#![allow(
    clippy::arithmetic_side_effects,
    reason = "the heap counts objects that exist in memory, so the counts cannot overflow"
)]
#![allow(
    dead_code,
    unused_imports,
    reason = "the built-in types and classes that use most of this come later"
)]

mod objects;
#[cfg(test)]
mod tests;
mod text;

use std::alloc::{self, Layout, handle_alloc_error};
use std::cell::Cell;
use std::mem::offset_of;
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use num_bigint::BigInt;

pub use objects::{
    Attributes, BoundMethod, Bytes, CellObject, ClassMethod, Dict, DictPart, DictView, Float,
    Function, FunctionDetails, HeapType, Instance, IteratorObject, IteratorState, List,
    MappingProxy, NativeFunction, NativeKind, Property, Range, Set, Slice, StaticMethod, Super,
    Trace, Tuple, Type,
};
pub use text::Str;

use crate::error::{ErrorKind, Raised};
use crate::types::shape::ShapeId;
use crate::value::{MIN_ALIGNMENT, Value};

/// The heap requests its first collection above this size.
///
/// Miri runs the tests that fill a heap about a thousand times slower.
const MIN_THRESHOLD: usize = if cfg!(miri) { 1 << 16 } else { 1 << 20 };

/// Identifies a Python type.
///
/// The built-in types count up from 0 without gaps. Types that are created at
/// runtime continue from there, up to 65,536 types in total.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TypeId(pub u16);

/// Numbers the built-in types from one list, so that each number has one name.
macro_rules! built_in_types {
    ($($(#[$doc:meta])* $id:ident = $name:literal,)+) => {
        #[allow(clippy::upper_case_acronyms, non_camel_case_types, reason = "this only counts")]
        #[repr(u16)]
        enum Number {
            $($id,)+
        }

        #[allow(clippy::as_conversions, reason = "this is how an enum becomes a number")]
        impl TypeId {
            $($(#[$doc])* pub const $id: Self = Self(Number::$id as u16);)+

            /// The Python names of the built-in types, in the order of their ids.
            pub const BUILT_IN_NAMES: &[&str] = &[$($name,)+];

            pub const BUILT_IN_COUNT: usize = Self::BUILT_IN_NAMES.len();

            /// Converts a type-table index into a type id.
            ///
            /// # Errors
            ///
            /// Raises `MemoryError` once 65,536 types exist.
            pub fn from_index(index: usize) -> Result<Self, Raised> {
                u16::try_from(index).map(Self).map_err(|_| memory_error())
            }
        }
    };
}

built_in_types! {
    /// The type of [`Value::UNSET`], which is not a Python value.
    UNSET = "unset",
    NONE = "NoneType",
    BOOL = "bool",
    /// Small and big integers. Python has one type for both.
    INT = "int",
    STR = "str",
    FUNCTION = "function",
    BUILT_IN_FUNCTION = "builtin_function_or_method",
    ELLIPSIS = "ellipsis",
    NOT_IMPLEMENTED = "NotImplementedType",
    OBJECT = "object",
    TYPE = "type",
    FLOAT = "float",
    BYTES = "bytes",
    LIST = "list",
    TUPLE = "tuple",
    RANGE = "range",
    SLICE = "slice",
    DICT = "dict",
    SET = "set",
    FROZEN_SET = "frozenset",
    DICT_KEYS = "dict_keys",
    DICT_VALUES = "dict_values",
    DICT_ITEMS = "dict_items",
    LIST_ITERATOR = "list_iterator",
    LIST_REVERSE_ITERATOR = "list_reverseiterator",
    TUPLE_ITERATOR = "tuple_iterator",
    RANGE_ITERATOR = "range_iterator",
    LONG_RANGE_ITERATOR = "longrange_iterator",
    /// `CPython` calls it `str_ascii_iterator` if the string is ASCII.
    STR_ITERATOR = "str_iterator",
    BYTES_ITERATOR = "bytes_iterator",
    DICT_KEY_ITERATOR = "dict_keyiterator",
    DICT_VALUE_ITERATOR = "dict_valueiterator",
    DICT_ITEM_ITERATOR = "dict_itemiterator",
    DICT_REVERSE_KEY_ITERATOR = "dict_reversekeyiterator",
    DICT_REVERSE_VALUE_ITERATOR = "dict_reversevalueiterator",
    DICT_REVERSE_ITEM_ITERATOR = "dict_reverseitemiterator",
    SET_ITERATOR = "set_iterator",
    SEQUENCE_ITERATOR = "iterator",
    CALLABLE_ITERATOR = "callable_iterator",
    REVERSED = "reversed",
    ENUMERATE = "enumerate",
    ZIP = "zip",
    MAP = "map",
    FILTER = "filter",
    CELL = "cell",
    BOUND_METHOD = "method",
    METHOD_DESCRIPTOR = "method_descriptor",
    PROPERTY = "property",
    CLASS_METHOD = "classmethod",
    STATIC_METHOD = "staticmethod",
    SUPER = "super",
    MAPPING_PROXY = "mappingproxy",
}

/// Requests to the interpreter, which another thread can make too.
///
/// The bits carry no other data, so they need no ordering between threads.
#[derive(Debug)]
pub struct Interrupt(AtomicU32);

impl Interrupt {
    const STOP: u32 = 1;
    const COLLECT: u32 = 2;

    pub const fn new() -> Self {
        Self(AtomicU32::new(0))
    }

    /// Checks all requests with one read.
    #[inline]
    pub fn is_any_requested(&self) -> bool {
        self.0.load(Ordering::Relaxed) != 0
    }

    pub fn request_stop(&self) {
        self.0.fetch_or(Self::STOP, Ordering::Relaxed);
    }

    pub fn is_stop_requested(&self) -> bool {
        self.0.load(Ordering::Relaxed) & Self::STOP != 0
    }

    pub fn clear_stop(&self) {
        self.0.fetch_and(!Self::STOP, Ordering::Relaxed);
    }

    pub fn request_collection(&self) {
        self.0.fetch_or(Self::COLLECT, Ordering::Relaxed);
    }

    pub fn is_collection_requested(&self) -> bool {
        self.0.load(Ordering::Relaxed) & Self::COLLECT != 0
    }

    pub fn clear_collection(&self) {
        self.0.fetch_and(!Self::COLLECT, Ordering::Relaxed);
    }
}

/// Lists every kind of object with its Rust type, and hands the list to another macro.
///
/// This is the only place that connects the two. `define_kinds!` and `match_kind!` both
/// use it, so they cannot disagree. A type that is not here has no kind and cannot be on
/// the heap. A kind or a type that is here twice does not compile.
///
/// Strings are missing, because their size varies. [`Str`] has functions of its own.
macro_rules! with_all_kinds {
    ($callback:ident! { $($arguments:tt)* }) => {
        $callback! {
            $($arguments)*
            BigInt: BigInt,
            Float: Float,
            Bytes: Bytes,
            List: List,
            Tuple: Tuple,
            Range: Range,
            Slice: Slice,
            Dict: Dict,
            Set: Set,
            DictView: DictView,
            Iterator: IteratorObject,
            Cell: CellObject,
            Function: Function,
            NativeFunction: NativeFunction,
            BoundMethod: BoundMethod,
            Type: Type,
            Instance: Instance,
            Property: Property,
            ClassMethod: ClassMethod,
            StaticMethod: StaticMethod,
            Super: Super,
            MappingProxy: MappingProxy,
            // Tests use it to watch and disturb the collector.
            #[cfg(test)]
            Probe: tests::Probe,
        }
    };
}

macro_rules! define_kinds {
    ($($(#[$condition:meta])? $name:ident: $type:ty,)+) => {
        /// Says which Rust type an object has.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        #[repr(u8)]
        pub enum Kind {
            Str,
            $($(#[$condition])? $name,)+
        }

        $(
            $(#[$condition])?
            // SAFETY: Each variant exists once, so no other type has this kind.
            // `match_kind!` uses the same list, so it finds this type for the kind.
            unsafe impl HasKind for $type {
                const KIND: Kind = Kind::$name;
            }
        )+
    };
}

/// Connects a Rust type with the kind in the header of its objects.
///
/// # Safety
///
/// Only `define_kinds!` may implement this. [`Heap::get`] trusts the kind of an object, so
/// a second type with the same kind leads to invalid memory access.
pub unsafe trait HasKind {
    const KIND: Kind;
}

with_all_kinds!(define_kinds! {});

impl Kind {
    /// Whether the data of such an object holds no values.
    const fn is_leaf(self) -> bool {
        matches!(self, Self::BigInt | Self::Float | Self::Str | Self::Bytes)
    }
}

/// Evaluates `$body` with `$Data` as the Rust type that belongs to a kind.
///
/// Strings have no such type, so they need an expression of their own.
macro_rules! match_kind {
    ($kind:expr, Str => $text:expr, $data:ident => $body:expr $(,)?) => {
        with_all_kinds!(match_listed_kind! { ($kind, $text, $data, $body) })
    };
}

macro_rules! match_listed_kind {
    (
        ($kind:expr, $text:expr, $data:ident, $body:expr)
        $($(#[$condition:meta])? $name:ident: $type:ty,)+
    ) => {
        match $kind {
            Kind::Str => $text,
            $(
                $(#[$condition])?
                Kind::$name => {
                    type $data = $type;
                    $body
                }
            )+
        }
    };
}

/// The object has [`Attributes`] after its data.
const HAS_ATTRIBUTES: u8 = 1;
/// Flipped on every collection. Live objects match `Heap::mark_bit`, so surviving
/// headers need no write during sweep.
const MARK_BIT: u8 = 2;

/// The start of every object.
#[repr(C)]
struct Header {
    /// The next object in the heap's list, or null.
    next: *mut Self,
    /// The shape of this object, or `ShapeId::of_type(type_id)` when it has no attributes.
    shape: ShapeId,
    type_id: TypeId,
    kind: Kind,
    flags: u8,
}

const _: () = assert!(size_of::<Header>() == 16);
// `Value` tells pointers and constants apart by this.
const _: () = assert!(align_of::<Header>() == MIN_ALIGNMENT);

// The fixed layout puts the header first, so a pointer to one is a pointer to both.
#[repr(C)]
struct Object<T> {
    header: Header,
    data: T,
}

#[repr(C)]
struct ObjectWithAttributes<T> {
    object: Object<T>,
    attributes: Attributes,
}

/// The error for every allocation that fails. `CPython` gives it no message either.
#[cold]
fn memory_error() -> Raised {
    Raised::new(ErrorKind::MemoryError, "")
}

/// Returns where the attributes of an object are, if it has some.
///
/// # Safety
///
/// The pointer must belong to a live object.
#[inline]
unsafe fn attributes_of(object: *mut Header) -> Option<*mut Attributes> {
    // SAFETY: The object is live.
    let (kind, flags) = unsafe { ((*object).kind, (*object).flags) };
    if flags & HAS_ATTRIBUTES == 0 {
        return None;
    }
    if kind == Kind::Instance {
        // Most objects with attributes are plain instances, so keep the jump table out
        // of the fast path.
        // SAFETY: By rule 5 the attributes start right after the header.
        return Some(unsafe { object.byte_add(size_of::<Object<Instance>>()).cast() });
    }
    // SAFETY: The object is live and has attributes.
    Some(unsafe { subclass_attributes_of(object, kind) })
}

/// Computes the attribute offset for subclasses of built-in types.
///
/// # Safety
///
/// The pointer must belong to a live object of `kind` that has `HAS_ATTRIBUTES`.
#[cold]
#[inline(never)]
unsafe fn subclass_attributes_of(object: *mut Header, kind: Kind) -> *mut Attributes {
    let offset = match kind {
        // SAFETY: The object is a live string.
        Kind::Str => unsafe { text::offset_of_attributes(object) },
        _ => fixed_size(kind),
    };
    // SAFETY: By rule 5 the attributes are at this offset. `alloc_subclass` checks that
    // they follow the data directly.
    unsafe { object.byte_add(offset).cast() }
}

/// The size of an object without attributes. For a string, only the part before the text.
const fn fixed_size(kind: Kind) -> usize {
    match_kind!(kind, Str => 0, Data => size_of::<Object<Data>>())
}

/// Returns the memory of an object: what `Heap` allocated, and what its data owns.
///
/// # Safety
///
/// The pointer must belong to a live object, and no `&mut` to its data may exist.
unsafe fn size_of_object(object: *mut Header) -> usize {
    // SAFETY: The object is live.
    let (kind, layout) = unsafe { ((*object).kind, layout_of(object)) };
    let owned = match_kind!(
        kind,
        Str => 0,
        // SAFETY: By rule 5 the object has data of this type.
        Data => unsafe { &(*object.cast::<Object<Data>>()).data }.owned_bytes(),
    );
    // SAFETY: The object is live, and so are its attributes.
    let attributes = unsafe { attributes_of(object).map_or(0, |at| (*at).owned_bytes()) };
    layout
        .size()
        .saturating_add(owned)
        .saturating_add(attributes)
}

/// Returns the layout that the object was allocated with.
///
/// # Safety
///
/// The pointer must belong to a live object.
unsafe fn layout_of(object: *mut Header) -> Layout {
    // SAFETY: The object is live.
    let (kind, flags) = unsafe { ((*object).kind, (*object).flags) };
    match_kind!(
        kind,
        // SAFETY: The object is a live string.
        Str => unsafe { text::layout_of(object) },
        Data => if flags & HAS_ATTRIBUTES == 0 {
            Layout::new::<Object<Data>>()
        } else {
            Layout::new::<ObjectWithAttributes<Data>>()
        },
    )
}

/// Calls `visit` with every value in an object and its attributes.
///
/// # Safety
///
/// The pointer must belong to a live object, and no `&mut` to its data may exist.
/// `visit` may change headers, but nothing else.
unsafe fn trace_object(object: *mut Header, visit: &mut dyn FnMut(Value)) {
    // The references below cover only the data, so `visit` can still mark the header.
    // SAFETY: The object is live.
    let kind = unsafe { (*object).kind };
    match_kind!(
        kind,
        Str => {},
        // SAFETY: By rule 5 the object has data of this type.
        Data => unsafe { &(*object.cast::<Object<Data>>()).data }.trace(visit),
    );
    // SAFETY: The object is live.
    if let Some(attributes) = unsafe { attributes_of(object) } {
        // SAFETY: The attributes are as live as their object.
        unsafe { &*attributes }.trace(visit);
    }
}

/// Drops an object and frees its memory.
///
/// # Safety
///
/// The pointer must belong to a live object that is not in the list of a heap any more.
/// Nothing may use the object afterwards.
unsafe fn free_object(object: *mut Header) {
    /// Frees the memory even if dropping the data panics.
    struct Memory(*mut Header, Layout);

    impl Drop for Memory {
        fn drop(&mut self) {
            // SAFETY: The pointer and the layout belong to one object, and this runs
            // once, at its end.
            unsafe { alloc::dealloc(self.0.cast(), self.1) };
        }
    }

    // SAFETY: The object is live.
    let kind = unsafe { (*object).kind };
    // SAFETY: The object is live.
    let memory = Memory(object, unsafe { layout_of(object) });
    // SAFETY: The object is live.
    if let Some(attributes) = unsafe { attributes_of(object) } {
        // SAFETY: Nothing uses the attributes afterwards.
        unsafe { ptr::drop_in_place(attributes) };
    }
    match_kind!(
        kind,
        Str => {},
        // SAFETY: By rule 5 the object has data of this type. Nothing uses it afterwards.
        Data => unsafe { ptr::drop_in_place(&raw mut (*object.cast::<Object<Data>>()).data) },
    );
    drop(memory);
}

/// Owns every object of one engine.
///
/// Creating an object needs only `&Heap`, so a new string can be made from one that is
/// already there. Rule 4 explains why this is safe.
pub struct Heap {
    /// The newest object, or null.
    first: Cell<*mut Header>,
    live_objects: Cell<usize>,
    /// The size of all objects. A collection computes it again.
    bytes: Cell<usize>,
    /// Above this size, the heap requests a collection.
    threshold: usize,
    /// The mark bit of the current collection (`0` or `MARK_BIT`). Every live object
    /// matches this outside a collection, so old marks need no clearing.
    mark_bit: u8,
    /// Stays set if a panic ends a collection.
    is_collecting: bool,
    interrupt: Arc<Interrupt>,
    #[cfg(test)]
    fails_to_allocate: Cell<bool>,
}

// SAFETY: The heap owns its objects, and `HeapType` requires them to be `Send`.
// The heap is not `Sync`, so only one thread can reach them at a time.
unsafe impl Send for Heap {}

/// Creating objects. None of this ever collects. It requests a collection when the heap
/// has grown past its threshold.
impl Heap {
    pub const fn new(interrupt: Arc<Interrupt>) -> Self {
        Self {
            first: Cell::new(ptr::null_mut()),
            live_objects: Cell::new(0),
            bytes: Cell::new(0),
            threshold: MIN_THRESHOLD,
            mark_bit: 0,
            is_collecting: false,
            interrupt,
            #[cfg(test)]
            fails_to_allocate: Cell::new(false),
        }
    }

    /// Moves `object` to the heap.
    ///
    /// Objects are small, so this ends the process if there is no memory, like
    /// [`Box::new`]. Get large buffers with `try_reserve` before.
    #[inline]
    pub fn alloc<T: HeapType>(&self, object: T) -> Value {
        self.alloc_with_type(object, T::TYPE)
    }

    /// Like [`Heap::alloc`], for one of the built-in types that share a Rust type. A
    /// `frozenset` is a [`Set`] with another type, for example.
    ///
    /// For a class, use [`Heap::alloc_subclass`].
    #[inline]
    pub fn alloc_with_type<T: HeapType>(&self, object: T, type_id: TypeId) -> Value {
        const { assert!(align_of::<Object<T>>() == MIN_ALIGNMENT) };
        let bytes = size_of::<Object<T>>().saturating_add(object.owned_bytes());
        let object = Object {
            header: self.new_header(type_id, ShapeId::of_type(type_id), T::KIND, 0),
            data: object,
        };
        self.add_box(Box::new(object), bytes)
    }

    /// Creates an instance of a class. Its attributes start empty, with the root shape of
    /// that class.
    #[inline]
    pub fn alloc_subclass<T: HeapType>(
        &self,
        object: T,
        type_id: TypeId,
        root_shape: ShapeId,
    ) -> Value {
        const {
            // `attributes_of` and `free_object` rely on this.
            assert!(align_of::<ObjectWithAttributes<T>>() == MIN_ALIGNMENT);
            assert!(offset_of!(ObjectWithAttributes<T>, attributes) == size_of::<Object<T>>());
        };
        let bytes = size_of::<ObjectWithAttributes<T>>().saturating_add(object.owned_bytes());
        let object = ObjectWithAttributes {
            object: Object {
                header: self.new_header(type_id, root_shape, T::KIND, HAS_ATTRIBUTES),
                data: object,
            },
            attributes: Attributes::new(),
        };
        self.add_box(Box::new(object), bytes)
    }

    /// Creates an iterator. The state decides about its type.
    pub fn alloc_iterator(&self, state: IteratorState) -> Value {
        let type_id = state.type_id();
        self.alloc_with_type(IteratorObject { state }, type_id)
    }

    /// `O` is an `Object` or an `ObjectWithAttributes`.
    #[inline]
    fn add_box<O>(&self, object: Box<O>, bytes: usize) -> Value {
        let object = Box::into_raw(object);
        // SAFETY: Both types start with a header. The object is complete, and the
        // pointer may access all of it.
        let value = unsafe { self.add_object(object.cast(), bytes) };
        // The address needs more than 48 bits. Current systems return one only on
        // request, so treat it like memory that cannot be used.
        value.unwrap_or_else(|| handle_alloc_error(Layout::new::<O>()))
    }

    const fn new_header(&self, type_id: TypeId, shape: ShapeId, kind: Kind, flags: u8) -> Header {
        Header {
            next: self.first.get(),
            shape,
            type_id,
            kind,
            flags: flags | self.mark_bit,
        }
    }

    /// Adds a new object to the list. Returns `None` and does nothing if a [`Value`]
    /// cannot hold its address.
    ///
    /// # Safety
    ///
    /// The object must be complete, with a header from [`Heap::new_header`] as the last
    /// thing that this heap has created, and the pointer must be allowed to access all of
    /// it. Its memory must have the layout that [`layout_of`] returns.
    #[inline]
    unsafe fn add_object(&self, object: *mut Header, bytes: usize) -> Option<Value> {
        // SAFETY: The caller promises this. The object joins the list below, before
        // anything can use the value.
        let value = unsafe { Value::from_heap_pointer(object.cast()) }?;
        self.first.set(object);
        self.live_objects.set(self.live_objects.get() + 1);
        self.grew(bytes);
        Some(value)
    }

    /// Counts memory that an object has gained since it was created.
    ///
    /// Call it after a collection has grown, with the difference between the old and the
    /// new [`Trace::owned_bytes`]. Memory that an object gives back is counted at the next
    /// collection.
    #[inline]
    pub fn grew(&self, bytes: usize) {
        let bytes = self.bytes.get().saturating_add(bytes);
        self.bytes.set(bytes);
        if bytes > self.threshold {
            self.interrupt.request_collection();
        }
    }
}

/// Using objects.
#[allow(
    clippy::unused_self,
    clippy::needless_pass_by_ref_mut,
    reason = "the borrow prevents a collection and other references, as rule 4 needs"
)]
impl Heap {
    /// Returns the object if `value` is on the heap and has this kind.
    #[inline]
    fn find(&self, value: Value, kind: Kind) -> Option<*mut Header> {
        let object = value.as_heap_pointer()?.cast::<Header>();
        // SAFETY: The object is live by rule 2.
        (unsafe { (*object).kind } == kind).then_some(object)
    }

    /// Returns the object if `value` is on the heap and has the Rust type `T`. This
    /// includes instances of subclasses.
    #[inline]
    pub fn get<T: HeapType>(&self, value: Value) -> Option<&T> {
        let object = self.find(value, T::KIND)?.cast::<Object<T>>();
        // SAFETY: The object is live by rule 2, and by rule 5 its data is a `T`. By
        // rule 4 it stays alive while the result borrows the heap.
        Some(unsafe { &(*object).data })
    }

    /// Like [`Heap::get`]. Call [`Heap::grew`] after giving the object more memory.
    #[inline]
    pub fn get_mut<T: HeapType>(&mut self, value: Value) -> Option<&mut T> {
        let object = self.find(value, T::KIND)?.cast::<Object<T>>();
        // SAFETY: As in `get`. By rule 4 there is no other reference to the object.
        Some(unsafe { &mut (*object).data })
    }

    /// Returns the attributes of an instance of a class. Other objects have none here, see
    /// [`Heap::shape`].
    #[inline]
    pub fn attributes(&self, value: Value) -> Option<&Attributes> {
        let object = value.as_heap_pointer()?.cast::<Header>();
        // SAFETY: The object is live by rule 2. By rule 4 it stays alive while the
        // result borrows the heap.
        unsafe { attributes_of(object).map(|attributes| &*attributes) }
    }

    /// Like [`Heap::attributes`], together with the header's shape. Call [`Heap::grew`]
    /// after adding memory, or use [`Heap::set_attr`] and [`Heap::remove_attr`].
    #[inline]
    pub fn attributes_mut(&mut self, value: Value) -> Option<(&mut ShapeId, &mut Attributes)> {
        let object = value.as_heap_pointer()?.cast::<Header>();
        // SAFETY: The object is live by rule 2. By rule 4 there is no other reference to
        // it, and `Header::shape` (bytes 8..12) is disjoint from `Attributes` (offset >= 16).
        let attributes = unsafe { attributes_of(object)? };
        // SAFETY: As above.
        Some(unsafe { (&mut (*object).shape, &mut *attributes) })
    }

    /// Reads an attribute of an instance by name.
    #[inline]
    pub fn get_attr(
        &self,
        value: Value,
        shapes: &crate::types::shape::Shapes,
        name: crate::types::shape::Symbol,
    ) -> Option<Value> {
        let object = value.as_heap_pointer()?.cast::<Header>();
        // SAFETY: The object is live by rule 2.
        let shape = unsafe { (*object).shape };
        // SAFETY: The object is live by rule 2.
        let attributes = unsafe { attributes_of(object)? };
        // SAFETY: By rule 4 the attributes stay alive while the heap is borrowed.
        unsafe { &*attributes }.get(shape, shapes, name)
    }

    /// Sets an attribute of an instance by name, updating its shape and heap accounting.
    /// Returns `Ok(false)` if `value` has no attributes.
    ///
    /// # Errors
    ///
    /// Raises `MemoryError` and changes nothing if there is not enough memory.
    pub fn set_attr(
        &mut self,
        value: Value,
        shapes: &mut crate::types::shape::Shapes,
        name: crate::types::shape::Symbol,
        new_value: Value,
    ) -> Result<bool, Raised> {
        let Some((shape, attributes)) = self.attributes_mut(value) else {
            return Ok(false);
        };
        let growth = attributes.set(shape, shapes, name, new_value)?;
        if growth > 0 {
            self.grew(growth);
        }
        Ok(true)
    }

    /// Removes an attribute of an instance by name, updating its shape and heap accounting.
    ///
    /// # Errors
    ///
    /// Raises `MemoryError` and changes nothing if falling back to a table runs out of
    /// memory.
    pub fn remove_attr(
        &mut self,
        value: Value,
        shapes: &mut crate::types::shape::Shapes,
        name: crate::types::shape::Symbol,
    ) -> Result<Option<Value>, Raised> {
        let Some((shape, attributes)) = self.attributes_mut(value) else {
            return Ok(None);
        };
        let (removed, growth) = attributes.remove(shape, shapes, name)?;
        if growth > 0 {
            self.grew(growth);
        }
        Ok(removed)
    }

    /// Returns the shape of any value. Values with the same shape have the same type and
    /// the same attribute at each position.
    ///
    /// A cache must know the exceptions:
    ///
    /// - [`ShapeId::IN_TABLE`] says nothing about a value.
    /// - A class ([`Type`]) keeps its attributes in the table of types.
    /// - A [`Function`] keeps those that a program has set in
    ///   [`FunctionDetails::attributes`].
    /// - The attributes of a [`Super`] come from its object and its classes.
    ///
    /// For the last three, the shape only tells the type of the value itself.
    #[inline]
    pub fn shape(&self, value: Value) -> ShapeId {
        if let Some(object) = value.as_heap_pointer() {
            // SAFETY: The object is live by rule 2.
            return unsafe { (*object.cast::<Header>()).shape };
        }
        ShapeId::of_type(immediate_type_of(value))
    }

    /// The Python type of any value.
    #[inline]
    pub fn type_of(&self, value: Value) -> TypeId {
        if value.as_small_int().is_some() {
            return TypeId::INT;
        }
        if let Some(object) = value.as_heap_pointer() {
            // SAFETY: The object is live by rule 2.
            return unsafe { (*object.cast::<Header>()).type_id };
        }
        immediate_non_int_type_of(value)
    }

    pub const fn live_objects(&self) -> usize {
        self.live_objects.get()
    }

    #[cfg(test)]
    pub const fn bytes(&self) -> usize {
        self.bytes.get()
    }
}

/// Collecting.
#[allow(
    clippy::needless_pass_by_ref_mut,
    reason = "nobody else may have a reference to an object, as rule 4 needs"
)]
impl Heap {
    /// Frees every object that `roots` do not reach, and clears the request for
    /// a collection.
    ///
    /// # Safety
    ///
    /// - Every heap value in `roots` must come from this heap, and no earlier
    ///   collection may have freed its object.
    /// - Every heap value that is used after this call must be reachable from
    ///   `roots`: it is a root itself, or an object that is reachable holds it.
    pub unsafe fn collect(&mut self, roots: impl Iterator<Item = Value>) {
        self.interrupt.clear_collection();
        if self.is_collecting {
            // A panic ended the last collection, so objects can have mixed mark bits.
            self.reset_marks();
        }
        self.is_collecting = true;
        // Now every object has the old mark bit, and none has the flipped one.
        self.mark_bit ^= MARK_BIT;
        let bytes = self.mark(roots);
        self.bytes.set(bytes);
        self.threshold = bytes.saturating_mul(2).max(MIN_THRESHOLD);
        self.free_unmarked();
        self.is_collecting = false;
    }

    #[cold]
    fn reset_marks(&mut self) {
        let mut object = self.first.get();
        while !object.is_null() {
            // SAFETY: The object is in the list, so it is live by rule 1.
            unsafe {
                (*object).flags = ((*object).flags & !MARK_BIT) | self.mark_bit;
                object = (*object).next;
            }
        }
    }

    /// Marks every object that `roots` reach and returns their size in bytes.
    fn mark(&self, roots: impl Iterator<Item = Value>) -> usize {
        let mut marker = Marker {
            mark_bit: self.mark_bit,
            pending: Vec::new(),
            bytes: 0,
        };
        for root in roots {
            marker.mark(root);
            while let Some(object) = marker.pending.pop() {
                // SAFETY: Pending objects are live by rule 2, because marking frees
                // nothing. `&mut Heap` in `collect` rules out other references, and
                // `Marker::mark` changes only headers.
                unsafe {
                    trace_object(object, &mut |value| marker.mark(value));
                    marker.count(object);
                }
            }
        }
        marker.bytes
    }

    fn free_unmarked(&mut self) {
        // The place that holds the pointer to the current object.
        let mut link: *mut *mut Header = self.first.as_ptr();
        let mark_bit = self.mark_bit;
        loop {
            // SAFETY: `link` is `self.first` or the `next` field of an object
            // that stays in the list, so it is valid.
            let object = unsafe { *link };
            if object.is_null() {
                break;
            }
            // SAFETY: The object is in the list, so it is live by rule 1.
            if unsafe { (*object).flags } & MARK_BIT == mark_bit {
                // SAFETY: As above. This only computes an address.
                link = unsafe { &raw mut (*object).next };
                continue;
            }
            // SAFETY: `link` and the object are valid as above. This removes the
            // object from the list first, which keeps rule 1 if its drop panics.
            unsafe { *link = (*object).next };
            self.live_objects.set(self.live_objects.get() - 1);
            // SAFETY: The object is live and no longer in the list. No root
            // reaches it, so by the contract of `collect` nothing uses it again.
            unsafe { free_object(object) };
        }
    }
}

/// The type of a value that is not on the heap.
#[inline]
fn immediate_type_of(value: Value) -> TypeId {
    if value.as_small_int().is_some() {
        return TypeId::INT;
    }
    immediate_non_int_type_of(value)
}

/// The type of a constant or a float. Packing the six constant types into one 64-bit
/// immediate avoids branches and a data-section lookup.
#[inline]
#[allow(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "constant type ids are below 256 and packed one per byte"
)]
fn immediate_non_int_type_of(value: Value) -> TypeId {
    const PACKED: u64 = (TypeId::UNSET.0 as u64)
        | ((TypeId::NONE.0 as u64) << 8)
        | ((TypeId::BOOL.0 as u64) << 16)
        | ((TypeId::BOOL.0 as u64) << 24)
        | ((TypeId::ELLIPSIS.0 as u64) << 32)
        | ((TypeId::NOT_IMPLEMENTED.0 as u64) << 40);
    let addr = value.raw_addr();
    if addr < 6 {
        TypeId(((PACKED >> (addr * 8)) & 0xFF) as u16)
    } else {
        TypeId::FLOAT
    }
}

/// The state of a collection while it marks objects.
struct Marker {
    mark_bit: u8,
    /// Objects that are marked, but whose own values are not. A list instead of
    /// recursion keeps long chains from overflowing the Rust stack.
    pending: Vec<*mut Header>,
    /// The size of all objects that are marked and not pending.
    bytes: usize,
}

impl Marker {
    /// Marks the object behind `value`, unless it is marked already or `value` is not on
    /// the heap.
    fn mark(&mut self, value: Value) {
        let Some(object) = value.as_heap_pointer() else {
            return;
        };
        let object = object.cast::<Header>();
        // SAFETY: The object is live by rule 2. A reference to its data can exist
        // here, but none to its header.
        let header = unsafe { &mut *object };
        let flags = header.flags;
        if flags & MARK_BIT == self.mark_bit {
            return;
        }
        header.flags = flags ^ MARK_BIT;
        if header.kind.is_leaf() && flags & HAS_ATTRIBUTES == 0 {
            // A list of many strings would make `pending` long for no reason.
            // SAFETY: The object is live, and marking creates no `&mut` to data.
            unsafe { self.count(object) };
        } else {
            self.pending.push(object);
        }
    }

    /// # Safety
    ///
    /// The pointer must belong to a live object, and no `&mut` to its data may exist.
    unsafe fn count(&mut self, object: *mut Header) {
        // SAFETY: The caller promises the same.
        self.bytes = self.bytes.saturating_add(unsafe { size_of_object(object) });
    }
}

impl Drop for Heap {
    fn drop(&mut self) {
        while !self.first.get().is_null() {
            let object = self.first.get();
            // SAFETY: The object is live by rule 1. It leaves the list here.
            self.first.set(unsafe { (*object).next });
            // SAFETY: The object is live and no longer in the list. Its values
            // end with the heap, so nothing uses it again.
            unsafe { free_object(object) };
        }
    }
}
