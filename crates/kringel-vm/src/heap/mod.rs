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
//! 1. Every object in `Heap::plain_first` or `Heap::tracked_first` was added by
//!    `Heap::add_object` and is not freed yet. Objects leave their list before they are
//!    freed. Objects on `Heap::plain_first` live in slabs, have no attributes and need
//!    no `Drop`.
//! 2. A heap value points to an object in one of the lists of the heap it is used with.
//!    The rule at [`Value`] and the contracts of [`Heap::collect`] and [`Trace`] keep
//!    this true.
//! 3. A pointer to an object may access the whole object, and starts at its header.
//! 4. Objects are freed only through `&mut Heap`, so no reference from
//!    [`Heap::get`] or [`Heap::str`] exists then. For the same reason, a reference from
//!    [`Heap::get_mut`] is the only one to any object.
//! 5. The kind and the `HAS_ATTRIBUTES` flag of an object never change (only `MARK_BIT`
//!    flips during collections), and they say what is in its memory: the data type that
//!    `match_kind!` names for the kind, a string for [`Kind::Str`], or a tuple for
//!    [`Kind::Tuple`], then `Attributes` if the flags contain `HAS_ATTRIBUTES`.
//! 6. Every built-in [`TypeId`] is paired only with its own [`Kind`]. All allocators
//!    enforce this, so matching a built-in `type_id` guarantees the corresponding `kind`.

#![allow(
    unsafe_code,
    reason = "the collector decides when an object ends, which Rust cannot check"
)]
#![allow(
    clippy::arithmetic_side_effects,
    reason = "the heap counts objects that exist in memory, so the counts cannot overflow"
)]

mod cached;
mod code;
mod objects;
mod slab;
#[cfg(test)]
mod tests;
mod text;
mod tuple;

use std::alloc::{self, Layout};
use std::cell::Cell;
use std::collections::HashSet;
use std::mem::{self, offset_of};
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use num_bigint::BigInt;

pub use code::CodeObject;
pub use objects::{
    Attributes, BoundMethod, Bytes, CellObject, ClassMethod, CoroutineWrapper, Dict, DictPart,
    DictView, ExceptionObject, Float, Function, FunctionDetails, Generator, GeneratorState,
    GenericAlias, HeapType, HostFunction, Instance, IteratorObject, IteratorState, List,
    MappingProxy, Member, MemberDescriptor, Module, NativeFunction, NativeKind, Property, Range,
    Set, Slice, StaticMethod, Super, Trace, Traceback, Type, Union,
};
pub use text::format_small_int;
pub use text::{Str, StrWriter};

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
    ([$($(#[$doc:meta])* $id:ident = $name:literal,)+] $($exc:ident = $eid:ident : $base:ident,)+) => {
        #[allow(clippy::upper_case_acronyms, non_camel_case_types, reason = "this only counts")]
        #[repr(u16)]
        enum Number {
            $($id,)+ $($eid,)+
        }

        impl TypeId {
            $($(#[$doc])* pub const $id: Self = Self(Number::$id as u16);)+
            $(pub const $eid: Self = Self(Number::$eid as u16);)+

            /// The Python names of the built-in types, in the order of their ids.
            pub const BUILT_IN_NAMES: &[&str] = &[$($name,)+ $(stringify!($exc),)+];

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

crate::error::exceptions!(built_in_types! {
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
    MEMBER_DESCRIPTOR = "member_descriptor",
    GETSET_DESCRIPTOR = "getset_descriptor",
    /// A method that is written in Rust, with its object. `CPython` uses one type for
    /// these and for functions, so [`Vm::try_type_value`](crate::vm::Vm::try_type_value) returns
    /// the same class for both.
    BUILT_IN_METHOD = "builtin_function_or_method",
    METHOD_WRAPPER = "method-wrapper",
    TRACEBACK = "traceback",
    UNION = "UnionType",
    GENERIC_ALIAS = "GenericAlias",
    GENERATOR = "generator",
    MODULE = "module",
    COROUTINE = "coroutine",
    COROUTINE_WRAPPER = "coroutine_wrapper",
    HOST_FUNCTION = "rust_function",
    CODE = "code",
});

/// Requests to the interpreter, which another thread can make too.
///
/// The bits carry no other data, so they need no ordering between threads.
#[derive(Debug)]
pub struct Interrupt {
    flags: AtomicU32,
    pub(crate) budget: crate::budget::Budget,
}

impl Interrupt {
    const STOP: u32 = 1;
    const COLLECT: u32 = 2;

    const MEMORY: u32 = 4;

    #[cfg(any(test, kringel_tail_calls))]
    pub const fn new() -> Self {
        Self::with_memory_limit(usize::MAX)
    }

    pub(crate) const fn with_memory_limit(limit: usize) -> Self {
        Self {
            flags: AtomicU32::new(0),
            budget: crate::budget::Budget::new(limit),
        }
    }

    #[cold]
    pub(crate) fn deny_memory(&self) -> Raised {
        self.flags.fetch_or(Self::MEMORY, Ordering::Relaxed);
        Raised::Stopped
    }

    pub(crate) fn memory_denied(&self) -> bool {
        self.flags.load(Ordering::Relaxed) & Self::MEMORY != 0
    }

    pub(crate) fn take_memory_denial(&self) -> bool {
        self.memory_denied()
            && self.flags.fetch_and(!Self::MEMORY, Ordering::Relaxed) & Self::MEMORY != 0
    }

    /// Checks all requests with one read.
    #[inline]
    pub fn is_any_requested(&self) -> bool {
        self.flags.load(Ordering::Relaxed) != 0
    }

    pub fn request_stop(&self) {
        self.flags.fetch_or(Self::STOP, Ordering::Relaxed);
    }

    pub fn is_stop_requested(&self) -> bool {
        self.flags.load(Ordering::Relaxed) & (Self::STOP | Self::MEMORY) != 0
    }

    pub fn clear_stop(&self) {
        self.flags.fetch_and(!Self::STOP, Ordering::Relaxed);
    }

    pub fn request_collection(&self) {
        self.flags.fetch_or(Self::COLLECT, Ordering::Relaxed);
    }

    pub fn is_collection_requested(&self) -> bool {
        self.flags.load(Ordering::Relaxed) & Self::COLLECT != 0
    }

    pub fn clear_collection(&self) {
        self.flags.fetch_and(!Self::COLLECT, Ordering::Relaxed);
    }
}

/// Lists every kind of object with its Rust type, and hands the list to another macro.
///
/// This is the only place that connects the two. `define_kinds!` and `match_kind!` both
/// use it, so they cannot disagree. A type that is not here has no kind and cannot be on
/// the heap. A kind or a type that is here twice does not compile.
///
/// Strings and tuples are missing, because their size varies. They have modules of their
/// own (`text.rs` and `tuple.rs`).
macro_rules! with_all_kinds {
    ($callback:ident! { $($arguments:tt)* }) => {
        $callback! {
            $($arguments)*
            BigInt: BigInt,
            Float: Float,
            Bytes: Bytes,
            List: List,
            Range: Range,
            Slice: Slice,
            Dict: Dict,
            Set: Set,
            DictView: DictView,
            Iterator: IteratorObject,
            Cell: CellObject,
            Function: Function,
            Code: CodeObject,
            NativeFunction: NativeFunction,
            HostFunction: HostFunction,
            BoundMethod: BoundMethod,
            Type: Type,
            Instance: Instance,
            Property: Property,
            ClassMethod: ClassMethod,
            StaticMethod: StaticMethod,
            Super: Super,
            MappingProxy: MappingProxy,
            Member: MemberDescriptor,
            Exception: ExceptionObject,
            Traceback: Traceback,
            Generator: Generator,
            Module: Module,
            CoroutineWrapper: CoroutineWrapper,
            Union: Union,
            GenericAlias: GenericAlias,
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
            Tuple,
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

#[allow(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "BUILT_IN_COUNT is checked to fit in u16"
)]
const BUILT_IN_COUNT_U16: u16 = {
    assert!(TypeId::BUILT_IN_COUNT <= u16::MAX as usize);
    TypeId::BUILT_IN_COUNT as u16
};

/// Returns whether a `TypeId` is allowed for an object of `kind`.
///
/// User-defined classes (`id >= BUILT_IN_COUNT`) may subclass any heap kind. Built-in
/// type ids may only be paired with their own kind, which keeps exact-type lookups sound.
const fn type_matches_kind(type_id: TypeId, kind: Kind) -> bool {
    if type_id.0 >= BUILT_IN_COUNT_U16 {
        return true;
    }
    let expected = match type_id {
        TypeId::INT => Some(Kind::BigInt),
        TypeId::FLOAT => Some(Kind::Float),
        TypeId::STR => Some(Kind::Str),
        TypeId::TUPLE => Some(Kind::Tuple),
        TypeId::BYTES => Some(Kind::Bytes),
        TypeId::LIST => Some(Kind::List),
        TypeId::RANGE => Some(Kind::Range),
        TypeId::SLICE => Some(Kind::Slice),
        TypeId::DICT => Some(Kind::Dict),
        TypeId::SET | TypeId::FROZEN_SET => Some(Kind::Set),
        TypeId::DICT_KEYS | TypeId::DICT_VALUES | TypeId::DICT_ITEMS => Some(Kind::DictView),
        TypeId::LIST_ITERATOR
        | TypeId::LIST_REVERSE_ITERATOR
        | TypeId::TUPLE_ITERATOR
        | TypeId::RANGE_ITERATOR
        | TypeId::LONG_RANGE_ITERATOR
        | TypeId::STR_ITERATOR
        | TypeId::BYTES_ITERATOR
        | TypeId::DICT_KEY_ITERATOR
        | TypeId::DICT_VALUE_ITERATOR
        | TypeId::DICT_ITEM_ITERATOR
        | TypeId::DICT_REVERSE_KEY_ITERATOR
        | TypeId::DICT_REVERSE_VALUE_ITERATOR
        | TypeId::DICT_REVERSE_ITEM_ITERATOR
        | TypeId::SET_ITERATOR
        | TypeId::SEQUENCE_ITERATOR
        | TypeId::CALLABLE_ITERATOR
        | TypeId::REVERSED
        | TypeId::ENUMERATE
        | TypeId::ZIP
        | TypeId::MAP
        | TypeId::FILTER => Some(Kind::Iterator),
        TypeId::CELL => Some(Kind::Cell),
        TypeId::FUNCTION => Some(Kind::Function),
        TypeId::CODE => Some(Kind::Code),
        TypeId::HOST_FUNCTION => Some(Kind::HostFunction),
        TypeId::BUILT_IN_FUNCTION | TypeId::METHOD_DESCRIPTOR => Some(Kind::NativeFunction),
        TypeId::BOUND_METHOD | TypeId::BUILT_IN_METHOD | TypeId::METHOD_WRAPPER => {
            Some(Kind::BoundMethod)
        }
        TypeId::TYPE => Some(Kind::Type),
        TypeId::OBJECT => Some(Kind::Instance),
        TypeId::MODULE => Some(Kind::Module),
        TypeId::GENERATOR | TypeId::COROUTINE => Some(Kind::Generator),
        TypeId::COROUTINE_WRAPPER => Some(Kind::CoroutineWrapper),
        TypeId::TRACEBACK => Some(Kind::Traceback),
        TypeId::UNION => Some(Kind::Union),
        TypeId::GENERIC_ALIAS => Some(Kind::GenericAlias),
        id if ErrorKind::from_type(id).is_some() => Some(Kind::Exception),
        TypeId::PROPERTY => Some(Kind::Property),
        TypeId::CLASS_METHOD => Some(Kind::ClassMethod),
        TypeId::STATIC_METHOD => Some(Kind::StaticMethod),
        TypeId::SUPER => Some(Kind::Super),
        TypeId::MAPPING_PROXY => Some(Kind::MappingProxy),
        TypeId::MEMBER_DESCRIPTOR | TypeId::GETSET_DESCRIPTOR => Some(Kind::Member),
        _ => None,
    };
    if let Some(expected) = expected {
        return kind_eq(expected, kind);
    }
    false
}

#[cold]
#[inline(never)]
fn assert_type_matches_kind(type_id: TypeId, kind: Kind) {
    assert!(
        type_matches_kind(type_id, kind),
        "built-in type id does not match object kind"
    );
}

/// The non-link fields of [`Header`], passed to [`Heap::alloc_raw`] as one 8-byte value.
#[derive(Clone, Copy)]
#[repr(C)]
struct HeaderMeta {
    shape: ShapeId,
    type_id: TypeId,
    kind: Kind,
    flags: u8,
}

const _: () = assert!(size_of::<HeaderMeta>() == 8);

#[allow(clippy::as_conversions, reason = "enum comparison in const fn")]
const fn kind_eq(left: Kind, right: Kind) -> bool {
    left as u8 == right as u8
}

/// Evaluates `$body` with `$Data` as the Rust type that belongs to a kind.
///
/// Strings and tuples have variable size, so they need expressions of their own.
macro_rules! match_kind {
    ($kind:expr, Str => $text:expr, Tuple => $tuple:expr, $data:ident => $body:expr $(,)?) => {
        with_all_kinds!(match_listed_kind! { ($kind, $text, $tuple, $data, $body) })
    };
}

macro_rules! match_listed_kind {
    (
        ($kind:expr, $text:expr, $tuple:expr, $data:ident, $body:expr)
        $($(#[$condition:meta])? $name:ident: $type:ty,)+
    ) => {
        match $kind {
            Kind::Str => $text,
            Kind::Tuple => $tuple,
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
/// Bit offset of the 2-bit slab class tag in [`Header::flags`].
/// `0` means global allocation; `1..=3` identify the 32-, 48- and 64-byte slab classes.
const SLAB_SHIFT: u8 = 2;
const SLAB_MASK: u8 = 0b11 << SLAB_SHIFT;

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
        // SAFETY: The object is a live tuple.
        Kind::Tuple => unsafe { tuple::offset_of_attributes(object) },
        _ => fixed_size(kind),
    };
    // SAFETY: By rule 5 the attributes are at this offset. `alloc_subclass` checks that
    // they follow the data directly.
    unsafe { object.byte_add(offset).cast() }
}

/// The size of an object without attributes. Variable-size kinds return 0.
const fn fixed_size(kind: Kind) -> usize {
    match_kind!(kind, Str => 0, Tuple => 0, Data => size_of::<Object<Data>>())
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
        Tuple => 0,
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
        // SAFETY: The object is a live tuple.
        Tuple => unsafe { tuple::layout_of(object) },
        Data => if flags & HAS_ATTRIBUTES == 0 {
            Layout::new::<Object<Data>>()
        } else {
            Layout::new::<ObjectWithAttributes<Data>>()
        },
    )
}

/// Visits every value in an object and its attributes, returning its total size in bytes
/// (allocated layout plus owned memory) in one dispatch on `kind`.
///
/// # Safety
///
/// The pointer must belong to a live object, and no `&mut` to its data may exist.
/// `marker.mark` may change headers, but nothing else.
#[inline]
unsafe fn trace_and_count(object: *mut Header, marker: &mut Marker) -> usize {
    // The references below cover only the data, so `marker` can still mark headers.
    // SAFETY: The object is live.
    let (kind, flags) = unsafe { ((*object).kind, (*object).flags) };
    let visit = &mut |value| marker.mark(value);
    let (base_size, attr_offset) = match_kind!(
        kind,
        Str => {
            // SAFETY: The object is a live string.
            let offset = unsafe { text::offset_of_attributes(object) };
            (offset, offset)
        },
        Tuple => {
            // SAFETY: The object is a live tuple.
            unsafe { tuple::items(object) }.trace(visit);
            // SAFETY: The object is a live tuple.
            let offset = unsafe { tuple::offset_of_attributes(object) };
            (offset, offset)
        },
        Data => {
            // SAFETY: By rule 5 the object has data of this type.
            let data = unsafe { &(*object.cast::<Object<Data>>()).data };
            data.trace(visit);
            (
                size_of::<Object<Data>>().saturating_add(data.owned_bytes()),
                size_of::<Object<Data>>(),
            )
        },
    );
    if flags & HAS_ATTRIBUTES == 0 {
        return base_size;
    }
    // SAFETY: By rule 5, `attr_offset` is where `Attributes` sits in this allocation.
    let attributes = unsafe { &*object.byte_add(attr_offset).cast::<Attributes>() };
    attributes.trace(visit);
    base_size
        .saturating_add(size_of::<Attributes>())
        .saturating_add(attributes.owned_bytes())
}

/// Drops an object's attributes and data without freeing its memory.
///
/// # Safety
///
/// The pointer must belong to a live object that has left its heap list, and nothing may
/// use the object's attributes or data afterwards.
unsafe fn drop_object_payload(object: *mut Header) {
    // SAFETY: The object is live.
    let kind = unsafe { (*object).kind };
    // SAFETY: The object is live.
    if let Some(attributes) = unsafe { attributes_of(object) } {
        // SAFETY: Nothing uses the attributes afterwards.
        unsafe { ptr::drop_in_place(attributes) };
    }
    match_kind!(
        kind,
        Str => {},
        Tuple => {},
        // SAFETY: By rule 5 the object has data of this type. Nothing uses it afterwards.
        Data => unsafe { ptr::drop_in_place(&raw mut (*object.cast::<Object<Data>>()).data) },
    );
}

/// Drops a tracked object and returns its memory to its slab free list or the global
/// allocator.
///
/// # Safety
///
/// The pointer must belong to a live object that is not in any list of `heap` any more.
/// Nothing may use the object afterwards.
unsafe fn free_tracked_object(slabs: &slab::Slabs, object: *mut Header) {
    /// Releases the memory even if dropping the payload panics.
    struct Memory<'a> {
        slabs: &'a slab::Slabs,
        object: *mut Header,
        slab_class: Option<usize>,
        layout: Layout,
    }

    impl Drop for Memory<'_> {
        fn drop(&mut self) {
            if let Some(class) = self.slab_class {
                // SAFETY: `self.object` belongs to `class` in `self.slabs` and is no
                // longer live.
                unsafe { self.slabs.free_slot(self.object.cast(), class) };
            } else {
                // SAFETY: The pointer and layout belong to one global allocation, freed
                // once at the end of the object.
                unsafe { alloc::dealloc(self.object.cast(), self.layout) };
            }
        }
    }

    // SAFETY: The object is live.
    let slab_class = slab::class_from_flags(unsafe { (*object).flags });
    let layout = if slab_class.is_some() {
        Layout::new::<Header>()
    } else {
        // SAFETY: The object is live.
        unsafe { layout_of(object) }
    };
    let memory = Memory {
        slabs,
        object,
        slab_class,
        layout,
    };
    // SAFETY: The object has left its list and nothing uses it afterwards.
    unsafe { drop_object_payload(object) };
    drop(memory);
}

/// Owns every object of one engine.
///
/// Creating an object needs only `&Heap`, so a new string can be made from one that is
/// already there. Rule 4 explains why this is safe.
pub struct Heap {
    /// Plain (no-drop) objects allocated in slabs. Not walked in `Heap::drop`, because
    /// freeing the slabs reclaims them in bulk.
    plain_first: Cell<*mut Header>,
    /// Objects that need `Drop` (including `HAS_ATTRIBUTES`) or live outside slabs.
    tracked_first: Cell<*mut Header>,
    /// Weak references, pruned after marking and before each sweep.
    generators: Vec<Value>,
    finalizers: Vec<Value>,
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
    /// Set once `bytes` crosses `threshold`, so further allocations do not call
    /// `request_collection` again until the next collection starts.
    collection_requested: Cell<bool>,
    interrupt: Arc<Interrupt>,
    /// Slabs for objects up to 64 bytes. Dropped after `Heap::drop` finishes payload drops.
    slabs: slab::Slabs,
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
            plain_first: Cell::new(ptr::null_mut()),
            tracked_first: Cell::new(ptr::null_mut()),
            generators: Vec::new(),
            finalizers: Vec::new(),
            live_objects: Cell::new(0),
            bytes: Cell::new(0),
            threshold: MIN_THRESHOLD,
            mark_bit: 0,
            is_collecting: false,
            collection_requested: Cell::new(false),
            interrupt,
            slabs: slab::Slabs::new(),
            #[cfg(test)]
            fails_to_allocate: Cell::new(false),
        }
    }

    /// Moves `object` to the heap.
    ///
    /// An allocation failure leaves the object unlinked.
    #[inline]
    pub fn try_alloc<T: HeapType>(&self, object: T) -> Result<Value, Raised> {
        self.try_alloc_with_type(object, T::TYPE)
    }

    /// Like [`Heap::try_alloc`], for one of the built-in types that share a Rust type. A
    /// `frozenset` is a [`Set`] with another type, for example.
    ///
    /// For a class, use [`Heap::try_alloc_subclass`].
    #[inline]
    pub fn try_alloc_with_type<T: HeapType>(
        &self,
        object: T,
        type_id: TypeId,
    ) -> Result<Value, Raised> {
        const {
            assert!(align_of::<Object<T>>() == MIN_ALIGNMENT);
            assert!(size_of::<Object<T>>() > 0);
            assert!(size_of::<Object<T>>().is_multiple_of(MIN_ALIGNMENT));
            assert!(type_matches_kind(T::TYPE, T::KIND));
        };
        if type_id != T::TYPE {
            assert_type_matches_kind(type_id, T::KIND);
        }
        let object = object.for_account(&self.interrupt)?;
        let bytes = size_of::<Object<T>>().saturating_add(object.owned_bytes());
        let shape = if has_uncacheable_shape(T::KIND) {
            ShapeId::IN_TABLE
        } else {
            ShapeId::of_type(type_id)
        };
        let meta = HeaderMeta {
            shape,
            type_id,
            kind: T::KIND,
            flags: 0,
        };
        // SAFETY: `size_of::<Object<T>>()` satisfies the layout preconditions of
        // `alloc_raw`, `type_id` was validated against `T::KIND`, and `data` is
        // initialized below before returning `value`.
        let (value, memory) =
            unsafe { self.alloc_raw(size_of::<Object<T>>(), bytes, meta, mem::needs_drop::<T>()) }?;
        // SAFETY: `memory` has room for `Object<T>` and `data` is uninitialized.
        unsafe { ptr::write(&raw mut (*memory.cast::<Object<T>>()).data, object) };
        Ok(value)
    }

    /// Creates an instance of a class. Its attributes start empty, with the root shape of
    /// that class.
    #[inline]
    pub fn try_alloc_subclass<T: HeapType>(
        &self,
        object: T,
        type_id: TypeId,
        root_shape: ShapeId,
    ) -> Result<Value, Raised> {
        const {
            // `attributes_of`, `alloc_raw`, `drop_object_payload`, and `free_tracked_object`
            // rely on this.
            assert!(align_of::<ObjectWithAttributes<T>>() == MIN_ALIGNMENT);
            assert!(offset_of!(ObjectWithAttributes<T>, attributes) == size_of::<Object<T>>());
            assert!(
                size_of::<ObjectWithAttributes<T>>()
                    == size_of::<Object<T>>() + size_of::<Attributes>()
            );
            assert!(size_of::<ObjectWithAttributes<T>>().is_multiple_of(MIN_ALIGNMENT));
        };
        let object = object.for_account(&self.interrupt)?;
        let bytes = size_of::<ObjectWithAttributes<T>>().saturating_add(object.owned_bytes());
        let shape = if has_uncacheable_shape(T::KIND) {
            ShapeId::IN_TABLE
        } else {
            root_shape
        };
        let meta = HeaderMeta {
            shape,
            type_id,
            kind: T::KIND,
            flags: HAS_ATTRIBUTES,
        };
        // SAFETY: `size_of::<ObjectWithAttributes<T>>()` satisfies the layout
        // preconditions of `alloc_raw` (including room for trailing `Attributes`),
        // `alloc_raw` validates `type_id` when `HAS_ATTRIBUTES` is set, and `data` is
        // initialized below before returning. `Attributes` owns optional `Overflow`
        // storage and must always be dropped.
        let (value, memory) =
            unsafe { self.alloc_raw(size_of::<ObjectWithAttributes<T>>(), bytes, meta, true) }?;
        // SAFETY: `ObjectWithAttributes<T>` starts with `Object<T>`, and `data` is
        // uninitialized.
        unsafe { ptr::write(&raw mut (*memory.cast::<Object<T>>()).data, object) };
        Ok(value)
    }

    /// Creates an iterator. The state decides about its type.
    pub fn try_alloc_iterator(&self, state: IteratorState) -> Result<Value, Raised> {
        let type_id = state.type_id();
        self.try_alloc_with_type(IteratorObject { state }, type_id)
    }

    /// Non-generic allocation core shared by every fixed-size [`HeapType`].
    ///
    /// # Safety
    ///
    /// - `size` must be non-zero, a multiple of [`MIN_ALIGNMENT`], at most `isize::MAX`,
    ///   and at least `size_of::<Header>() + size_of::<Attributes>()` when `HAS_ATTRIBUTES`
    ///   is set in `meta.flags`.
    /// - When `HAS_ATTRIBUTES` is not set, the caller must have validated
    ///   `type_matches_kind(meta.type_id, meta.kind)` (rule 6).
    /// - The caller must initialize the object's payload before returning `value` or
    ///   triggering a collection.
    #[inline(never)]
    unsafe fn alloc_raw(
        &self,
        size: usize,
        bytes: usize,
        meta: HeaderMeta,
        needs_drop: bool,
    ) -> Result<(Value, *mut Header), Raised> {
        if meta.flags & HAS_ATTRIBUTES != 0 && meta.type_id.0 < BUILT_IN_COUNT_U16 {
            assert_type_matches_kind(meta.type_id, meta.kind);
        }
        // SAFETY: The caller guarantees `size` is a valid non-zero multiple of
        // `MIN_ALIGNMENT`.
        let layout = unsafe { Layout::from_size_align_unchecked(size, MIN_ALIGNMENT) };
        let owned = bytes.saturating_sub(size);
        self.interrupt.charge_memory(owned)?;
        let (raw, slab_flag) = self
            .alloc_buffer(layout)
            .inspect_err(|_| self.interrupt.release_memory(owned))?;
        #[allow(
            clippy::cast_ptr_alignment,
            reason = "both slab slots and global layouts align to at least MIN_ALIGNMENT"
        )]
        let memory = raw.cast::<Header>();
        // SAFETY: `memory` is freshly allocated and large enough for `Header`.
        unsafe {
            memory.write(self.new_header(
                meta.type_id,
                meta.shape,
                meta.kind,
                meta.flags | slab_flag,
            ));
        };
        if meta.flags & HAS_ATTRIBUTES != 0 {
            #[allow(
                clippy::arithmetic_side_effects,
                reason = "caller guarantees size >= size_of::<Header>() + size_of::<Attributes>()"
            )]
            let offset = size - size_of::<Attributes>();
            // SAFETY: `offset + size_of::<Attributes>() == size`, inside this allocation.
            let attributes = unsafe { raw.add(offset) };
            #[allow(
                clippy::cast_ptr_alignment,
                reason = "raw is aligned to MIN_ALIGNMENT and offset is a multiple of it"
            )]
            let attributes = attributes.cast::<Attributes>();
            // SAFETY: `attributes` points to uninitialized room for `Attributes`.
            unsafe { attributes.write(Attributes::new()) };
        }
        let is_plain_slab = slab_flag != 0 && !needs_drop;
        // SAFETY: The header (and attributes if flagged) are initialized; the caller
        // initializes the payload before returning `value` to any code that can read or
        // collect it.
        let value = unsafe { self.add_object(memory, bytes, is_plain_slab) };
        let Some(value) = value else {
            // SAFETY: `raw` came from `slabs` or `alloc` with `layout` and did not join
            // any list. Freshly initialized `Attributes` owns no heap memory.
            unsafe { self.free_unlinked(raw, layout, slab_flag) };
            self.interrupt.release_memory(owned);
            return Err(memory_error());
        };
        Ok((value, memory))
    }

    const fn new_header(&self, type_id: TypeId, shape: ShapeId, kind: Kind, flags: u8) -> Header {
        Header {
            next: ptr::null_mut(),
            shape,
            type_id,
            kind,
            flags: flags | self.mark_bit,
        }
    }

    /// Adds a new object to the appropriate intrusive list. Returns `None` and does
    /// nothing if a [`Value`] cannot hold its address.
    ///
    /// # Safety
    ///
    /// The header must come from [`Heap::new_header`], and the pointer must be allowed to
    /// access the whole object with the layout that [`layout_of`] returns (or belong to
    /// the slab class encoded in its flags). When `is_plain_slab` is true, the object
    /// must live in a slab, have no `HAS_ATTRIBUTES`, and need no `Drop`. Any remaining
    /// fields (such as fixed-size payload data written by `alloc_raw`'s caller) must be
    /// initialized before the returned [`Value`] is used or any collection or drop can
    /// observe the object.
    #[inline]
    unsafe fn add_object(
        &self,
        object: *mut Header,
        bytes: usize,
        is_plain_slab: bool,
    ) -> Option<Value> {
        // SAFETY: The caller promises this. The object joins its list below, before
        // anything can use the value.
        let value = unsafe { Value::from_heap_pointer(object.cast()) }?;
        let head = if is_plain_slab {
            &self.plain_first
        } else {
            &self.tracked_first
        };
        // SAFETY: `object` is a freshly allocated, exclusive header not in any list yet.
        unsafe { (*object).next = head.get() };
        head.set(object);
        self.live_objects.set(self.live_objects.get() + 1);
        self.grew(bytes);
        Some(value)
    }

    #[inline]
    fn slab_slot(&self, class: usize) -> Result<*mut u8, Raised> {
        self.slabs.alloc(class, &self.interrupt).ok_or_else(|| {
            if self.interrupt.memory_denied() {
                Raised::Stopped
            } else {
                memory_error()
            }
        })
    }

    /// Allocates non-zero memory for an object, serving
    /// objects up to 64 bytes from slabs when enabled. Returns `(memory, slab_flag)`.
    #[inline]
    fn alloc_buffer(&self, layout: Layout) -> Result<(*mut u8, u8), Raised> {
        #[cfg(test)]
        if self.fails_to_allocate.get() {
            return Err(memory_error());
        }
        if slab::USE_SLABS
            && let Some(class) = slab::class_index(layout.size())
        {
            let memory = self.slab_slot(class)?;
            return Ok((memory, slab::flag_for_class(class)));
        }
        self.interrupt.charge_memory(layout.size())?;
        // SAFETY: The object includes a header, so the size is not 0.
        let memory = unsafe { alloc::alloc(layout) };
        if memory.is_null() {
            self.interrupt.release_memory(layout.size());
            return Err(memory_error());
        }
        Ok((memory, 0))
    }

    /// Frees memory obtained from `alloc_buffer` or `slabs` before the object joined any
    /// heap list (for example on error, panic, or pointer encoding failure).
    ///
    /// # Safety
    ///
    /// `memory` must have been obtained from `alloc_buffer(layout)` (or the slab class
    /// encoded in `slab_flag`), must not be in any heap list, and must not be used again.
    #[inline]
    unsafe fn free_unlinked(&self, memory: *mut u8, layout: Layout, slab_flag: u8) {
        if let Some(class) = slab::class_from_flags(slab_flag) {
            // SAFETY: `memory` is an unlinked slot of `class` in `self.slabs`.
            unsafe { self.slabs.free_slot(memory, class) };
        } else {
            // SAFETY: `memory` came from `alloc::alloc(layout)` and is not linked.
            unsafe { alloc::dealloc(memory, layout) };
            self.interrupt.release_memory(layout.size());
        }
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
        if bytes > self.threshold && !self.collection_requested.get() {
            self.request_collection();
        }
    }

    #[cold]
    #[inline(never)]
    fn request_collection(&self) {
        self.collection_requested.set(true);
        self.interrupt.request_collection();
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

    /// Returns the object if `value` is on the heap with exact Python type `T::TYPE`
    /// (not a subclass). Checks only `Header::type_id`.
    #[inline]
    pub fn get_exact<T: HeapType>(&self, value: Value) -> Option<&T> {
        const {
            assert!(
                T::TYPE.0 < BUILT_IN_COUNT_U16 && type_matches_kind(T::TYPE, T::KIND),
                "exact lookup requires a built-in type id matching its kind"
            );
        }
        let object = value.as_heap_pointer()?.cast::<Header>();
        // SAFETY: The object is live by rule 2.
        if unsafe { (*object).type_id } != T::TYPE {
            return None;
        }
        // SAFETY: The const assertion guarantees `T::TYPE` is a built-in type id for
        // `T::KIND`, so by rule 6 the object's data has type `T`. By rule 4 it stays
        // alive while the result borrows the heap.
        Some(unsafe { &(*object.cast::<Object<T>>()).data })
    }

    /// Like [`Heap::get_exact`], for mutation. Call [`Heap::grew`] after growing owned
    /// memory.
    #[inline]
    pub fn get_exact_mut<T: HeapType>(&mut self, value: Value) -> Option<&mut T> {
        const {
            assert!(
                T::TYPE.0 < BUILT_IN_COUNT_U16 && type_matches_kind(T::TYPE, T::KIND),
                "exact lookup requires a built-in type id matching its kind"
            );
        }
        let object = value.as_heap_pointer()?.cast::<Header>();
        // SAFETY: The object is live by rule 2.
        if unsafe { (*object).type_id } != T::TYPE {
            return None;
        }
        // SAFETY: As in `get_exact`. By rule 4 there is no other reference to the object.
        Some(unsafe { &mut (*object.cast::<Object<T>>()).data })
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

    /// Reads a cached attribute slot if `value` has `shape`.
    ///
    /// Returns `None` on a shape miss, if `value` has no attributes, or if `slot` is
    /// unset or out of range (including when `shape` is [`ShapeId::IN_TABLE`]). Sound
    /// for any `shape` and `slot`.
    #[inline]
    pub fn get_cached_slot(&self, value: Value, shape: ShapeId, slot: usize) -> Option<Value> {
        let object = value.as_heap_pointer()?.cast::<Header>();
        // SAFETY: The object is live by rule 2.
        if unsafe { (*object).shape } != shape {
            return None;
        }
        // SAFETY: The object is live by rule 2.
        let attributes = unsafe { attributes_of(object)? };
        // SAFETY: By rule 4 the attributes stay alive while the heap is borrowed.
        let found = unsafe { &*attributes }.slot(slot);
        (found != Value::UNSET).then_some(found)
    }

    /// Writes a cached attribute slot if `value` has `shape` and `slot` is in use.
    ///
    /// Returns `false` on a shape miss, if `value` has no attributes, or if `slot` is out
    /// of range (including when `shape` is [`ShapeId::IN_TABLE`]). Sound for any `shape`
    /// and `slot`.
    #[inline]
    pub fn set_cached_slot(
        &mut self,
        value: Value,
        shape: ShapeId,
        slot: usize,
        new_value: Value,
    ) -> bool {
        let Some(object) = value.as_heap_pointer() else {
            return false;
        };
        let object = object.cast::<Header>();
        // SAFETY: The object is live by rule 2.
        if unsafe { (*object).shape } != shape {
            return false;
        }
        // SAFETY: The object is live by rule 2.
        let Some(attributes) = (unsafe { attributes_of(object) }) else {
            return false;
        };
        // SAFETY: By rule 4 there is no other reference to the object.
        unsafe { &mut *attributes }.set_slot(slot, new_value)
    }

    /// Appends an attribute for a cached shape transition (`old_shape` to `new_shape`).
    ///
    /// Updates the object's header shape and counts any overflow growth in the heap.
    /// Returns `Ok(false)` if `value` does not have `old_shape`, has no attributes, or
    /// either shape is [`ShapeId::IN_TABLE`]. Sound for any shapes.
    ///
    /// # Errors
    ///
    /// Raises `MemoryError` and changes nothing if growing overflow storage fails.
    #[inline]
    pub fn push_cached_slot(
        &mut self,
        value: Value,
        old_shape: ShapeId,
        new_shape: ShapeId,
        new_value: Value,
    ) -> Result<bool, Raised> {
        if old_shape == ShapeId::IN_TABLE || new_shape == ShapeId::IN_TABLE {
            return Ok(false);
        }
        let Some(object) = value.as_heap_pointer() else {
            return Ok(false);
        };
        let object = object.cast::<Header>();
        // SAFETY: The object is live by rule 2.
        if unsafe { (*object).shape } != old_shape {
            return Ok(false);
        }
        // SAFETY: The object is live by rule 2.
        let Some(attributes) = (unsafe { attributes_of(object) }) else {
            return Ok(false);
        };
        // SAFETY: By rule 4 there is no other reference to the object, and `attributes`
        // does not overlap `Header::shape`.
        let growth = unsafe { &mut *attributes }.push_in(&self.interrupt, new_value)?;
        // SAFETY: As above. Updated only after `push` succeeds.
        unsafe { (*object).shape = new_shape };
        if growth > 0 {
            self.grew(growth);
        }
        Ok(true)
    }

    /// Returns the shape of any value. Values with the same shape have the same type and
    /// the same attribute at each position.
    ///
    /// [`ShapeId::IN_TABLE`] says nothing about a value, so a cache must never match it.
    /// Objects with attributes outside the shape, such as a module's namespace, receive
    /// [`ShapeId::IN_TABLE`] at allocation time. See [`has_uncacheable_shape`].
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

    #[cfg(test)]
    pub const fn live_objects(&self) -> usize {
        self.live_objects.get()
    }

    #[cfg(test)]
    pub const fn bytes(&self) -> usize {
        self.bytes.get()
    }
}

/// Collecting.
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
        let mut marker = self.begin_collect();
        for root in roots {
            marker.mark(root);
        }
        // SAFETY: The caller guarantees every live value used afterwards is reachable
        // from `roots`, and `marker` has marked all of `roots`.
        unsafe { self.finish_collect(marker) };
    }

    /// Like [`Heap::collect`], but first panics if `roots` do not reach one of `needed`.
    ///
    /// # Safety
    ///
    /// As for [`Heap::collect`]. Objects in `needed` must not be freed yet.
    ///
    /// # Panics
    ///
    /// If the collection would free an object in `needed`.
    pub unsafe fn collect_and_check(
        &mut self,
        roots: impl Iterator<Item = Value>,
        needed: &[Value],
    ) {
        let mut marker = self.begin_collect();
        for root in roots {
            marker.mark(root);
        }
        // SAFETY: As in `finish_collect`, which has nothing left to trace after this.
        unsafe { marker.drain() };
        for &value in needed {
            assert!(
                marker.has_marked(value),
                "only a Rust variable holds a value that is needed after a collection"
            );
        }
        // SAFETY: As in `collect`.
        unsafe { self.finish_collect(marker) };
    }

    #[inline(never)]
    fn begin_collect(&mut self) -> Marker {
        self.collection_requested.set(false);
        self.interrupt.clear_collection();
        if self.is_collecting {
            // A panic ended the last collection, so objects can have mixed mark bits.
            self.reset_marks();
        }
        self.is_collecting = true;
        // Now every object has the old mark bit, and none has the flipped one.
        self.mark_bit ^= MARK_BIT;
        Marker {
            mark_bit: self.mark_bit,
            pending: Vec::new(),
            bytes: 0,
        }
    }

    /// Finishes tracing from `marker.pending`, updates the threshold, and frees unmarked
    /// objects.
    ///
    /// # Safety
    ///
    /// Every heap value used after this call must already be marked or reachable from
    /// `marker.pending`.
    #[inline(never)]
    unsafe fn finish_collect(&mut self, mut marker: Marker) {
        // SAFETY: Pending objects are live by rule 2, because marking frees nothing.
        // `&mut Heap` rules out other references.
        unsafe { marker.drain() };
        // Decide which owners are unreachable before tracing any of them.
        // Marking one queued cycle must not hide another owner in the cycle.
        self.queue_generators(Some(&marker));
        for &owner in &self.finalizers {
            marker.mark(owner);
        }
        // SAFETY: As above. Nothing has been swept yet.
        unsafe { marker.drain() };
        self.generators.retain(|&owner| marker.has_marked(owner));
        let bytes = marker.bytes;
        self.bytes.set(bytes);
        self.threshold = bytes.saturating_mul(2).max(MIN_THRESHOLD);
        self.free_unmarked();
        self.is_collecting = false;
    }

    pub fn try_alloc_generator(
        &mut self,
        generator: Generator,
        id: TypeId,
    ) -> Result<Value, Raised> {
        self.interrupt.reserve_storage(&mut self.generators, 1)?;
        // Every generator can enter the queue once. Collection itself
        // must never need to reserve storage to enqueue an owner.
        if self.interrupt.tracks_memory() {
            let needed = self
                .generators
                .len()
                .saturating_add(1)
                .saturating_sub(self.finalizers.len());
            self.interrupt
                .reserve_storage(&mut self.finalizers, needed)?;
        }
        let owner = self.try_alloc_with_type(generator, id)?;
        self.generators.push(owner);
        Ok(owner)
    }

    fn queue_generators(&mut self, marker: Option<&Marker>) {
        for index in 0..self.generators.len() {
            let Some(&owner) = self.generators.get(index) else {
                continue;
            };
            if marker.is_some_and(|m| m.has_marked(owner)) {
                continue;
            }
            if let Some(g) = self.get_mut::<Generator>(owner)
                && g.state == GeneratorState::Suspended
                && !g.finalized
                && (marker.is_none() || g.needs_cleanup || g.delegate_pc.is_some())
            {
                g.finalized = true;
                self.finalizers.push(owner);
            }
        }
    }

    pub fn queue_shutdown(&mut self) {
        self.queue_generators(None);
    }

    pub const fn pending_finalizers(&self) -> usize {
        self.finalizers.len()
    }

    pub fn native_delegate(&self, value: Value) -> Option<Value> {
        if self.get::<Generator>(value).is_some() {
            Some(value)
        } else {
            self.get::<CoroutineWrapper>(value)
                .map(|wrapper| wrapper.owner)
        }
    }

    /// The queue pops from the end. Let each outermost owner close its
    /// entire chain first, so that its handlers see errors from the child.
    /// Keep the children queued too. A close can fail before reaching them.
    /// No traversal is needed, even for cycles or shared delegates.
    pub fn order_finalizers(&mut self) {
        if self.finalizers.len() < 2 {
            return;
        }
        let children: HashSet<_> = self
            .finalizers
            .iter()
            .filter_map(|&owner| {
                let g = self.get::<Generator>(owner)?;
                self.native_delegate(g.delegate).map(Value::raw_addr)
            })
            .collect();
        if !children.is_empty() {
            self.finalizers
                .sort_by_key(|owner| !children.contains(&owner.raw_addr()));
        }
    }

    /// Only take owners present at the start of this round. A collection
    /// inside a close appends new owners that still need to be ordered.
    pub fn take_finalizer(&mut self, index: usize) -> Option<Value> {
        (index < self.finalizers.len()).then(|| self.finalizers.swap_remove(index))
    }

    pub fn retry_finalizer(&mut self, owner: Value) {
        self.finalizers.push(owner);
    }

    pub(crate) fn release_generator(&mut self, owner: Value) {
        if let Some(generator) = self.get_mut::<Generator>(owner) {
            let bytes = generator.owned_bytes();
            generator.release();
            self.interrupt.release_memory(bytes);
        }
    }

    pub fn abandon_generators(&mut self) {
        self.finalizers.clear();
        for index in 0..self.generators.len() {
            if let Some(&owner) = self.generators.get(index)
                && let Some(g) = self.get_mut::<Generator>(owner)
                && matches!(g.state, GeneratorState::Running | GeneratorState::Suspended)
            {
                self.release_generator(owner);
            }
        }
    }

    #[cold]
    fn reset_marks(&mut self) {
        for head in [self.plain_first.get(), self.tracked_first.get()] {
            let mut object = head;
            while !object.is_null() {
                // SAFETY: The object is in a live list, so it is live by rule 1.
                unsafe {
                    (*object).flags = ((*object).flags & !MARK_BIT) | self.mark_bit;
                    object = (*object).next;
                }
            }
        }
    }

    fn free_unmarked(&mut self) {
        let mark_bit = self.mark_bit;
        // Sweep droppable and non-slab objects first so a panicking `Drop` leaves
        // remaining plain objects intact for the next collection.
        let mut link: *mut *mut Header = self.tracked_first.as_ptr();
        loop {
            // SAFETY: `link` is `self.tracked_first` or the `next` field of an object
            // that stays in the list, so it is valid.
            let object = unsafe { *link };
            if object.is_null() {
                break;
            }
            // SAFETY: The object is in `tracked_first`, so it is live by rule 1.
            if unsafe { (*object).flags } & MARK_BIT == mark_bit {
                // SAFETY: As above. This only computes an address.
                link = unsafe { &raw mut (*object).next };
                continue;
            }
            // SAFETY: `link` and the object are valid as above. Removing the object first
            // preserves rule 1 even if its `Drop` panics.
            unsafe { *link = (*object).next };
            self.live_objects.set(self.live_objects.get() - 1);
            // SAFETY: The object is live and no longer in the list. No root reaches it,
            // so by the contract of `collect` nothing uses it again.
            let released = if self.interrupt.tracks_memory() {
                // SAFETY: The object was just unlinked and remains live until
                // free_tracked_object. Slab slots stay charged to their page.
                unsafe {
                    let bytes = size_of_object(object);
                    if slab::class_from_flags((*object).flags).is_some() {
                        bytes.saturating_sub(layout_of(object).size())
                    } else {
                        bytes
                    }
                }
            } else {
                0
            };
            // SAFETY: The object is live, unlinked and unreachable as above.
            unsafe { free_tracked_object(&self.slabs, object) };
            self.interrupt.release_memory(released);
        }
        // Sweep plain slab objects without invoking any drop logic.
        let mut link: *mut *mut Header = self.plain_first.as_ptr();
        loop {
            // SAFETY: `link` is `self.plain_first` or the `next` field of a surviving
            // object, so it is valid.
            let object = unsafe { *link };
            if object.is_null() {
                break;
            }
            // SAFETY: The object is in `plain_first`, so it is live by rule 1.
            let flags = unsafe { (*object).flags };
            if flags & MARK_BIT == mark_bit {
                // SAFETY: As above. This only computes an address.
                link = unsafe { &raw mut (*object).next };
                continue;
            }
            // SAFETY: Unlink before returning the slot to its slab free list.
            unsafe { *link = (*object).next };
            self.live_objects.set(self.live_objects.get() - 1);
            if let Some(class) = slab::class_from_flags(flags) {
                // SAFETY: Every object on `plain_first` belongs to a slab and needs no
                // `Drop`; no root reaches it.
                unsafe { self.slabs.free_slot(object.cast(), class) };
            }
        }
        if slab::USE_SLABS {
            let before = self.slabs.slab_bytes();
            // SAFETY: All remaining live objects are in `plain_first` or `tracked_first`,
            // and `&mut self` rules out any other references.
            unsafe {
                self.slabs.reclaim_empty(
                    self.plain_first.get(),
                    self.tracked_first.get(),
                    self.threshold,
                );
            }
            self.interrupt
                .release_memory(before.saturating_sub(self.slabs.slab_bytes()));
        }
    }
}

/// Whether objects of `kind` store attributes outside [`Header::shape`] and must always
/// carry [`ShapeId::IN_TABLE`].
const fn has_uncacheable_shape(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Type | Kind::Function | Kind::Super | Kind::Module
    )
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
    /// Whether an earlier call of [`Marker::mark`] or [`Marker::drain`] has reached this value.
    /// It is true for values without an object.
    fn has_marked(&self, value: Value) -> bool {
        value.as_heap_pointer().is_none_or(|object| {
            // SAFETY: The caller of `collect_and_check` passes only objects that are not freed.
            unsafe { (*object.cast::<Header>()).flags & MARK_BIT == self.mark_bit }
        })
    }

    /// Marks the object behind `value`, unless it is marked already or `value` is not on
    /// the heap.
    #[inline]
    fn mark(&mut self, value: Value) {
        if let Some(object) = value.as_heap_pointer() {
            // SAFETY: The object is live by rule 2.
            unsafe { self.mark_object(object.cast()) };
        }
    }

    /// Marks a heap object, sizing plain leaf objects immediately and queueing others.
    ///
    /// # Safety
    ///
    /// `object` must point to a live object of this heap, and no `&mut` to its data may
    /// exist.
    #[inline(never)]
    unsafe fn mark_object(&mut self, object: *mut Header) {
        // SAFETY: The object is live by rule 2. A reference to its data can exist
        // here, but none to its header.
        let header = unsafe { &mut *object };
        let flags = header.flags;
        if flags & MARK_BIT == self.mark_bit {
            return;
        }
        header.flags = flags ^ MARK_BIT;
        let kind = header.kind;
        if kind == Kind::Str && flags & HAS_ATTRIBUTES == 0 {
            // Plain strings are the most common leaf objects; size them inline without
            // pushing to `pending` or entering a kind jump table.
            // SAFETY: The object is a live plain string.
            let size = unsafe { text::plain_size(object) };
            self.bytes = self.bytes.saturating_add(size);
        } else if kind.is_leaf() && flags & HAS_ATTRIBUTES == 0 {
            // A list of many leaf objects would make `pending` long for no reason.
            // SAFETY: The object is a live leaf without attributes.
            unsafe { self.count_other_leaf(object, kind) };
        } else {
            self.push_pending(object);
        }
    }

    /// Counts a non-`Str` leaf object (`BigInt`, `Float`, or `Bytes`) without attributes.
    ///
    /// # Safety
    ///
    /// `object` must be a live leaf object of `kind` without `HAS_ATTRIBUTES`, and no
    /// `&mut` to its data may exist.
    #[cold]
    #[inline(never)]
    unsafe fn count_other_leaf(&mut self, object: *mut Header, kind: Kind) {
        let size = match kind {
            // SAFETY: By rule 5 the object holds a `BigInt`.
            Kind::BigInt => size_of::<Object<BigInt>>()
                .saturating_add(unsafe { &(*object.cast::<Object<BigInt>>()).data }.owned_bytes()),
            Kind::Float => size_of::<Object<Float>>(),
            // SAFETY: By rule 5 the object holds a `Bytes`.
            Kind::Bytes => size_of::<Object<Bytes>>()
                .saturating_add(unsafe { &(*object.cast::<Object<Bytes>>()).data }.owned_bytes()),
            _ => {
                debug_assert!(false, "unexpected leaf kind: {kind:?}");
                0
            }
        };
        self.bytes = self.bytes.saturating_add(size);
    }

    #[inline(never)]
    fn push_pending(&mut self, object: *mut Header) {
        self.pending.push(object);
    }

    /// Traces every pending object until none remain.
    ///
    /// # Safety
    ///
    /// Every pending object must be live, and no `&mut` to any object's data may exist.
    #[inline(never)]
    unsafe fn drain(&mut self) {
        let mark_bit = self.mark_bit;
        while let Some(object) = self.pending.pop() {
            // SAFETY: The caller guarantees all pending objects are live and no `&mut`
            // exists. `Marker::mark` changes only headers.
            let (kind, flags) = unsafe { ((*object).kind, (*object).flags) };
            if kind == Kind::List && flags & HAS_ATTRIBUTES == 0 {
                // Fast concrete loop for plain lists avoids a `dyn FnMut` indirect call
                // and an out-of-line `mark_object` call per plain string element.
                // SAFETY: By rule 5 this is a live plain `List`.
                let list = unsafe { &(*object.cast::<Object<List>>()).data };
                let size = size_of::<Object<List>>().saturating_add(list.owned_bytes());
                self.bytes = self.bytes.saturating_add(size);
                for &item in &list.items {
                    if let Some(child) = item.as_heap_pointer() {
                        let child = child.cast::<Header>();
                        // SAFETY: Live heap value by rule 2.
                        let child_flags = unsafe { (*child).flags };
                        if child_flags & MARK_BIT == mark_bit {
                            continue;
                        }
                        // SAFETY: Marking updates only the header flags.
                        unsafe { (*child).flags = child_flags ^ MARK_BIT };
                        // SAFETY: As above.
                        if unsafe { (*child).kind } == Kind::Str
                            && child_flags & HAS_ATTRIBUTES == 0
                        {
                            // SAFETY: Live plain string.
                            let child_size = unsafe { text::plain_size(child) };
                            self.bytes = self.bytes.saturating_add(child_size);
                        } else {
                            // SAFETY: Live non-plain-string object whose mark bit was
                            // just flipped.
                            unsafe { self.finish_marked_object(child, child_flags) };
                        }
                    }
                }
                continue;
            }
            // SAFETY: As above.
            let size = unsafe { trace_and_count(object, self) };
            self.bytes = self.bytes.saturating_add(size);
        }
    }

    /// Finishes queueing or sizing an object whose mark bit was already flipped.
    ///
    /// # Safety
    ///
    /// `object` must be a live heap object with flags `flags` (prior to flipping) and no
    /// `&mut` to its data may exist.
    #[inline(never)]
    unsafe fn finish_marked_object(&mut self, object: *mut Header, flags: u8) {
        // SAFETY: `object` is live.
        let kind = unsafe { (*object).kind };
        if kind.is_leaf() && flags & HAS_ATTRIBUTES == 0 {
            // SAFETY: `object` is a live leaf without attributes.
            unsafe { self.count_other_leaf(object, kind) };
        } else {
            self.push_pending(object);
        }
    }
}

impl Drop for Heap {
    fn drop(&mut self) {
        // Plain slab objects need no `Drop`; `self.slabs` frees their buffers in bulk
        // right after this method returns.
        self.plain_first.set(ptr::null_mut());
        while !self.tracked_first.get().is_null() {
            let object = self.tracked_first.get();
            // SAFETY: The object is live by rule 1. It leaves the list here.
            self.tracked_first.set(unsafe { (*object).next });
            // SAFETY: The object is live and no longer in the list. Its values end with
            // the heap, so nothing uses it again.
            let is_in_slab = slab::class_from_flags(unsafe { (*object).flags }).is_some();
            if is_in_slab {
                // Drop payload only; `self.slabs` deallocates the slab buffer below.
                // SAFETY: As above.
                unsafe { drop_object_payload(object) };
            } else {
                // SAFETY: As above.
                unsafe { free_tracked_object(&self.slabs, object) };
            }
        }
    }
}
