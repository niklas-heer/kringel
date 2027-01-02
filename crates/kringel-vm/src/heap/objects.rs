//! Every type of object on the heap, except for strings and tuples.
//!
//! A field that can be missing holds [`Value::UNSET`], because an `Option<Value>`
//! would need twice the memory.

use num_bigint::BigInt;

#[cfg(test)]
use super::memory_error;
use super::{HasKind, Interrupt, TypeId};
use crate::builtins::BuiltInFunction;
use crate::error::{ErrorKind, Raised};
use crate::interpreter::CodeId;
use crate::table::{Search, Table};
use crate::types::PropertySpec;
use crate::types::shape::{ShapeId, Symbol};
use crate::value::Value;

/// Something that can be a part of an object on the heap.
///
/// # Safety
///
/// [`Trace::trace`] must visit every [`Value`] inside. The collector frees objects
/// that it does not learn about, even if they are still in use.
pub unsafe trait Trace {
    /// Calls `visit` with every value in this part.
    fn trace(&self, visit: &mut dyn FnMut(Value));

    /// The memory that this part owns outside its own fields, in bytes.
    fn owned_bytes(&self) -> usize;
}

/// A Rust type whose values can live on the heap.
///
/// Its kind comes from the list `with_all_kinds!` in `heap/mod.rs`. Objects are `Send`
/// because the heap can move to another thread.
pub trait HeapType: HasKind + Trace + Send + 'static {
    /// The Python type of an object from [`Heap::try_alloc`](super::Heap::try_alloc).
    const TYPE: TypeId;

    /// Normalize private capacities that are invisible to the engine.
    #[inline]
    fn for_account(self, _account: &super::Interrupt) -> Result<Self, Raised>
    where
        Self: Sized,
    {
        Ok(self)
    }
}

/// Implements [`Trace`] for types that hold no values and own no memory.
macro_rules! plain {
    ($($type:ty),+ $(,)?) => {
        $(
            // SAFETY: This type holds no values.
            unsafe impl Trace for $type {
                #[inline]
                fn trace(&self, _visit: &mut dyn FnMut(Value)) {}

                #[inline]
                fn owned_bytes(&self) -> usize {
                    0
                }
            }
        )+
    };
}

plain!(
    Member,
    GeneratorState,
    u16,
    bool,
    u32,
    i64,
    u64,
    usize,
    f64,
    TypeId,
    ShapeId,
    CodeId,
    DictPart,
    NativeKind,
    &'static BuiltInFunction,
    // Captures are host storage. The typed adapters can capture handles,
    // never raw Values. All Python metadata lives in traced fields below.
    crate::callback::CallbackSlot,
);

// SAFETY: This visits the value itself.
unsafe impl Trace for Value {
    #[inline]
    fn trace(&self, visit: &mut dyn FnMut(Value)) {
        visit(*self);
    }

    #[inline]
    fn owned_bytes(&self) -> usize {
        0
    }
}

// SAFETY: This visits every item.
unsafe impl Trace for [Value] {
    #[inline]
    fn trace(&self, visit: &mut dyn FnMut(Value)) {
        for &value in self {
            visit(value);
        }
    }

    #[inline]
    fn owned_bytes(&self) -> usize {
        0
    }
}

// SAFETY: This visits every item.
unsafe impl<const COUNT: usize> Trace for [Value; COUNT] {
    #[inline]
    fn trace(&self, visit: &mut dyn FnMut(Value)) {
        self.as_slice().trace(visit);
    }

    #[inline]
    fn owned_bytes(&self) -> usize {
        0
    }
}

// SAFETY: This visits every item.
unsafe impl Trace for Vec<Value> {
    #[inline]
    fn trace(&self, visit: &mut dyn FnMut(Value)) {
        self.as_slice().trace(visit);
    }

    #[inline]
    fn owned_bytes(&self) -> usize {
        self.capacity().saturating_mul(size_of::<Value>())
    }
}

// SAFETY: Bytes hold no values.
unsafe impl Trace for [u8] {
    #[inline]
    fn trace(&self, _visit: &mut dyn FnMut(Value)) {}

    #[inline]
    fn owned_bytes(&self) -> usize {
        0
    }
}

// SAFETY: This passes the call on to what is in the box.
unsafe impl<T: Trace + ?Sized> Trace for Box<T> {
    #[inline]
    fn trace(&self, visit: &mut dyn FnMut(Value)) {
        self.as_ref().trace(visit);
    }

    #[inline]
    fn owned_bytes(&self) -> usize {
        size_of_val(self.as_ref()).saturating_add(self.as_ref().owned_bytes())
    }
}

// SAFETY: This passes the call on to the value, if there is one.
unsafe impl<T: Trace> Trace for Option<T> {
    #[inline]
    fn trace(&self, visit: &mut dyn FnMut(Value)) {
        if let Some(part) = self {
            part.trace(visit);
        }
    }

    #[inline]
    fn owned_bytes(&self) -> usize {
        self.as_ref().map_or(0, Trace::owned_bytes)
    }
}

// SAFETY: This visits every key and every value.
unsafe impl Trace for Table<Value> {
    #[inline]
    fn trace(&self, visit: &mut dyn FnMut(Value)) {
        self.for_each_live(|key, value| {
            visit(key);
            visit(value);
        });
    }

    #[inline]
    fn owned_bytes(&self) -> usize {
        self.owned_bytes()
    }
}

// SAFETY: This visits every key, and `()` holds no values.
unsafe impl Trace for Table<()> {
    #[inline]
    fn trace(&self, visit: &mut dyn FnMut(Value)) {
        self.for_each_live(|key, ()| visit(key));
    }

    #[inline]
    fn owned_bytes(&self) -> usize {
        self.owned_bytes()
    }
}

// SAFETY: An integer holds no values.
unsafe impl Trace for BigInt {
    #[inline]
    fn trace(&self, _visit: &mut dyn FnMut(Value)) {}

    #[inline]
    fn owned_bytes(&self) -> usize {
        // num-bigint 0.5 stores one machine digit inline. Limited heaps
        // compact longer values before retaining them (see for_account).
        let digits =
            usize::try_from(self.bits().div_ceil(u64::from(usize::BITS))).unwrap_or(usize::MAX);
        if digits <= 1 {
            0
        } else {
            digits.saturating_mul(size_of::<usize>())
        }
    }
}

/// Creates a struct and implements [`Trace`] for it with all its fields.
///
/// The calls name the trait, because a field can have a method with the same name.
macro_rules! traced_struct {
    (
        $(#[$meta:meta])*
        pub struct $name:ident {
            $($(#[$field_meta:meta])* $visibility:vis $field:ident: $type:ty,)*
        }
    ) => {
        $(#[$meta])*
        pub struct $name {
            $($(#[$field_meta])* $visibility $field: $type,)*
        }

        // SAFETY: The pattern names every field, or this would not compile.
        #[allow(unused_variables, reason = "a type without fields has nothing to visit")]
        unsafe impl Trace for $name {
            #[inline]
            fn trace(&self, visit: &mut dyn FnMut(Value)) {
                let Self { $($field,)* } = self;
                $(Trace::trace($field, visit);)*
            }

            #[inline]
            fn owned_bytes(&self) -> usize {
                let Self { $($field,)* } = self;
                0_usize$(.saturating_add(Trace::owned_bytes($field)))*
            }
        }
    };
}

/// Creates an enum and implements [`Trace`] for it with the fields of all variants.
macro_rules! traced_enum {
    (
        $(#[$meta:meta])*
        $visibility:vis enum $name:ident {
            $($(#[$variant_meta:meta])* $variant:ident { $($field:ident: $type:ty),* $(,)? },)+
        }
    ) => {
        $(#[$meta])*
        $visibility enum $name {
            $($(#[$variant_meta])* $variant { $($field: $type),* },)+
        }

        // SAFETY: The patterns name every field, or this would not compile.
        #[allow(unused_variables, reason = "a variant without fields has nothing to visit")]
        unsafe impl Trace for $name {
            fn trace(&self, visit: &mut dyn FnMut(Value)) {
                match self {
                    $(Self::$variant { $($field),* } => { $(Trace::trace($field, visit);)* })+
                }
            }

            fn owned_bytes(&self) -> usize {
                match self {
                    $(Self::$variant { $($field),* } => {
                        0_usize$(.saturating_add(Trace::owned_bytes($field)))*
                    })+
                }
            }
        }
    };
}

/// Creates a type of object: its name, its [`TypeId`] and its fields. The type must also
/// be in the list `with_all_kinds!`.
macro_rules! heap_type {
    (
        $(#[$meta:meta])*
        pub struct $name:ident: $type_id:ident { $($fields:tt)* }
    ) => {
        traced_struct! {
            $(#[$meta])*
            pub struct $name { $($fields)* }
        }

        impl HeapType for $name {
            const TYPE: TypeId = TypeId::$type_id;
        }
    };
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum GeneratorState {
    Created,
    Running,
    Suspended,
    Closed,
}

heap_type! {
    pub struct CoroutineWrapper: COROUTINE_WRAPPER {
        pub owner: Value,
    }
}

heap_type! {
    /// No pointers into the interpreter stack survive a yield.
    pub struct Generator: GENERATOR {
        pub function: Value,
        pub code: CodeId,
        pub pc: u32,
        pub send_reg: u16,
        pub registers: Box<[Value]>,
        pub handled: Vec<Value>,
        pub locals: Value,
        pub delegate: Value,
        pub delegate_pc: Option<u32>,
        /// The outer `GeneratorExit` while a delegate handles its own close.
        pub closing: Value,
        pub state: GeneratorState,
        pub needs_cleanup: bool,
        pub finalized: bool,
    }
}

impl Generator {
    pub fn suspended_delegate(&self) -> Value {
        if self.state == GeneratorState::Suspended && self.delegate_pc.is_some() {
            self.delegate
        } else {
            Value::NONE
        }
    }

    pub const fn clear_delegate(&mut self) -> Value {
        self.delegate = Value::UNSET;
        self.delegate_pc = None;
        std::mem::replace(&mut self.closing, Value::UNSET)
    }

    pub fn release(&mut self) {
        self.state = GeneratorState::Closed;
        self.function = Value::UNSET;
        self.registers = Box::default();
        self.handled = Vec::new();
        self.locals = Value::UNSET;
        self.clear_delegate();
        self.needs_cleanup = false;
    }
}

heap_type! {
    pub struct Union: UNION {
        pub args: Value,
    }
}

heap_type! {
    pub struct GenericAlias: GENERIC_ALIAS {
        pub origin: Value,
        pub args: Value,
    }
}

heap_type! {
    pub struct Module: MODULE {
        /// The registered name stays the same even if Python changes __name__.
        pub name: Value,
        pub namespace: Value,
    }
}

heap_type! {
    pub struct ExceptionObject: BASE_EXCEPTION {
        pub args: Value,
        pub cause: Value,
        pub context: Value,
        pub traceback: Value,
        pub suppress_context: bool,
        /// On Windows, an explicit fourth argument of `None` still selects `WinError`.
        pub has_winerror: bool,
        /// Even explicit None prevents an enclosing lookup from replacing the details.
        pub has_lookup_details: bool,
        /// Exception classes with incompatible layouts share these slots.
        /// See `syntax_fields!` for the fields of a `SyntaxError`.
        /// The first holds `StopIteration.value`, `SystemExit.code`,
        /// `ImportError.msg`, `SyntaxError.msg` or `OSError.winerror`.
        pub value: Value,
        pub name: Value,
        pub obj: Value,
        pub path: Value,
        pub name_from: Value,
        pub encoding: Value,
        pub start: Value,
        pub end: Value,
        pub reason: Value,
        pub errno: Value,
        pub strerror: Value,
        pub filename: Value,
        pub filename2: Value,
        pub characters_written: Value,
    }
}

heap_type! {
    pub struct Traceback: TRACEBACK {
        pub code: CodeId,
        pub instruction: u32,
        pub next: Value,
    }
}

impl HeapType for BigInt {
    const TYPE: TypeId = TypeId::INT;

    #[allow(
        clippy::redundant_clone,
        reason = "cloning compacts the digit buffer to its charged size"
    )]
    fn for_account(self, account: &super::Interrupt) -> Result<Self, Raised> {
        if account.tracks_memory() {
            // num-bigint 0.5 clones from the active digits. Arithmetic can
            // otherwise leave an arbitrarily large buffer behind a small value.
            account.check_memory(self.owned_bytes())?;
            Ok(self.clone())
        } else {
            Ok(self)
        }
    }
}

heap_type! {
    /// An instance of a subclass of `float`. Other floats are in the [`Value`] itself.
    #[cfg_attr(test, derive(Debug, PartialEq))]
    pub struct Float: FLOAT {
        pub value: f64,
    }
}

heap_type! {
    #[cfg_attr(test, derive(Debug, PartialEq, Eq))]
    pub struct Bytes: BYTES {
        pub data: Box<[u8]>,
    }
}

heap_type! {
    #[cfg_attr(test, derive(Debug, PartialEq, Eq))]
    pub struct List: LIST {
        pub items: Vec<Value>,
        /// Set while `sort` has taken the items. Whatever changes the list clears it, so
        /// `sort` notices the change even if the list is empty again.
        pub is_sorting: bool,
    }
}

heap_type! {
    /// All fields are integers, which can be large ones.
    pub struct Range: RANGE {
        pub start: Value,
        pub stop: Value,
        pub step: Value,
        pub length: Value,
    }
}

heap_type! {
    pub struct Slice: SLICE {
        pub start: Value,
        pub stop: Value,
        pub step: Value,
    }
}

heap_type! {
    pub struct Dict: DICT {
        pub table: Table<Value>,
    }
}

heap_type! {
    /// A `set`, or a `frozenset` if the object has that type.
    pub struct Set: SET {
        pub table: Table<()>,
    }
}

/// What a view of a dictionary or an iterator over one returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DictPart {
    Keys,
    Values,
    Items,
}

impl DictPart {
    /// The type of a view of this part.
    pub const fn view_type(self) -> TypeId {
        match self {
            Self::Keys => TypeId::DICT_KEYS,
            Self::Values => TypeId::DICT_VALUES,
            Self::Items => TypeId::DICT_ITEMS,
        }
    }
}

heap_type! {
    /// The result of `keys()`, `values()` or `items()`. Create it with
    /// [`Heap::try_alloc_with_type`](super::Heap::try_alloc_with_type) and
    /// [`DictPart::view_type`].
    pub struct DictView: DICT_KEYS {
        pub dict: Value,
        pub part: DictPart,
    }
}

heap_type! {
    /// Any built-in iterator. Create it with
    /// [`Heap::try_alloc_iterator`](super::Heap::try_alloc_iterator), which chooses the type.
    pub struct IteratorObject: SEQUENCE_ITERATOR {
        pub state: IteratorState,
    }
}

traced_enum! {
    /// Where an iterator is. The fields describe what comes next.
    pub enum IteratorState {
        /// The iterator has ended. It stays so, even if its list grows again.
        Done {},
        /// A range whose numbers all fit.
        Range { next: i64, step: i64, remaining: u64 },
        /// Any other range. The fields are integers.
        LongRange { next: Value, step: Value, remaining: Value },
        List { list: Value, index: usize },
        /// `index` is one more than the position of the next item.
        ListReversed { list: Value, index: usize },
        Tuple { tuple: Value, index: usize },
        /// `offset` counts bytes.
        Str { text: Value, offset: usize },
        Bytes { bytes: Value, index: usize },
        /// `index` belongs to [`Table::next_index`]. `size` is the size of the
        /// dictionary at the start, and `remaining` counts the entries to come. `moves`
        /// is [`Table::moves`] at the last step.
        Dict {
            dict: Value,
            index: u32,
            size: u32,
            remaining: u32,
            moves: u32,
            part: DictPart
        },
        /// `index` belongs to [`Table::previous_index`].
        DictReversed {
            dict: Value,
            index: u32,
            size: u32,
            remaining: u32,
            moves: u32,
            part: DictPart
        },
        Set { set: Value, index: u32, size: u32, remaining: u32, moves: u32 },
        /// Calls `__getitem__` with 0, 1 and so on.
        Sequence { object: Value, index: i64 },
        /// `reversed()` of a sequence. The iterator ends below 0.
        SequenceReversed { object: Value, index: i64 },
        /// `iter(function, sentinel)`
        Callable { function: Value, sentinel: Value },
        /// `count` is an integer.
        Enumerate { iterator: Value, count: Value },
        Zip { iterators: Box<[Value]>, is_strict: bool },
        Map { function: Value, iterators: Box<[Value]> },
        /// `function` can be `None`.
        Filter { function: Value, iterator: Value },
    }
}

impl IteratorState {
    /// The Python type of a new iterator with this state.
    pub const fn type_id(&self) -> TypeId {
        match self {
            Self::Range { .. } => TypeId::RANGE_ITERATOR,
            Self::LongRange { .. } => TypeId::LONG_RANGE_ITERATOR,
            Self::List { .. } => TypeId::LIST_ITERATOR,
            Self::ListReversed { .. } => TypeId::LIST_REVERSE_ITERATOR,
            Self::Tuple { .. } => TypeId::TUPLE_ITERATOR,
            Self::Str { .. } => TypeId::STR_ITERATOR,
            Self::Bytes { .. } => TypeId::BYTES_ITERATOR,
            Self::Dict { part, .. } => match part {
                DictPart::Keys => TypeId::DICT_KEY_ITERATOR,
                DictPart::Values => TypeId::DICT_VALUE_ITERATOR,
                DictPart::Items => TypeId::DICT_ITEM_ITERATOR,
            },
            Self::DictReversed { part, .. } => match part {
                DictPart::Keys => TypeId::DICT_REVERSE_KEY_ITERATOR,
                DictPart::Values => TypeId::DICT_REVERSE_VALUE_ITERATOR,
                DictPart::Items => TypeId::DICT_REVERSE_ITEM_ITERATOR,
            },
            Self::Set { .. } => TypeId::SET_ITERATOR,
            Self::Done {} | Self::Sequence { .. } => TypeId::SEQUENCE_ITERATOR,
            Self::SequenceReversed { .. } => TypeId::REVERSED,
            Self::Callable { .. } => TypeId::CALLABLE_ITERATOR,
            Self::Enumerate { .. } => TypeId::ENUMERATE,
            Self::Zip { .. } => TypeId::ZIP,
            Self::Map { .. } => TypeId::MAP,
            Self::Filter { .. } => TypeId::FILTER,
        }
    }
}

heap_type! {
    /// A variable that several functions share.
    pub struct CellObject: CELL {
        /// Unset while the variable has no value.
        pub value: Value,
    }
}

heap_type! {
    /// A Python function.
    pub struct Function: FUNCTION {
        pub code: CodeId,
        /// A tuple, or unset.
        pub defaults: Value,
        /// The default values of keyword-only parameters: a dictionary, or unset.
        pub keyword_defaults: Value,
        /// The cells for the free names.
        pub closure: Box<[Value]>,
        /// Most functions never need this.
        pub details: Option<Box<FunctionDetails>>,
    }
}

traced_struct! {
    /// Optional function state. An unset name or docstring still comes from the code.
    pub struct FunctionDetails {
        /// The value of `__name__` at definition time, or unset for the default module.
        pub module_name: Value,
        /// The original builtins mapping of a function defined with explicit globals.
        pub builtins: Value,
        pub name: Value,
        pub qualified_name: Value,
        pub doc: Value,
        /// A dictionary, or unset.
        pub annotations: Value,
        /// The `__dict__`: a dictionary, or unset.
        pub attributes: Value,
    }
}

impl Function {
    pub fn builtins(&self) -> Value {
        self.details
            .as_ref()
            .map_or(Value::UNSET, |details| details.builtins)
    }
}

/// How a function that is written in Rust was defined.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeKind {
    Function,
    Method(TypeId),
    ClassMethod(TypeId),
    StaticMethod(TypeId),
}

heap_type! {
    /// A function that is written in Rust.
    pub struct NativeFunction: BUILT_IN_FUNCTION {
        pub function: &'static BuiltInFunction,
        pub kind: NativeKind,
    }
}

heap_type! {
    /// A Rust closure installed by the host. Parameter names are a tuple or None.
    pub struct HostFunction: HOST_FUNCTION {
        pub name: Value,
        pub module: Value,
        pub names: Value,
        pub arity: usize,
        pub callback: crate::callback::CallbackSlot,
    }
}

heap_type! {
    /// A function together with its first argument.
    pub struct BoundMethod: BOUND_METHOD {
        pub function: Value,
        pub receiver: Value,
    }
}

heap_type! {
    /// A class. The table of types has everything else about it.
    pub struct Type: TYPE {
        pub id: TypeId,
    }
}

heap_type! {
    /// An instance of a class without a built-in base. It has only [`Attributes`],
    /// which come from [`Heap::try_alloc_subclass`](super::Heap::try_alloc_subclass).
    #[cfg_attr(test, derive(Debug, PartialEq, Eq))]
    pub struct Instance: OBJECT {}
}

heap_type! {
    /// Every field can be unset.
    pub struct Property: PROPERTY {
        pub getter: Value,
        pub setter: Value,
        pub deleter: Value,
        /// Unset if the docstring is the one of the getter.
        pub doc: Value,
        /// The name in the class, for error messages.
        pub name: Value,
    }
}

heap_type! {
    pub struct ClassMethod: CLASS_METHOD {
        pub function: Value,
    }
}

heap_type! {
    pub struct StaticMethod: STATIC_METHOD {
        pub function: Value,
    }
}

heap_type! {
    /// The result of `super(class, object)`.
    pub struct Super: SUPER {
        /// The search starts after this class.
        pub class: TypeId,
        /// The class whose method resolution order is searched.
        pub object_type: TypeId,
        /// Unset for `super(class)`.
        pub object: Value,
    }
}

heap_type! {
    /// A view of the attributes of a class or an instance, which programs cannot change.
    pub struct MappingProxy: MAPPING_PROXY {
        pub object: Value,
    }
}

/// Where a [`MemberDescriptor`] finds the value.
#[derive(Clone, Copy)]
pub enum Member {
    /// `__slots__` has the name. The value is an attribute with the name `place`, which no
    /// program can write.
    Slot { name: Symbol, place: Symbol },
    /// Rust code computes the value.
    Computed(&'static PropertySpec),
}

heap_type! {
    /// An attribute that `__slots__` or a built-in type defines.
    pub struct MemberDescriptor: MEMBER_DESCRIPTOR {
        pub class: TypeId,
        pub member: Member,
    }
}

/// How many attributes have a place inside [`Attributes`].
pub(super) const INLINE: usize = 4;

traced_struct! {
    /// The attributes of one instance.
    ///
    /// The shape lives in the object's header (or beside a standalone `Attributes`) and
    /// says which name belongs to which position. An instance with unusual attributes has
    /// a table instead, with [`ShapeId::IN_TABLE`] as its shape.
    #[repr(C)]
    pub struct Attributes {
        /// Free positions are unset. Placed first so inline slots start right after the
        /// header of a plain instance.
        inline: [Value; INLINE],
        overflow: Option<Box<Overflow>>,
        /// The number of positions that are in use. It is 0 if there is a table.
        len: u32,
    }
}

const _: () = assert!(size_of::<Attributes>() == 48);

traced_enum! {
    /// The attributes that have no place inside [`Attributes`].
    enum Overflow {
        /// Those from position [`INLINE`] on.
        Slots { slots: Vec<Value> },
        /// All of them. The keys are symbols as small integers.
        ///
        /// The table has a box of its own, because few objects need it. It would make
        /// this enum three times as large for all others.
        Table { table: Box<Table<Value>> },
    }
}

/// These methods work with positions. `types/shape.rs` has those that work with names.
impl Attributes {
    pub const fn new() -> Self {
        Self {
            inline: [Value::UNSET; INLINE],
            overflow: None,
            len: 0,
        }
    }

    /// Returns the value at a position of the shape, or [`Value::UNSET`] if nothing is
    /// there.
    #[inline]
    pub fn slot(&self, index: usize) -> Value {
        self.inline
            .get(index)
            .copied()
            .unwrap_or_else(|| self.overflow_slot(index))
    }

    #[cold]
    #[inline(never)]
    fn overflow_slot(&self, index: usize) -> Value {
        match self.overflow.as_deref() {
            Some(Overflow::Slots { slots }) => {
                index.checked_sub(INLINE).and_then(|index| slots.get(index))
            }
            _ => None,
        }
        .copied()
        .unwrap_or(Value::UNSET)
    }

    /// Changes the value at a position that is in use and returns whether it was updated.
    #[inline]
    pub fn set_slot(&mut self, index: usize, value: Value) -> bool {
        if index >= self.len() {
            return false;
        }
        self.write(index, value);
        true
    }

    #[inline]
    fn write(&mut self, index: usize, value: Value) {
        if let Some(slot) = self.inline.get_mut(index) {
            *slot = value;
        } else {
            self.write_overflow(index, value);
        }
    }

    #[cold]
    #[inline(never)]
    fn write_overflow(&mut self, index: usize, value: Value) {
        if let (Some(index), Some(Overflow::Slots { slots })) =
            (index.checked_sub(INLINE), self.overflow.as_deref_mut())
            && let Some(slot) = slots.get_mut(index)
        {
            *slot = value;
        }
    }

    /// Adds an attribute at the next position and returns how many owned bytes were added.
    ///
    /// Only for shape-backed attributes. Calling this after attributes have moved to a
    /// table returns an error and changes nothing; use [`Attributes::set`] or
    /// [`Heap::set_attr`](super::Heap::set_attr) instead.
    ///
    /// Returns 0 on the inline fast path. The caller updates the shape and passes any
    /// non-zero growth to [`Heap::grew`](super::Heap::grew).
    ///
    /// # Errors
    ///
    /// Raises `MemoryError` and changes nothing if there is not enough memory, or
    /// `RuntimeError` if the attributes are backed by a table.
    #[inline]
    #[cfg(test)]
    pub fn push(&mut self, value: Value) -> Result<usize, Raised> {
        self.push_in(&crate::budget::UNTRACKED, value)
    }

    #[inline]
    pub(crate) fn push_in(&mut self, account: &Interrupt, value: Value) -> Result<usize, Raised> {
        let index = self.len();
        if self.overflow.is_none()
            && let Some(slot) = self.inline.get_mut(index)
        {
            *slot = value;
            // `index < INLINE`, so `self.len + 1` fits in `u32`.
            self.len = self.len.wrapping_add(1);
            return Ok(0);
        }
        let growth = self.push_overflow(account, value)?;
        self.len = self.len.saturating_add(1);
        Ok(growth)
    }

    #[cold]
    #[inline(never)]
    fn push_overflow(&mut self, account: &Interrupt, value: Value) -> Result<usize, Raised> {
        let index = self.len();
        let before = self.owned_bytes();
        match self.overflow.as_deref_mut() {
            Some(Overflow::Slots { slots }) => {
                if let Some(slot) = self.inline.get_mut(index) {
                    *slot = value;
                    return Ok(0);
                }
                reserve_one_slot(account, slots)?;
                slots.push(value);
            }
            Some(Overflow::Table { .. }) => {
                return Err(Raised::new(
                    ErrorKind::RuntimeError,
                    "cannot push slot into table-backed attributes",
                ));
            }
            None => {
                let mut slots = Vec::new();
                account.charge_memory(size_of::<Overflow>())?;
                reserve_one_slot(account, &mut slots)
                    .inspect_err(|_| account.release_memory(size_of::<Overflow>()))?;
                slots.push(value);
                self.overflow = Some(Box::new(Overflow::Slots { slots }));
            }
        }
        Ok(self.owned_bytes().saturating_sub(before))
    }

    /// Removes the attribute at a position and moves the later ones down.
    pub(crate) fn remove_slot(&mut self, index: usize) {
        let Some(last) = self.len().checked_sub(1).filter(|&last| index <= last) else {
            return;
        };
        for position in index..last {
            self.write(position, self.slot(position.saturating_add(1)));
        }
        self.write(last, Value::UNSET);
        if let Some(Overflow::Slots { slots }) = self.overflow.as_deref_mut() {
            slots.truncate(last.saturating_sub(INLINE));
        }
        self.len = self.len.saturating_sub(1);
    }

    /// # Safety
    ///
    /// `attributes` must point to attributes without a table, to which nothing else refers.
    /// Exactly the first `len` positions must have a value.
    #[inline]
    pub(super) unsafe fn set_len(attributes: *mut Self, len: u32) {
        // SAFETY: The caller guarantees that the pointer is valid.
        unsafe { (*attributes).len = len }
    }

    /// The number of positions that are in use.
    #[inline]
    fn len(&self) -> usize {
        usize::try_from(self.len).unwrap_or(usize::MAX)
    }

    /// Moves all attributes to a table (optionally inserting one new entry atomically)
    /// and returns how many owned bytes were added.
    pub(crate) fn move_to_table(
        &mut self,
        account: &Interrupt,
        names: impl ExactSizeIterator<Item = Symbol>,
        extra: Option<(Symbol, Value)>,
    ) -> Result<usize, Raised> {
        #[cfg(test)]
        if take_fail_attribute_growth() {
            return Err(memory_error());
        }
        let before = self.owned_bytes();
        let total = names.len().saturating_add(usize::from(extra.is_some()));
        let mut table = Table::for_heap(account, total)?;
        for (index, name) in names.enumerate() {
            let (hash, key) = table_key(name);
            table.insert_new(hash, key, self.slot(index))?;
        }
        if let Some((name, value)) = extra {
            let (hash, key) = table_key(name);
            table.insert_new(hash, key, value)?;
        }
        // The old slots must remain intact until the table and both boxes fit.
        let bytes = table
            .owned_bytes()
            .saturating_add(size_of::<Table<Value>>())
            .saturating_add(size_of::<Overflow>());
        account.charge_memory(bytes)?;
        *self = Self::new();
        account.release_memory(before);
        self.overflow = Some(Box::new(Overflow::Table {
            table: Box::new(table),
        }));
        Ok(self.owned_bytes().saturating_sub(before))
    }

    pub(crate) const fn has_table(&self) -> bool {
        self.table().is_some()
    }

    const fn table(&self) -> Option<&Table<Value>> {
        match &self.overflow {
            Some(overflow) => match &**overflow {
                Overflow::Table { table } => Some(table),
                Overflow::Slots { .. } => None,
            },
            None => None,
        }
    }

    fn table_mut(&mut self) -> Option<&mut Table<Value>> {
        match self.overflow.as_deref_mut() {
            Some(Overflow::Table { table }) => Some(table),
            _ => None,
        }
    }

    fn find_in_table(&self, name: Symbol) -> Option<usize> {
        let (hash, key) = table_key(name);
        let mut search = Search::new();
        // Symbols have different hashes, so this is the right entry.
        let (index, candidate) = self.table()?.candidate(hash, &mut search)?;
        (candidate == key).then_some(index)
    }

    pub(crate) fn get_in_table(&self, name: Symbol) -> Option<Value> {
        let index = self.find_in_table(name)?;
        self.table()?.entry(index).map(|(_, _, value)| value)
    }

    pub(crate) fn set_in_table(
        &mut self,
        account: &Interrupt,
        name: Symbol,
        value: Value,
    ) -> Result<usize, Raised> {
        let index = self.find_in_table(name);
        let Some(table) = self.table_mut() else {
            return Ok(0);
        };
        if let Some(index) = index {
            table.set(index, value);
            return Ok(0);
        }
        #[cfg(test)]
        if take_fail_attribute_growth() {
            return Err(memory_error());
        }
        let before = table.owned_bytes();
        let (hash, key) = table_key(name);
        table.insert_in(account, hash, key, value)?;
        Ok(table.owned_bytes().saturating_sub(before))
    }

    pub(crate) fn remove_in_table(&mut self, name: Symbol) -> Option<Value> {
        let index = self.find_in_table(name)?;
        self.table_mut()?
            .remove_unwatched(index)
            .map(|(_, value)| value)
    }

    pub(crate) fn names_in_table(&self) -> Vec<Symbol> {
        let mut names = Vec::new();
        if let Some(table) = self.table() {
            table.for_each_live(|key, _| {
                let number = key.as_small_int().and_then(|key| u32::try_from(key).ok());
                names.extend(number.map(Symbol));
            });
        }
        names
    }
}

/// The hash and the key of a name in a table of attributes.
fn table_key(name: Symbol) -> (i64, Value) {
    let number = i64::from(name.0);
    (number, Value::small_int(number).unwrap_or(Value::UNSET))
}

fn reserve_one_slot(account: &Interrupt, slots: &mut Vec<Value>) -> Result<(), Raised> {
    #[cfg(test)]
    if take_fail_attribute_growth() {
        return Err(memory_error());
    }
    account.reserve_storage(slots, 1)
}

#[cfg(test)]
thread_local! {
    static FAIL_NEXT_ATTRIBUTE_GROWTH: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Causes the next overflow or table growth in [`Attributes`] on this thread to fail with
/// `MemoryError`.
#[cfg(test)]
pub(super) fn fail_next_attribute_growth() {
    FAIL_NEXT_ATTRIBUTE_GROWTH.with(|flag| flag.set(true));
}

#[cfg(test)]
fn take_fail_attribute_growth() -> bool {
    FAIL_NEXT_ATTRIBUTE_GROWTH.with(|flag| flag.replace(false))
}
