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
/// runtime continue from there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TypeId(pub u32);

/// Numbers the built-in types from one list, so that each number has one name.
macro_rules! built_in_types {
    ($($(#[$doc:meta])* $id:ident = $name:literal,)+) => {
        #[allow(clippy::upper_case_acronyms, non_camel_case_types, reason = "this only counts")]
        #[repr(u32)]
        enum Number {
            $($id,)+
        }

        #[allow(clippy::as_conversions, reason = "this is how an enum becomes a number")]
        impl TypeId {
            $($(#[$doc])* pub const $id: Self = Self(Number::$id as u32);)+

            /// The Python names of the built-in types, in the order of their ids.
            pub const BUILT_IN_NAMES: &[&str] = &[$($name,)+];

            pub const BUILT_IN_COUNT: usize = Self::BUILT_IN_NAMES.len();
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

/// Says which Rust type an object has.
///
/// The first four kinds hold no values, see [`Kind::is_leaf`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Kind {
    BigInt,
    Float,
    Str,
    Bytes,
    List,
    Tuple,
    Range,
    Slice,
    Dict,
    Set,
    DictView,
    Iterator,
    Cell,
    Function,
    NativeFunction,
    BoundMethod,
    Type,
    Instance,
    Property,
    ClassMethod,
    StaticMethod,
    Super,
    MappingProxy,
    /// Tests use it to watch and disturb the collector.
    #[cfg(test)]
    Probe,
}

impl Kind {
    /// Whether the data of such an object holds no values.
    const fn is_leaf(self) -> bool {
        matches!(self, Self::BigInt | Self::Float | Self::Str | Self::Bytes)
    }
}

/// Evaluates `$body` with `$Data` as the Rust type that belongs to a kind.
///
/// Strings have no such type, because their size varies.
macro_rules! match_kind {
    ($kind:expr, Str => $text:expr, $data:ident => $body:expr $(,)?) => {
        match_kind!(@types $kind, $text, $data, $body,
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
        )
    };
    (@types $kind:expr, $text:expr, $data:ident, $body:expr, $($name:ident: $type:ty,)+) => {
        match $kind {
            Kind::Str => $text,
            $(Kind::$name => {
                type $data = $type;
                const { assert!(is_kind_of::<$data>(Kind::$name)) };
                $body
            })+
            #[cfg(test)]
            Kind::Probe => {
                type $data = tests::Probe;
                const { assert!(is_kind_of::<$data>(Kind::Probe)) };
                $body
            }
        }
    };
}

#[allow(
    clippy::as_conversions,
    reason = "a `const fn` cannot call `==` on an enum"
)]
const fn is_kind_of<T: HeapType>(kind: Kind) -> bool {
    T::KIND as u8 == kind as u8
}

/// The object has [`Attributes`] after its data.
const HAS_ATTRIBUTES: u8 = 1;

/// The start of every object.
#[repr(C)]
struct Header {
    /// The next object in the heap's list, or null.
    next: *mut Self,
    type_id: TypeId,
    /// The last collection that reached this object.
    mark: u16,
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
    let offset = match kind {
        // Most objects with attributes are plain instances, which have nothing else.
        Kind::Instance => size_of::<Object<Instance>>(),
        // SAFETY: The object is a live string.
        Kind::Str => unsafe { text::offset_of_attributes(object) },
        _ => fixed_size(kind),
    };
    // SAFETY: By rule 5 the attributes are there. `alloc_subclass` checks that they
    // follow the data directly.
    Some(unsafe { object.byte_add(offset).cast() })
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
    /// The number of the last collection. An object is marked if it has this number, so
    /// old marks need no clearing.
    collection: u16,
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
            collection: 0,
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
            header: self.new_header(type_id, T::KIND, 0),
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
                header: self.new_header(type_id, T::KIND, HAS_ATTRIBUTES),
                data: object,
            },
            attributes: Attributes::new(root_shape),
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

    const fn new_header(&self, type_id: TypeId, kind: Kind, flags: u8) -> Header {
        Header {
            next: self.first.get(),
            type_id,
            mark: self.collection,
            kind,
            flags,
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

    /// Returns the attributes of an instance of a class. Other objects have none.
    #[inline]
    pub fn attributes(&self, value: Value) -> Option<&Attributes> {
        let object = value.as_heap_pointer()?.cast::<Header>();
        // SAFETY: The object is live by rule 2. By rule 4 it stays alive while the
        // result borrows the heap.
        unsafe { attributes_of(object).map(|attributes| &*attributes) }
    }

    /// Like [`Heap::attributes`]. Call [`Heap::grew`] after adding some.
    #[inline]
    pub fn attributes_mut(&mut self, value: Value) -> Option<&mut Attributes> {
        let object = value.as_heap_pointer()?.cast::<Header>();
        // SAFETY: As in `attributes`. By rule 4 there is no other reference to the object.
        unsafe { attributes_of(object).map(|attributes| &mut *attributes) }
    }

    /// Returns the shape of any value. Values with the same shape have the same type
    /// and the same attribute at each position.
    ///
    /// [`ShapeId::IN_TABLE`] is the exception. It says nothing about a value.
    #[inline]
    pub fn shape(&self, value: Value) -> ShapeId {
        self.attributes(value).map_or_else(
            || ShapeId::of_type(self.type_of(value)),
            |attributes| attributes.shape,
        )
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
        match value {
            Value::NONE => TypeId::NONE,
            Value::FALSE | Value::TRUE => TypeId::BOOL,
            Value::ELLIPSIS => TypeId::ELLIPSIS,
            Value::NOT_IMPLEMENTED => TypeId::NOT_IMPLEMENTED,
            Value::UNSET => TypeId::UNSET,
            _ => TypeId::FLOAT,
        }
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
            // A panic ended the last collection, so some objects have an older mark. After
            // many panics, one of them could equal the next number.
            self.reset_marks();
        }
        self.is_collecting = true;
        // Now every object has the number of the last collection, and none has the next.
        self.collection = self.collection.wrapping_add(1);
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
                (*object).mark = self.collection;
                object = (*object).next;
            }
        }
    }

    /// Marks every object that `roots` reach and returns their size in bytes.
    fn mark(&self, roots: impl Iterator<Item = Value>) -> usize {
        let mut marker = Marker {
            collection: self.collection,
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
        loop {
            // SAFETY: `link` is `self.first` or the `next` field of an object
            // that stays in the list, so it is valid.
            let object = unsafe { *link };
            if object.is_null() {
                break;
            }
            // SAFETY: The object is in the list, so it is live by rule 1.
            if unsafe { (*object).mark } == self.collection {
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

/// The state of a collection while it marks objects.
struct Marker {
    collection: u16,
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
        if header.mark == self.collection {
            return;
        }
        header.mark = self.collection;
        if header.kind.is_leaf() && header.flags & HAS_ATTRIBUTES == 0 {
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

#[cfg(test)]
mod tests {
    use std::iter;
    use std::panic::{self, AssertUnwindSafe};
    use std::sync::atomic::AtomicUsize;
    use std::thread;

    use super::*;

    /// Refers to one other object, counts how often an object is dropped, and can panic.
    pub struct Probe {
        next: Value,
        drops: Arc<AtomicUsize>,
        fault: Fault,
    }

    enum Fault {
        None,
        /// The first call of `trace` panics. The flag says whether that has happened.
        FirstTrace(Cell<bool>),
        Drop,
    }

    impl Probe {
        fn new(next: Value, drops: &Arc<AtomicUsize>) -> Self {
            Self::with_fault(next, drops, Fault::None)
        }

        fn with_fault(next: Value, drops: &Arc<AtomicUsize>, fault: Fault) -> Self {
            Self {
                next,
                drops: Arc::clone(drops),
                fault,
            }
        }
    }

    impl Drop for Probe {
        fn drop(&mut self) {
            self.drops.fetch_add(1, Ordering::Relaxed);
            assert!(!matches!(self.fault, Fault::Drop), "expected by a test");
        }
    }

    // SAFETY: `next` is the only value in a probe. After a panic, a collection frees nothing.
    unsafe impl Trace for Probe {
        fn trace(&self, visit: &mut dyn FnMut(Value)) {
            if let Fault::FirstTrace(has_panicked) = &self.fault {
                assert!(has_panicked.replace(true), "expected by a test");
            }
            visit(self.next);
        }

        fn owned_bytes(&self) -> usize {
            0
        }
    }

    // SAFETY: `match_kind!` names this type for its kind.
    unsafe impl HeapType for Probe {
        const KIND: Kind = Kind::Probe;
        const TYPE: TypeId = TypeId(200);
    }

    /// The type and the root shape of a class.
    const CLASS: (TypeId, ShapeId) = (TypeId(300), ShapeId(400));

    pub fn new_heap() -> (Heap, Arc<Interrupt>) {
        let interrupt = Arc::new(Interrupt::new());
        (Heap::new(Arc::clone(&interrupt)), interrupt)
    }

    pub fn collect(heap: &mut Heap, roots: impl Iterator<Item = Value>) {
        // SAFETY: Each test only uses values that its roots reach. Miri reports a test
        // that breaks this.
        unsafe { heap.collect(roots) };
    }

    /// Adds up the size of every object in the list.
    fn measured_bytes(heap: &Heap) -> usize {
        let mut bytes = 0;
        let mut object = heap.first.get();
        while !object.is_null() {
            // SAFETY: The object is live by rule 1, and no reference to it exists.
            unsafe {
                bytes += size_of_object(object);
                object = (*object).next;
            }
        }
        bytes
    }

    fn text(heap: &Heap, value: Value) -> &str {
        heap.str(value).unwrap().as_str()
    }

    fn list(heap: &Heap, items: Vec<Value>) -> Value {
        heap.alloc(List {
            items,
            is_sorting: false,
        })
    }

    fn buffer(bytes: usize) -> Bytes {
        Bytes {
            data: vec![0; bytes].into_boxed_slice(),
        }
    }

    #[test]
    fn objects_have_their_planned_size() {
        assert_eq!(size_of::<Header>(), 16);
        assert_eq!(size_of::<Attributes>(), 48);
        assert_eq!(size_of::<ObjectWithAttributes<Instance>>(), 64);
        let sizes = [
            (Kind::BigInt, 48),
            (Kind::Float, 24),
            (Kind::Bytes, 32),
            (Kind::List, 48),
            (Kind::Tuple, 32),
            (Kind::Range, 48),
            (Kind::Slice, 40),
            (Kind::Dict, 80),
            (Kind::Set, 80),
            (Kind::DictView, 32),
            (Kind::Iterator, 48),
            (Kind::Cell, 24),
            (Kind::Function, 64),
            (Kind::NativeFunction, 32),
            (Kind::BoundMethod, 32),
            (Kind::Type, 24),
            (Kind::Instance, 16),
            (Kind::Property, 48),
            (Kind::ClassMethod, 24),
            (Kind::StaticMethod, 24),
            (Kind::Super, 32),
            (Kind::MappingProxy, 24),
        ];
        for (kind, size) in sizes {
            assert_eq!(fixed_size(kind), size, "{kind:?}");
        }
    }

    #[test]
    fn get_finds_only_its_own_kind() {
        let (mut heap, _) = new_heap();
        let int = heap.alloc(BigInt::from(7));
        let items = list(&heap, vec![int]);
        let string = heap.alloc_str("7").unwrap();
        assert_eq!(heap.get::<BigInt>(int), Some(&BigInt::from(7)));
        assert_eq!(heap.get::<List>(items).unwrap().items, [int]);
        for other in [items, string] {
            assert!(heap.get::<BigInt>(other).is_none());
            assert!(heap.get_mut::<BigInt>(other).is_none());
        }
        for other in [int, string] {
            assert!(heap.get::<List>(other).is_none());
            assert!(heap.get_mut::<List>(other).is_none());
        }
        for other in [int, items] {
            assert!(heap.str(other).is_none());
        }
        // Both hold one `Value`.
        let method = heap.alloc(ClassMethod { function: int });
        assert!(heap.get::<StaticMethod>(method).is_none());
        assert!(heap.get::<CellObject>(method).is_none());
    }

    const OTHER_VALUES: [(Value, TypeId); 11] = [
        (Value::UNSET, TypeId::UNSET),
        (Value::NONE, TypeId::NONE),
        (Value::FALSE, TypeId::BOOL),
        (Value::TRUE, TypeId::BOOL),
        (Value::ELLIPSIS, TypeId::ELLIPSIS),
        (Value::NOT_IMPLEMENTED, TypeId::NOT_IMPLEMENTED),
        (Value::from_i32(-5), TypeId::INT),
        (Value::from_i32(8), TypeId::INT),
        (Value::float(0.0), TypeId::FLOAT),
        (Value::float(f64::NEG_INFINITY), TypeId::FLOAT),
        (Value::float(f64::NAN), TypeId::FLOAT),
    ];

    #[test]
    fn values_outside_the_heap_are_no_objects() {
        let (mut heap, _) = new_heap();
        for (value, type_id) in OTHER_VALUES {
            assert_eq!(heap.type_of(value), type_id);
            assert_eq!(heap.shape(value), ShapeId(type_id.0));
            assert!(heap.str(value).is_none());
            assert!(heap.get::<BigInt>(value).is_none());
            assert!(heap.get_mut::<Float>(value).is_none());
            assert!(heap.attributes(value).is_none());
            assert!(heap.attributes_mut(value).is_none());
        }
    }

    #[test]
    fn get_mut_changes_the_object() {
        let (mut heap, _) = new_heap();
        let items = list(&heap, vec![]);
        for number in 0..100 {
            let list = heap.get_mut::<List>(items).unwrap();
            list.items.push(Value::from_i32(number));
        }
        assert_eq!(heap.get::<List>(items).unwrap().items.len(), 100);
        assert_eq!(
            heap.get::<List>(items).unwrap().items[99],
            Value::from_i32(99)
        );
    }

    type Create = fn(&Heap, &mut dyn FnMut() -> Value, Option<(TypeId, ShapeId)>) -> Value;

    #[allow(
        clippy::too_many_lines,
        reason = "one list of all types is easy to check"
    )]
    /// Creates one object of every kind and of every state of an iterator. `new` creates
    /// the values inside, which are all different.
    fn all_objects() -> Vec<(Kind, Create)> {
        fn add<T: HeapType>(heap: &Heap, object: T, class: Option<(TypeId, ShapeId)>) -> Value {
            match class {
                Some((type_id, shape)) => heap.alloc_subclass(object, type_id, shape),
                None => heap.alloc(object),
            }
        }
        macro_rules! objects {
            ($($kind:ident: |$new:ident| $object:expr,)+) => {
                vec![$((Kind::$kind, |heap, $new, class| {
                    let _ = &$new;
                    add(heap, $object, class)
                })),+]
            };
        }
        macro_rules! iterators {
            ($(|$new:ident| $state:expr,)+) => {
                objects![$(Iterator: |$new| IteratorObject { state: $state },)+]
            };
        }

        let mut objects: Vec<(Kind, Create)> = objects![
            BigInt: |new| BigInt::from(u128::MAX),
            Float: |new| Float { value: 1.5 },
            Bytes: |new| buffer(5),
            List: |new| List { items: vec![new(), new(), new()], is_sorting: false },
            Tuple: |new| Tuple { items: Box::new([new(), new()]) },
            Range: |new| Range { start: new(), stop: new(), step: new(), length: new() },
            Slice: |new| Slice { start: new(), stop: new(), step: new() },
            Dict: |new| {
                // Enough entries for a table with positions, and one gap.
                let mut table = crate::table::Table::new();
                for hash in 0..12 {
                    table.insert_new(hash, new(), new()).unwrap();
                }
                table.insert_new(12, Value::NONE, Value::NONE).unwrap();
                table.insert_new(13, new(), new()).unwrap();
                table.remove(12);
                Dict { table }
            },
            Set: |new| {
                let mut table = crate::table::Table::new();
                for hash in 0..3 {
                    table.insert_new(hash, new(), ()).unwrap();
                }
                Set { table }
            },
            DictView: |new| DictView { dict: new(), part: DictPart::Items },
            Cell: |new| CellObject { value: new() },
            Function: |new| Function {
                code: crate::interpreter::CodeId::for_tests(),
                defaults: new(),
                keyword_defaults: new(),
                closure: Box::new([new(), new()]),
                details: Some(Box::new(FunctionDetails {
                    name: new(),
                    qualified_name: new(),
                    doc: new(),
                    annotations: new(),
                    attributes: new(),
                })),
            },
            NativeFunction: |new| NativeFunction {
                function: &crate::builtins::BUILT_INS[0],
                kind: NativeKind::Method(TypeId::LIST),
            },
            BoundMethod: |new| BoundMethod { function: new(), receiver: new() },
            Type: |new| Type { id: TypeId::INT },
            Instance: |new| Instance {},
            Property: |new| Property { getter: new(), setter: new(), deleter: new(), doc: new() },
            ClassMethod: |new| ClassMethod { function: new() },
            StaticMethod: |new| StaticMethod { function: new() },
            Super: |new| Super { class: TypeId::INT, object_type: TypeId::BOOL, object: new() },
            MappingProxy: |new| MappingProxy { object: new() },
        ];
        objects.extend::<Vec<(Kind, Create)>>(iterators![
            |new| IteratorState::Done {},
            |new| IteratorState::Range {
                next: 1,
                step: 1,
                remaining: 1
            },
            |new| IteratorState::LongRange {
                next: new(),
                step: new(),
                remaining: new()
            },
            |new| IteratorState::List {
                list: new(),
                index: 0
            },
            |new| IteratorState::ListReversed {
                list: new(),
                index: 0
            },
            |new| IteratorState::Tuple {
                tuple: new(),
                index: 0
            },
            |new| IteratorState::Str {
                text: new(),
                offset: 0
            },
            |new| IteratorState::Bytes {
                bytes: new(),
                index: 0
            },
            |new| IteratorState::Dict {
                dict: new(),
                index: 0,
                size: 0,
                remaining: 0,
                part: DictPart::Keys
            },
            |new| IteratorState::DictReversed {
                dict: new(),
                index: 0,
                size: 0,
                remaining: 0,
                part: DictPart::Keys
            },
            |new| IteratorState::Set {
                set: new(),
                index: 0,
                size: 0
            },
            |new| IteratorState::Sequence {
                object: new(),
                index: 0
            },
            |new| IteratorState::SequenceReversed {
                object: new(),
                index: 0
            },
            |new| IteratorState::Callable {
                function: new(),
                sentinel: new()
            },
            |new| IteratorState::Enumerate {
                iterator: new(),
                count: new()
            },
            |new| IteratorState::Zip {
                iterators: Box::new([new(), new()]),
                is_strict: true
            },
            |new| IteratorState::Map {
                function: new(),
                iterators: Box::new([new(), new()])
            },
            |new| IteratorState::Filter {
                function: new(),
                iterator: new()
            },
        ]);
        objects
    }

    /// Every field of every object, with and without attributes, keeps its value alive.
    #[test]
    fn collections_trace_and_count_every_field() {
        for (kind, create) in all_objects() {
            for class in [None, Some(CLASS)] {
                let (mut heap, _) = new_heap();
                let mut inner = Vec::new();
                let object = create(
                    &heap,
                    &mut || {
                        let value = heap.alloc_str(&inner.len().to_string()).unwrap();
                        inner.push(value);
                        value
                    },
                    class,
                );
                let header = object.as_heap_pointer().unwrap().cast::<Header>();
                // SAFETY: The object was just created.
                let actual = unsafe { (*header).kind };
                assert_eq!(actual, kind);
                if class.is_some() {
                    for index in 0..6 {
                        let value = heap.alloc_str(&inner.len().to_string()).unwrap();
                        inner.push(value);
                        let attributes = heap.attributes_mut(object).unwrap();
                        assert!(ptr::from_ref(attributes).is_aligned());
                        let before = attributes.owned_bytes();
                        attributes.push(ShapeId(401 + index), value).unwrap();
                        let growth = attributes.owned_bytes() - before;
                        heap.grew(growth);
                    }
                }
                let bytes = heap.bytes();
                assert_eq!(bytes, measured_bytes(&heap), "{kind:?}");

                heap.alloc_str("garbage").unwrap();
                for _ in 0..2 {
                    collect(&mut heap, iter::once(object));
                    assert_eq!(heap.live_objects(), inner.len() + 1, "{kind:?}");
                    assert_eq!(heap.bytes(), bytes, "{kind:?}");
                    for (index, &value) in inner.iter().enumerate() {
                        assert_eq!(text(&heap, value), index.to_string());
                    }
                }
                collect(&mut heap, iter::empty());
                assert_eq!((heap.live_objects(), heap.bytes()), (0, 0));
            }
        }
    }

    #[test]
    fn subclasses_have_the_data_of_their_base_and_attributes() {
        fn check<T: HeapType + PartialEq + std::fmt::Debug>(create: fn() -> T) {
            let (mut heap, _) = new_heap();
            let exact = heap.alloc(create());
            let (type_id, shape) = CLASS;
            let instance = heap.alloc_subclass(create(), type_id, shape);
            assert_eq!(heap.get::<T>(exact), Some(&create()));
            assert_eq!(heap.get::<T>(instance), Some(&create()));
            assert_eq!(heap.get_mut::<T>(instance), Some(&mut create()));

            assert_eq!(heap.type_of(exact), T::TYPE);
            assert_eq!(heap.shape(exact), ShapeId(T::TYPE.0));
            assert!(heap.attributes(exact).is_none());
            assert!(heap.attributes_mut(exact).is_none());

            assert_eq!(heap.type_of(instance), type_id);
            assert_eq!(heap.shape(instance), shape);
            let attributes = heap.attributes_mut(instance).unwrap();
            for number in 0..4 {
                attributes
                    .push(ShapeId(401), Value::from_i32(number))
                    .unwrap();
            }
            attributes.shape = ShapeId(500);
            assert_eq!(heap.get::<T>(instance), Some(&create()));
            assert_eq!(heap.shape(instance), ShapeId(500));
            assert_eq!(
                heap.attributes(instance).unwrap().slot(3),
                Value::from_i32(3)
            );
        }

        check(|| BigInt::from(5));
        check(|| Float { value: -0.5 });
        check(|| buffer(3));
        check(|| List {
            items: vec![Value::NONE; 3],
            is_sorting: true,
        });
        check(|| Tuple {
            items: Box::new([Value::TRUE]),
        });
        check(|| Instance {});
    }

    #[test]
    fn a_type_without_a_shape_of_its_own_is_never_cached() {
        let (heap, _) = new_heap();
        let object = heap.alloc_with_type(Instance {}, TypeId(256));
        assert_eq!(heap.shape(object), ShapeId::IN_TABLE);
        let frozen = heap.alloc_with_type(
            Set {
                table: crate::table::Table::new(),
            },
            TypeId::FROZEN_SET,
        );
        assert_eq!(heap.shape(frozen), ShapeId(TypeId::FROZEN_SET.0));
        let ended = heap.alloc_iterator(IteratorState::Range {
            next: 0,
            step: 1,
            remaining: 0,
        });
        assert_eq!(heap.type_of(ended), TypeId::RANGE_ITERATOR);
    }

    #[test]
    fn collect_keeps_roots_and_frees_the_rest() {
        let (mut heap, _) = new_heap();
        let strings: Vec<Value> = (0..100)
            .map(|number: i32| heap.alloc_str(&number.to_string()).unwrap())
            .collect();
        assert_eq!(heap.live_objects(), 100);
        let root = strings[57];
        // The same root twice, and roots that are not on the heap.
        let others = OTHER_VALUES.into_iter().map(|(value, _)| value);
        collect(&mut heap, others.chain([root, root]));
        assert_eq!(heap.live_objects(), 1);
        assert_eq!(text(&heap, root), "57");
        // The heap still works, also for the object that survived.
        let other = heap.alloc_str("new").unwrap();
        collect(&mut heap, [other, root].into_iter());
        assert_eq!(heap.live_objects(), 2);
        assert_eq!(text(&heap, root), "57");
        assert_eq!(text(&heap, other), "new");
        collect(&mut heap, iter::empty());
        assert_eq!(heap.live_objects(), 0);
    }

    #[test]
    fn collect_follows_references_and_cycles() {
        let (mut heap, _) = new_heap();
        let drops = Arc::default();
        let first = heap.alloc(Probe::new(Value::NONE, &drops));
        let second = heap.alloc(Probe::new(first, &drops));
        heap.get_mut::<Probe>(first).unwrap().next = second;
        let itself = heap.alloc(Probe::new(Value::NONE, &drops));
        heap.get_mut::<Probe>(itself).unwrap().next = itself;

        for root in [first, second] {
            collect(&mut heap, [root, itself].into_iter());
            assert_eq!(heap.live_objects(), 3);
            assert_eq!(heap.get::<Probe>(first).unwrap().next, second);
            assert_eq!(heap.get::<Probe>(second).unwrap().next, first);
        }
        assert_eq!(drops.load(Ordering::Relaxed), 0);

        collect(&mut heap, iter::empty());
        assert_eq!(heap.live_objects(), 0);
        assert_eq!(drops.load(Ordering::Relaxed), 3);
    }

    /// Runs `test` with a Rust stack that recursion would overflow.
    fn with_small_stack(test: fn()) {
        thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(test)
            .unwrap()
            .join()
            .unwrap();
    }

    const LONG: usize = if cfg!(miri) { 2_000 } else { 200_000 };

    #[test]
    fn long_chains_do_not_use_rust_recursion() {
        with_small_stack(|| {
            let (mut heap, _) = new_heap();
            let drops = Arc::default();
            let build = |heap: &Heap| {
                (0..LONG).fold(Value::NONE, |next, _| heap.alloc(Probe::new(next, &drops)))
            };
            let last = build(&heap);
            collect(&mut heap, iter::once(last));
            assert_eq!(heap.live_objects(), LONG);
            collect(&mut heap, iter::empty());
            assert_eq!(heap.live_objects(), 0);
            assert_eq!(drops.load(Ordering::Relaxed), LONG);
            // Dropping the heap must not recurse either.
            build(&heap);
            drop(heap);
            assert_eq!(drops.load(Ordering::Relaxed), 2 * LONG);
        });
    }

    #[test]
    fn nested_lists_and_instances_do_not_use_rust_recursion() {
        with_small_stack(|| {
            let (mut heap, _) = new_heap();
            let mut outer = Value::NONE;
            for depth in 0..LONG {
                outer = if depth % 2 == 0 {
                    list(&heap, vec![outer, outer])
                } else {
                    let instance = heap.alloc_subclass(Instance {}, CLASS.0, CLASS.1);
                    let attributes = heap.attributes_mut(instance).unwrap();
                    attributes.push(ShapeId(401), outer).unwrap();
                    instance
                };
            }
            collect(&mut heap, iter::once(outer));
            assert_eq!(heap.live_objects(), LONG);
            assert_eq!(heap.bytes(), measured_bytes(&heap));
        });
    }

    /// The marks have 16 bits, so the numbers of the collections start again.
    #[test]
    fn marks_survive_more_collections_than_they_can_count() {
        let (mut heap, _) = new_heap();
        // This is where a new heap would be after that many collections.
        heap.collection = u16::MAX - 2;
        let drops = Arc::default();
        let inner = heap.alloc(Probe::new(Value::NONE, &drops));
        let outer = heap.alloc(Probe::new(inner, &drops));
        for round in 1..=6 {
            heap.alloc(Probe::new(outer, &drops));
            collect(&mut heap, iter::once(outer));
            assert_eq!(heap.live_objects(), 2);
            assert_eq!(drops.load(Ordering::Relaxed), round);
        }
        assert!(heap.collection < 10);
        assert_eq!(heap.get::<Probe>(outer).unwrap().next, inner);
    }

    #[test]
    fn passing_the_threshold_requests_a_collection() {
        let (mut heap, interrupt) = new_heap();
        let block = 4096;
        for _ in 0..MIN_THRESHOLD / (block + size_of::<Object<Bytes>>()) {
            heap.alloc(buffer(block));
            assert!(!interrupt.is_collection_requested());
        }
        heap.alloc(buffer(block));
        assert!(interrupt.is_collection_requested());
        assert!(!interrupt.is_stop_requested());

        collect(&mut heap, iter::empty());
        assert!(!interrupt.is_collection_requested());
        heap.alloc(buffer(block));
        assert!(!interrupt.is_collection_requested());
    }

    #[test]
    fn owned_memory_counts_toward_the_threshold() {
        let create: [fn(&Heap); 3] = [
            |heap| {
                heap.alloc_str(&"x".repeat(MIN_THRESHOLD)).unwrap();
            },
            |heap| {
                heap.alloc(BigInt::from(1) << (MIN_THRESHOLD * 8));
            },
            |heap| {
                list(heap, Vec::with_capacity(MIN_THRESHOLD / size_of::<Value>()));
            },
        ];
        for create in create {
            let (mut heap, interrupt) = new_heap();
            create(&heap);
            assert!(interrupt.is_collection_requested());
            collect(&mut heap, iter::empty());
            assert!(!interrupt.is_collection_requested());
        }
    }

    #[test]
    fn growth_requests_a_collection() {
        let (mut heap, interrupt) = new_heap();
        let items = list(&heap, vec![]);
        while !interrupt.is_collection_requested() {
            assert!(heap.bytes() <= MIN_THRESHOLD);
            let list = heap.get_mut::<List>(items).unwrap();
            let before = list.owned_bytes();
            let more = list.items.len() / 3 + 1;
            list.items.extend(iter::repeat_n(Value::NONE, more));
            let growth = list.owned_bytes() - before;
            heap.grew(growth);
            assert_eq!(heap.bytes(), measured_bytes(&heap));
        }
        let bytes = heap.bytes();
        assert!(bytes > MIN_THRESHOLD);
        collect(&mut heap, iter::once(items));
        assert_eq!(heap.bytes(), bytes);

        // Memory that an object gives back is counted at the next collection.
        let list = heap.get_mut::<List>(items).unwrap();
        list.items = Vec::new();
        collect(&mut heap, iter::once(items));
        assert_eq!(heap.bytes(), 48);
    }

    #[test]
    fn threshold_is_twice_the_live_size() {
        let (mut heap, interrupt) = new_heap();
        let kept = heap.alloc(buffer(3 * MIN_THRESHOLD));
        collect(&mut heap, iter::once(kept));
        assert!(!interrupt.is_collection_requested());
        // Together with `kept`, this just reaches the threshold.
        heap.alloc(buffer(3 * MIN_THRESHOLD));
        assert!(!interrupt.is_collection_requested());
        heap.alloc(buffer(0));
        assert!(interrupt.is_collection_requested());
    }

    /// Creates, grows, shrinks and frees objects in a random order.
    #[test]
    fn the_size_never_drifts() {
        let (mut heap, _) = new_heap();
        let mut roots = Vec::new();
        let mut random: u64 = 1;
        for round in 0..if cfg!(miri) { 300 } else { 20_000 } {
            random = random
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            let choice = usize::try_from(random >> 33).unwrap();
            match choice % 6 {
                0 => roots.push(list(&heap, vec![Value::NONE; choice % 7])),
                1 => roots.push(heap.alloc_str(&"é".repeat(choice % 40)).unwrap()),
                2 => roots.push(heap.alloc_subclass(Instance {}, CLASS.0, CLASS.1)),
                3 if !roots.is_empty() => {
                    roots.swap_remove(choice % roots.len());
                }
                _ if !roots.is_empty() => {
                    let root = roots[choice % roots.len()];
                    let mut growth = 0;
                    if let Some(list) = heap.get_mut::<List>(root) {
                        let before = list.owned_bytes();
                        list.items.push(root);
                        growth = list.owned_bytes() - before;
                    } else if let Some(attributes) = heap.attributes_mut(root) {
                        let before = attributes.owned_bytes();
                        attributes.push(ShapeId(401), root).unwrap();
                        growth = attributes.owned_bytes() - before;
                    }
                    heap.grew(growth);
                }
                _ => {}
            }
            assert!(round % 50 > 0 || heap.bytes() == measured_bytes(&heap));
            if round % 100 == 99 {
                collect(&mut heap, roots.iter().copied());
                assert_eq!(heap.bytes(), measured_bytes(&heap));
                assert_eq!(heap.live_objects(), roots.len());
            }
        }
    }

    #[test]
    fn dropping_the_heap_frees_everything_once() {
        let (mut heap, _) = new_heap();
        let drops = Arc::default();
        let first = heap.alloc(Probe::new(Value::NONE, &drops));
        let second = heap.alloc_subclass(Probe::new(first, &drops), CLASS.0, CLASS.1);
        heap.get_mut::<Probe>(first).unwrap().next = second;
        heap.alloc_str("text").unwrap();
        heap.alloc(BigInt::from(u128::MAX));
        drop(heap);
        assert_eq!(drops.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn a_collection_frees_objects_with_attributes_once() {
        let (mut heap, _) = new_heap();
        let drops = Arc::default();
        let kept = heap.alloc_subclass(Probe::new(Value::NONE, &drops), CLASS.0, CLASS.1);
        let freed = heap.alloc_subclass(Probe::new(kept, &drops), CLASS.0, CLASS.1);
        for object in [kept, freed] {
            for _ in 0..9 {
                let attributes = heap.attributes_mut(object).unwrap();
                attributes.push(ShapeId(401), object).unwrap();
            }
        }
        collect(&mut heap, iter::once(kept));
        assert_eq!(drops.load(Ordering::Relaxed), 1);
        collect(&mut heap, iter::once(kept));
        assert_eq!(drops.load(Ordering::Relaxed), 1);
        drop(heap);
        assert_eq!(drops.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn a_panic_while_marking_does_not_break_the_next_collection() {
        let (mut heap, _) = new_heap();
        let drops = Arc::default();
        let inner = heap.alloc(Probe::new(Value::NONE, &drops));
        let outer = heap.alloc(Probe::new(inner, &drops));
        // `outer` is already marked when the second root panics.
        let roots = [Some(outer), None].into_iter().map(Option::unwrap);
        let result = panic::catch_unwind(AssertUnwindSafe(|| collect(&mut heap, roots)));
        assert!(result.is_err());
        assert_eq!(heap.live_objects(), 2);

        collect(&mut heap, iter::once(outer));
        assert_eq!(heap.live_objects(), 2);
        assert_eq!(heap.get::<Probe>(inner).unwrap().next, Value::NONE);
    }

    #[test]
    fn a_panic_in_trace_does_not_break_the_next_collection() {
        let (mut heap, _) = new_heap();
        let drops = Arc::default();
        let inner = heap.alloc_str("inner").unwrap();
        let outer = heap.alloc(Probe::with_fault(
            inner,
            &drops,
            Fault::FirstTrace(Cell::new(false)),
        ));
        heap.alloc_str("garbage").unwrap();
        let result =
            panic::catch_unwind(AssertUnwindSafe(|| collect(&mut heap, iter::once(outer))));
        assert!(result.is_err());
        assert_eq!(heap.live_objects(), 3);

        // `outer` was already marked when it panicked. It must be traced again, even if
        // so many collections panicked that the next one has the same number.
        heap.collection = heap.collection.wrapping_sub(1);
        collect(&mut heap, iter::once(outer));
        assert_eq!(heap.live_objects(), 2);
        assert_eq!(text(&heap, inner), "inner");
    }

    #[test]
    fn a_panic_while_freeing_does_not_break_the_next_collection() {
        let (mut heap, _) = new_heap();
        let drops = Arc::default();
        let kept = heap.alloc_str("kept").unwrap();
        heap.alloc_str("freed later").unwrap();
        heap.alloc(Probe::with_fault(Value::NONE, &drops, Fault::Drop));
        let result = panic::catch_unwind(AssertUnwindSafe(|| collect(&mut heap, iter::once(kept))));
        assert!(result.is_err());
        assert_eq!(heap.live_objects(), 2);

        collect(&mut heap, iter::once(kept));
        assert_eq!(heap.live_objects(), 1);
        assert_eq!(text(&heap, kept), "kept");
        assert_eq!(drops.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn heap_moves_between_threads() {
        let (mut heap, _) = new_heap();
        let string = heap.alloc_str("text").unwrap();
        let heap = thread::spawn(move || {
            collect(&mut heap, iter::once(string));
            assert_eq!(text(&heap, string), "text");
            heap
        })
        .join()
        .unwrap();
        assert_eq!(heap.live_objects(), 1);
    }

    #[test]
    fn every_built_in_type_has_a_name() {
        let names = TypeId::BUILT_IN_NAMES;
        assert_eq!(names.len(), TypeId::BUILT_IN_COUNT);
        for (index, name) in names.iter().enumerate() {
            assert!(!names[..index].contains(name), "{name} repeats");
        }
    }

    #[test]
    fn interrupt_bits_are_independent() {
        let interrupt = Interrupt::new();
        assert!(!interrupt.is_any_requested());
        interrupt.request_stop();
        assert!(interrupt.is_any_requested());
        assert!(interrupt.is_stop_requested() && !interrupt.is_collection_requested());
        interrupt.request_collection();
        assert!(interrupt.is_stop_requested() && interrupt.is_collection_requested());
        interrupt.clear_stop();
        assert!(!interrupt.is_stop_requested() && interrupt.is_collection_requested());
        interrupt.request_stop();
        interrupt.clear_collection();
        assert!(interrupt.is_stop_requested() && !interrupt.is_collection_requested());
    }
}
