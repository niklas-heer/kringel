//! Python types: what the engine knows about each one.
//!
//! Every special method that a type has or inherits is in one table per type, see
//! [`TypeObject::special`]. So `len(x)` finds `__len__` with one load. An entry is a
//! built-in function, a Python function or any other object that a class puts there.
//!
//! A built-in type is described by a [`TypeSpec`] in its own file. The functions next to
//! it do the work for exact built-in types, and `protocol.rs` calls them directly. The
//! entries in [`methods`] call the same functions, so subclasses
//! and `super()` get the same behaviour.

#![allow(
    clippy::unnecessary_wraps,
    clippy::needless_pass_by_ref_mut,
    reason = "protocol.rs calls the same function of each type, so all have one signature"
)]

pub mod annotations;
pub mod attribute;
pub mod bool;
pub mod build;
pub mod bytes;
pub mod class;
pub mod code;
mod coroutine;
pub mod descriptor;
pub mod dict;
pub mod exception;
pub mod float;
pub mod function;
pub mod generator;
pub mod int;
pub mod iterators;
pub mod list;
pub mod methods;
pub mod module;
pub mod none;
pub mod proxy;
pub mod range;
pub mod set;
pub mod shape;
pub mod slice;
pub mod str;
pub mod super_type;
pub mod tuple;

pub use int::BinaryOp;
#[cfg(test)]
pub use int::{binary, testing};

use std::borrow::Cow;
use std::cell::Cell;
use std::sync::{Arc, OnceLock};

use crate::error::{ErrorKind, Raised};
use crate::heap::{Interrupt, Member, MemberDescriptor, NativeFunction, NativeKind, Type, TypeId};
use crate::memory::Memory;
use crate::native::{NativeCode, NativeSpec, Parameters};
use crate::table::{Search, Table};
use crate::value::{MaybeValue, Value};
use crate::vm::Vm;
use shape::{ShapeId, Symbol};

/// Numbers the special methods from one list.
macro_rules! specials {
    ($($id:ident = $name:literal,)+) => {
        /// A method that the engine calls for an operator, a built-in function or a
        /// statement.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Special {
            $($id,)+
        }

        impl Special {
            pub const ALL: &[Self] = &[$(Self::$id,)+];

            pub const COUNT: usize = Self::ALL.len();

            pub const fn name(self) -> &'static str {
                match self {
                    $(Self::$id => $name,)+
                }
            }
        }
    };
}

specials! {
    New = "__new__",
    Init = "__init__",
    Call = "__call__",
    Enter = "__enter__",
    Exit = "__exit__",
    AEnter = "__aenter__",
    AExit = "__aexit__",
    Await = "__await__",
    Class = "__class__",
    Repr = "__repr__",
    Str = "__str__",
    Bytes = "__bytes__",
    Format = "__format__",
    Bool = "__bool__",
    Hash = "__hash__",
    Eq = "__eq__",
    Ne = "__ne__",
    Lt = "__lt__",
    Le = "__le__",
    Gt = "__gt__",
    Ge = "__ge__",
    Len = "__len__",
    Iter = "__iter__",
    Next = "__next__",
    Reversed = "__reversed__",
    Contains = "__contains__",
    GetItem = "__getitem__",
    SetItem = "__setitem__",
    DelItem = "__delitem__",
    Missing = "__missing__",
    GetAttribute = "__getattribute__",
    GetAttr = "__getattr__",
    SetAttr = "__setattr__",
    DelAttr = "__delattr__",
    Dir = "__dir__",
    Get = "__get__",
    Set = "__set__",
    Delete = "__delete__",
    SetName = "__set_name__",
    InitSubclass = "__init_subclass__",
    ClassGetItem = "__class_getitem__",
    Prepare = "__prepare__",
    InstanceCheck = "__instancecheck__",
    SubclassCheck = "__subclasscheck__",
    Add = "__add__",
    RAdd = "__radd__",
    IAdd = "__iadd__",
    Sub = "__sub__",
    RSub = "__rsub__",
    ISub = "__isub__",
    Mul = "__mul__",
    RMul = "__rmul__",
    IMul = "__imul__",
    MatMul = "__matmul__",
    RMatMul = "__rmatmul__",
    IMatMul = "__imatmul__",
    TrueDiv = "__truediv__",
    RTrueDiv = "__rtruediv__",
    ITrueDiv = "__itruediv__",
    FloorDiv = "__floordiv__",
    RFloorDiv = "__rfloordiv__",
    IFloorDiv = "__ifloordiv__",
    Mod = "__mod__",
    RMod = "__rmod__",
    IMod = "__imod__",
    DivMod = "__divmod__",
    RDivMod = "__rdivmod__",
    Pow = "__pow__",
    RPow = "__rpow__",
    IPow = "__ipow__",
    LShift = "__lshift__",
    RLShift = "__rlshift__",
    ILShift = "__ilshift__",
    RShift = "__rshift__",
    RRShift = "__rrshift__",
    IRShift = "__irshift__",
    And = "__and__",
    RAnd = "__rand__",
    IAnd = "__iand__",
    Or = "__or__",
    ROr = "__ror__",
    IOr = "__ior__",
    Xor = "__xor__",
    RXor = "__rxor__",
    IXor = "__ixor__",
    Neg = "__neg__",
    Pos = "__pos__",
    Invert = "__invert__",
    Abs = "__abs__",
    Round = "__round__",
    Int = "__int__",
    Float = "__float__",
    Index = "__index__",
}

#[allow(
    clippy::as_conversions,
    reason = "this is how an enum becomes a number"
)]
impl Special {
    pub(crate) const fn index(self) -> usize {
        self as usize
    }

    /// The name of the method. These names are fixed symbols `0..Special::COUNT`, so
    /// [`Vm::intern`](crate::vm::Vm::intern) allocates nothing for them.
    pub const fn symbol(self) -> Symbol {
        Symbol(self as u32)
    }

    pub(crate) fn from_symbol(name: Symbol) -> Option<Self> {
        Self::ALL.get(usize::try_from(name.0).ok()?).copied()
    }

    /// Finds a special method by its exact Python name without touching the heap.
    #[inline]
    pub fn find(name: &str) -> Option<Self> {
        let bytes = name.as_bytes();
        if bytes.len() < 5 || !matches!(bytes, [b'_', b'_', .., b'_', b'_']) {
            return None;
        }
        Self::find_dunder(name)
    }

    #[inline(never)]
    fn find_dunder(name: &str) -> Option<Self> {
        let index = SORTED_SPECIALS
            .binary_search_by_key(&name, |special| special.name())
            .ok()?;
        SORTED_SPECIALS.get(index).copied()
    }
}

/// Every [`Special`] sorted by ASCII name for binary search in [`Special::find`].
/// Storing only the 1-byte discriminants keeps this table compact with no pointers.
const SORTED_SPECIALS: [Special; Special::COUNT] = [
    Special::Abs,
    Special::Add,
    Special::AEnter,
    Special::AExit,
    Special::And,
    Special::Await,
    Special::Bool,
    Special::Bytes,
    Special::Call,
    Special::Class,
    Special::ClassGetItem,
    Special::Contains,
    Special::DelAttr,
    Special::Delete,
    Special::DelItem,
    Special::Dir,
    Special::DivMod,
    Special::Enter,
    Special::Eq,
    Special::Exit,
    Special::Float,
    Special::FloorDiv,
    Special::Format,
    Special::Ge,
    Special::Get,
    Special::GetAttr,
    Special::GetAttribute,
    Special::GetItem,
    Special::Gt,
    Special::Hash,
    Special::IAdd,
    Special::IAnd,
    Special::IFloorDiv,
    Special::ILShift,
    Special::IMatMul,
    Special::IMod,
    Special::IMul,
    Special::Index,
    Special::Init,
    Special::InitSubclass,
    Special::InstanceCheck,
    Special::Int,
    Special::Invert,
    Special::IOr,
    Special::IPow,
    Special::IRShift,
    Special::ISub,
    Special::Iter,
    Special::ITrueDiv,
    Special::IXor,
    Special::Le,
    Special::Len,
    Special::LShift,
    Special::Lt,
    Special::MatMul,
    Special::Missing,
    Special::Mod,
    Special::Mul,
    Special::Ne,
    Special::Neg,
    Special::New,
    Special::Next,
    Special::Or,
    Special::Pos,
    Special::Pow,
    Special::Prepare,
    Special::RAdd,
    Special::RAnd,
    Special::RDivMod,
    Special::Repr,
    Special::Reversed,
    Special::RFloorDiv,
    Special::RLShift,
    Special::RMatMul,
    Special::RMod,
    Special::RMul,
    Special::ROr,
    Special::Round,
    Special::RPow,
    Special::RRShift,
    Special::RShift,
    Special::RSub,
    Special::RTrueDiv,
    Special::RXor,
    Special::Set,
    Special::SetName,
    Special::SetAttr,
    Special::SetItem,
    Special::Str,
    Special::Sub,
    Special::SubclassCheck,
    Special::TrueDiv,
    Special::Xor,
];

#[allow(
    clippy::indexing_slicing,
    reason = "compile-time verification of SORTED_SPECIALS"
)]
const _: () = {
    const fn str_lt(a: &str, b: &str) -> bool {
        let (a, b) = (a.as_bytes(), b.as_bytes());
        let len = if a.len() < b.len() { a.len() } else { b.len() };
        let mut i = 0;
        while i < len {
            if a[i] != b[i] {
                return a[i] < b[i];
            }
            i += 1;
        }
        a.len() < b.len()
    }
    let mut i = 1;
    while i < SORTED_SPECIALS.len() {
        assert!(str_lt(
            SORTED_SPECIALS[i - 1].name(),
            SORTED_SPECIALS[i].name()
        ));
        i += 1;
    }
};

/// An operator with two operands that has an in-place form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operator {
    Add,
    Sub,
    Mul,
    MatMul,
    TrueDiv,
    FloorDiv,
    Mod,
    Pow,
    LShift,
    RShift,
    And,
    Or,
    Xor,
}

impl Operator {
    /// The operator as `CPython` writes it in error messages.
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::Add => "+",
            Self::Sub => "-",
            Self::Mul => "*",
            Self::MatMul => "@",
            Self::TrueDiv => "/",
            Self::FloorDiv => "//",
            Self::Mod => "%",
            Self::Pow => "** or pow()",
            Self::LShift => "<<",
            Self::RShift => ">>",
            Self::And => "&",
            Self::Or => "|",
            Self::Xor => "^",
        }
    }

    pub const fn in_place_symbol(self) -> &'static str {
        match self {
            Self::Add => "+=",
            Self::Sub => "-=",
            Self::Mul => "*=",
            Self::MatMul => "@=",
            Self::TrueDiv => "/=",
            Self::FloorDiv => "//=",
            Self::Mod => "%=",
            Self::Pow => "**=",
            Self::LShift => "<<=",
            Self::RShift => ">>=",
            Self::And => "&=",
            Self::Or => "|=",
            Self::Xor => "^=",
        }
    }

    /// The method of the left operand, that of the right one, and that of the in-place
    /// form.
    pub const fn methods(self) -> (Special, Special, Special) {
        match self {
            Self::Add => (Special::Add, Special::RAdd, Special::IAdd),
            Self::Sub => (Special::Sub, Special::RSub, Special::ISub),
            Self::Mul => (Special::Mul, Special::RMul, Special::IMul),
            Self::MatMul => (Special::MatMul, Special::RMatMul, Special::IMatMul),
            Self::TrueDiv => (Special::TrueDiv, Special::RTrueDiv, Special::ITrueDiv),
            Self::FloorDiv => (Special::FloorDiv, Special::RFloorDiv, Special::IFloorDiv),
            Self::Mod => (Special::Mod, Special::RMod, Special::IMod),
            Self::Pow => (Special::Pow, Special::RPow, Special::IPow),
            Self::LShift => (Special::LShift, Special::RLShift, Special::ILShift),
            Self::RShift => (Special::RShift, Special::RRShift, Special::IRShift),
            Self::And => (Special::And, Special::RAnd, Special::IAnd),
            Self::Or => (Special::Or, Special::ROr, Special::IOr),
            Self::Xor => (Special::Xor, Special::RXor, Special::IXor),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Comparison {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl Comparison {
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::Eq => "==",
            Self::Ne => "!=",
            Self::Lt => "<",
            Self::Le => "<=",
            Self::Gt => ">",
            Self::Ge => ">=",
        }
    }

    pub const fn method(self) -> Special {
        match self {
            Self::Eq => Special::Eq,
            Self::Ne => Special::Ne,
            Self::Lt => Special::Lt,
            Self::Le => Special::Le,
            Self::Gt => Special::Gt,
            Self::Ge => Special::Ge,
        }
    }

    /// The comparison that gives the same answer with the operands swapped.
    pub const fn reflected(self) -> Self {
        match self {
            Self::Eq => Self::Eq,
            Self::Ne => Self::Ne,
            Self::Lt => Self::Gt,
            Self::Le => Self::Ge,
            Self::Gt => Self::Lt,
            Self::Ge => Self::Le,
        }
    }

    /// The answer for two values with this order. A `NaN` has none.
    pub fn accepts_partial(self, order: Option<std::cmp::Ordering>) -> bool {
        order.map_or(self == Self::Ne, |order| self.accepts(order))
    }

    /// The answer for two values with this order.
    pub const fn accepts(self, order: std::cmp::Ordering) -> bool {
        match self {
            Self::Eq => order.is_eq(),
            Self::Ne => order.is_ne(),
            Self::Lt => order.is_lt(),
            Self::Le => order.is_le(),
            Self::Gt => order.is_gt(),
            Self::Ge => order.is_ge(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOperator {
    Neg,
    Pos,
    Invert,
}

impl UnaryOperator {
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::Neg => "-",
            Self::Pos => "+",
            Self::Invert => "~",
        }
    }

    pub const fn method(self) -> Special {
        match self {
            Self::Neg => Special::Neg,
            Self::Pos => Special::Pos,
            Self::Invert => Special::Invert,
        }
    }
}

/// Describes a built-in type.
///
/// Write one as `TypeSpec { methods: &[...], ..TypeSpec::built_in(TypeId::LIST) }`.
pub struct TypeSpec {
    pub id: TypeId,
    pub name: &'static str,
    /// Only `object` has no base.
    pub base: Option<TypeId>,
    /// The first parameter of each is `self`. Special methods belong here too.
    pub methods: &'static [&'static NativeSpec],
    pub static_methods: &'static [NativeSpec],
    /// The first parameter of each is the class.
    pub class_methods: &'static [NativeSpec],
    pub properties: &'static [PropertySpec],
    /// `__new__`. Its first parameter is the class to create, which can be a subclass.
    /// Without it, programs cannot create such an object.
    pub new: Option<NativeSpec>,
    /// Whether a class can have this type as its base.
    pub can_be_base: bool,
    /// If this is `false`, `__hash__` is `None`.
    pub hashable: bool,
    /// The attributes that `CPython` has and this type does not have yet, with spaces in
    /// between and without those of the base. Reading one says so, instead of raising an
    /// `AttributeError`. A test compares these names with `CPython`.
    pub missing: &'static str,
}

impl TypeSpec {
    /// A type without methods that programs cannot create.
    #[allow(
        clippy::indexing_slicing,
        reason = "this runs in constants only, where a wrong index does not compile"
    )]
    pub const fn built_in(id: TypeId) -> Self {
        Self {
            id,
            name: TypeId::BUILT_IN_NAMES[index_of(id)],
            base: Some(TypeId::OBJECT),
            methods: &[],
            static_methods: &[],
            class_methods: &[],
            properties: &[],
            new: None,
            can_be_base: false,
            hashable: true,
            missing: "",
        }
    }
}

/// An attribute that Rust code computes, such as `(5).real`.
pub struct PropertySpec {
    pub name: &'static str,
    /// Gets `self`.
    pub get: NativeSpec,
    /// Gets `self` and the new value.
    pub set: Option<NativeSpec>,
    /// Whether `CPython` reads a field of the object without a function. Programs see another
    /// type and another error.
    pub is_member: bool,
}

impl PropertySpec {
    pub const fn new(name: &'static str, get: NativeCode, set: Option<NativeCode>) -> Self {
        Self {
            name,
            get: NativeSpec {
                name,
                parameters: Parameters::positional(&["self"]),
                code: get,
            },
            set: match set {
                Some(code) => Some(NativeSpec {
                    name,
                    parameters: Parameters::positional(&["self", "value"]),
                    code,
                }),
                None => None,
            },
            is_member: false,
        }
    }

    /// An attribute that programs cannot change.
    pub const fn member(name: &'static str, get: NativeCode) -> Self {
        Self {
            is_member: true,
            ..Self::new(name, get, None)
        }
    }
}

/// Names with values, in the order in which they were added.
pub struct NameTable {
    table: Table<Value>,
    account: Option<Arc<Interrupt>>,
}

// A class can fail to publish after its namespace is populated. The charge
// follows that namespace into the type table or is refunded on failure.
impl Drop for NameTable {
    fn drop(&mut self) {
        if let Some(account) = &self.account {
            account.release_memory(self.table.owned_bytes());
        }
    }
}

impl NameTable {
    pub const fn new() -> Self {
        Self {
            table: Table::new(),
            account: None,
        }
    }

    pub(crate) fn tracked(account: &Arc<Interrupt>) -> Self {
        Self {
            table: Table::new(),
            account: account.tracks_memory().then(|| Arc::clone(account)),
        }
    }

    fn with_capacity(account: &Arc<Interrupt>, count: usize) -> Result<Self, Raised> {
        let mut names = Self::tracked(account);
        names.table.reserve_in(account, count)?;
        Ok(names)
    }

    /// Returns where a name is. Positions can change when a name is removed, and when one is
    /// added after that. They stay the same when a name only gets another value.
    #[inline]
    pub fn position(&self, name: Symbol) -> Option<usize> {
        let (hash, key) = name_key(name);
        // Every name has another hash, so the first candidate is the right one.
        self.table
            .candidate(hash, &mut Search::new())
            .filter(|&(_, candidate)| candidate == key)
            .map(|(index, _)| index)
    }

    #[inline]
    pub fn get(&self, name: Symbol) -> Option<Value> {
        let (_, _, value) = self.table.entry(self.position(name)?)?;
        Some(value)
    }

    pub fn entry(&self, position: usize) -> Option<(Symbol, Value)> {
        let (_, key, value) = self.table.entry(position)?;
        let number = key.as_small_int().and_then(|key| u32::try_from(key).ok())?;
        Some((Symbol(number), value))
    }

    /// Changes the value of a name or adds it at the end.
    pub fn set(&mut self, name: Symbol, value: Value) -> Result<(), Raised> {
        let _ = self.replace(name, value)?;
        Ok(())
    }

    /// Changes the value of a name or adds it at the end, returning the previous value.
    pub(crate) fn replace(&mut self, name: Symbol, value: Value) -> Result<Option<Value>, Raised> {
        if let Some(position) = self.position(name) {
            let old = self.table.entry(position).map(|(_, _, old)| old);
            self.table.set(position, value);
            return Ok(old);
        }
        let (hash, key) = name_key(name);
        if let Some(account) = &self.account {
            self.table.insert_in(account, hash, key, value)?;
        } else {
            self.table.insert_new(hash, key, value)?;
        }
        Ok(None)
    }

    pub fn remove(&mut self, name: Symbol) -> Option<Value> {
        let (_, value) = self.table.remove_unwatched(self.position(name)?)?;
        Some(value)
    }

    pub fn iter(&self) -> impl Iterator<Item = (Symbol, Value)> {
        let mut from = 0;
        std::iter::from_fn(move || {
            let position = self.table.next_index(from)?;
            from = position.saturating_add(1);
            self.entry(position)
        })
    }
}

fn name_key(name: Symbol) -> (i64, Value) {
    let number = i64::from(name.0);
    // Every `u32` is a small integer.
    (number, Value::small_int(number).unwrap_or(Value::UNSET))
}

/// Cached properties of a type for fast attribute, descriptor and call checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TypeFlags(u32);

impl TypeFlags {
    pub const EMPTY: Self = Self(0);
    /// `__new__` is `object.__new__`.
    pub const HAS_DEFAULT_NEW: Self = Self(1 << 0);
    /// `__init__` is `object.__init__`.
    pub const HAS_DEFAULT_INIT: Self = Self(1 << 1);
    /// `__getattribute__` differs from `object.__getattribute__`.
    pub const HAS_CUSTOM_GETATTRIBUTE: Self = Self(1 << 2);
    /// The type defines or inherits `__getattr__`.
    pub const HAS_GETATTR: Self = Self(1 << 3);
    /// `__setattr__` differs from `object.__setattr__`.
    pub const HAS_CUSTOM_SETATTR: Self = Self(1 << 4);
    /// `__delattr__` differs from `object.__delattr__`.
    pub const HAS_CUSTOM_DELATTR: Self = Self(1 << 5);
    /// Instances are data descriptors (`property`, `__set__` or `__delete__`).
    pub const IS_DATA_DESCRIPTOR: Self = Self(1 << 6);
    /// Instances define `__get__` or are built-in descriptors with `__get__`.
    pub const HAS_GET_DESCRIPTOR: Self = Self(1 << 7);
    /// Instances are callable (`__call__`, or built-in function/method/staticmethod).
    pub const HAS_CALL: Self = Self(1 << 8);
    /// `__hash__` is not `None`.
    pub const HASHABLE: Self = Self(1 << 9);
    /// `__class__` or `__getattribute__` differs from the default.
    pub const HAS_CUSTOM_CLASS: Self = Self(1 << 10);
    /// A non-dunder attribute on this type or a base may be a data descriptor.
    pub const HAS_DATA_DESCRIPTOR_ATTR: Self = Self(1 << 11);

    pub const MATCH_SEQUENCE: Self = Self(1 << 12);
    pub const MATCH_MAPPING: Self = Self(1 << 13);

    // Inherit eligibility from the built-in layout, independent of method overrides.
    const fn for_patterns(layout: TypeId) -> Self {
        match layout {
            TypeId::LIST | TypeId::TUPLE | TypeId::RANGE => Self::MATCH_SEQUENCE,
            TypeId::DICT | TypeId::MAPPING_PROXY => Self::MATCH_MAPPING,
            _ => Self::EMPTY,
        }
    }

    #[inline]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    #[inline]
    pub const fn intersects(self, other: Self) -> bool {
        (self.0 & other.0) != 0
    }

    #[inline]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    #[inline]
    pub const fn difference(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    #[inline]
    pub const fn with(self, flag: Self, enabled: bool) -> Self {
        if enabled {
            self.union(flag)
        } else {
            self.difference(flag)
        }
    }

    #[inline]
    pub const fn has_default_new(self) -> bool {
        self.contains(Self::HAS_DEFAULT_NEW)
    }

    #[inline]
    pub const fn has_call(self) -> bool {
        self.contains(Self::HAS_CALL)
    }

    #[inline]
    pub const fn is_hashable(self) -> bool {
        self.contains(Self::HASHABLE)
    }

    #[inline]
    pub const fn has_default_init(self) -> bool {
        self.contains(Self::HAS_DEFAULT_INIT)
    }

    #[inline]
    pub const fn has_custom_getattribute(self) -> bool {
        self.contains(Self::HAS_CUSTOM_GETATTRIBUTE)
    }

    #[inline]
    pub const fn has_getattr(self) -> bool {
        self.contains(Self::HAS_GETATTR)
    }

    #[inline]
    pub const fn has_custom_setattr(self) -> bool {
        self.contains(Self::HAS_CUSTOM_SETATTR)
    }

    #[inline]
    pub const fn has_custom_delattr(self) -> bool {
        self.contains(Self::HAS_CUSTOM_DELATTR)
    }

    #[inline]
    pub const fn is_data_descriptor(self) -> bool {
        self.contains(Self::IS_DATA_DESCRIPTOR)
    }

    #[inline]
    pub const fn has_get_descriptor(self) -> bool {
        self.contains(Self::HAS_GET_DESCRIPTOR)
    }

    #[inline]
    pub const fn has_custom_class(self) -> bool {
        self.contains(Self::HAS_CUSTOM_CLASS)
    }

    #[inline]
    pub const fn has_data_descriptor_attr(self) -> bool {
        self.contains(Self::HAS_DATA_DESCRIPTOR_ATTR)
    }
}

/// What the engine knows about one type. A class of a program has one too.
pub struct TypeObject {
    pub name: Cow<'static, str>,
    /// The name with the classes and functions around it, if it is another one.
    qualified_name: Option<String>,
    pub bases: Cow<'static, [TypeId]>,
    /// The base whose parts the instances have, see [`Vm::best_base`]. [`TypeId::UNSET`] for
    /// `object`.
    pub base: TypeId,
    /// The classes in which attributes are searched, from the class itself to `object`.
    pub mro: Cow<'static, [TypeId]>,
    pub subclasses: Vec<TypeId>,
    /// Change them only with [`Vm::set_class_attribute`] and
    /// [`Vm::remove_class_attribute`], or the special methods get out of date.
    pub attributes: NameTable,
    /// The built-in type that says which Rust type the instances have and which functions
    /// know them. For a subclass of `list`, it is `list`.
    pub layout: TypeId,
    /// The shape of a new instance, or `None` if instances have no attributes.
    pub root_shape: Option<ShapeId>,
    /// The last class from `base` on that added something to the instances, such as
    /// `__slots__`. An object can only have the parts of two classes if one of them builds on
    /// the other.
    pub solid: TypeId,
    pub instances: InstanceParts,
    pub can_be_base: bool,
    /// Whether this type and every built-in type in its MRO have their attribute tables
    /// populated. Always `true` for user classes; built-in types fill lazily on first use.
    pub(crate) filled: bool,
    /// Cached descriptor, attribute-hook, call and hash flags for fast dispatch and caches.
    pub flags: TypeFlags,
    /// Bit `method.index()` is set when a built-in type has or inherits that special method.
    has_special: u128,
    /// Allocated for user classes only. Built-in types use `has_special`, `attributes` and MRO.
    specials: Option<Box<[Value; Special::COUNT]>>,
}

/// What the instances of a class have besides their contents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InstanceParts {
    /// Whether programs can add any attribute.
    pub has_dict: bool,
    /// Whether `CPython` lets a weak reference point to them.
    pub has_weakref: bool,
}

impl InstanceParts {
    const ALL: Self = Self {
        has_dict: true,
        has_weakref: true,
    };

    const fn of_built_in(id: TypeId) -> Self {
        Self {
            has_dict: ErrorKind::from_type(id).is_some()
                || matches!(
                    id,
                    TypeId::TYPE | TypeId::FUNCTION | TypeId::CLASS_METHOD | TypeId::STATIC_METHOD
                ),
            has_weakref: matches!(
                id,
                TypeId::TYPE | TypeId::FUNCTION | TypeId::SET | TypeId::FROZEN_SET
            ),
        }
    }
}

impl TypeObject {
    const fn new(
        name: Cow<'static, str>,
        bases: Cow<'static, [TypeId]>,
        mro: Cow<'static, [TypeId]>,
        layout: TypeId,
    ) -> Self {
        Self {
            name,
            qualified_name: None,
            bases,
            base: TypeId::OBJECT,
            mro,
            subclasses: Vec::new(),
            attributes: NameTable::new(),
            layout,
            root_shape: None,
            solid: layout,
            instances: InstanceParts::ALL,
            can_be_base: true,
            filled: false,
            flags: TypeFlags::EMPTY,
            has_special: 0,
            specials: None,
        }
    }

    /// The name with the classes and functions around it, such as `Outer.Inner`.
    pub fn qualified_name(&self) -> &str {
        self.qualified_name.as_deref().unwrap_or(&self.name)
    }

    /// The special method that the type has or inherits, or [`Value::UNSET`].
    #[inline]
    pub fn special(&self, method: Special) -> Value {
        if let Some(specials) = self.specials.as_deref() {
            return specials
                .get(method.index())
                .copied()
                .unwrap_or(Value::UNSET);
        }
        self.built_in_own_special(method)
    }

    #[cold]
    #[inline(never)]
    fn built_in_own_special(&self, method: Special) -> Value {
        if (self.has_special & special_bit(method)) == 0 {
            return Value::UNSET;
        }
        if method == Special::Hash && !self.flags.is_hashable() {
            return Value::NONE;
        }
        debug_assert!(self.filled, "the type has no attributes yet");
        if let Some(value) = self.attributes.get(method.symbol()) {
            return value;
        }
        Value::UNSET
    }
}

/// Process-wide static metadata for one built-in type, computed once so [`TypeTable::new`]
/// allocates no per-type names, bases, MROs or method tables.
struct BuiltInMeta {
    bases: [TypeId; 1],
    bases_len: u8,
    mro: Vec<TypeId>,
    subclasses: Vec<TypeId>,
    has_special: u128,
    flags: TypeFlags,
}

impl BuiltInMeta {
    const EMPTY: Self = Self {
        bases: [TypeId::UNSET; 1],
        bases_len: 0,
        mro: Vec::new(),
        subclasses: Vec::new(),
        has_special: 0,
        flags: TypeFlags::EMPTY,
    };

    fn bases(&self) -> &[TypeId] {
        self.bases
            .get(..usize::from(self.bases_len))
            .unwrap_or_default()
    }
}

struct BuiltInTable {
    meta: [BuiltInMeta; TypeId::BUILT_IN_COUNT],
}

fn built_in_table() -> &'static BuiltInTable {
    static TABLE: OnceLock<BuiltInTable> = OnceLock::new();
    TABLE.get_or_init(compute_built_in_table)
}

#[cold]
#[inline(never)]
fn add_special_names(own: &mut u128, specs: &[NativeSpec]) {
    for function in specs {
        if let Some(special) = Special::find(function.name) {
            *own |= special_bit(special);
        }
    }
}

#[cold]
#[inline(never)]
fn compute_built_in_table() -> BuiltInTable {
    let mut own_specials = [0_u128; TypeId::BUILT_IN_COUNT];
    for spec in BUILT_IN_TYPES {
        let mut own = u128::from(!spec.hashable) << Special::Hash.index();
        for &method in spec.methods {
            if let Some(special) = Special::find(method.name) {
                own |= special_bit(special);
            }
        }
        add_special_names(&mut own, spec.static_methods);
        add_special_names(&mut own, spec.class_methods);
        add_special_names(&mut own, spec.new.as_slice());
        for property in spec.properties {
            if let Some(special) = Special::find(property.name) {
                own |= special_bit(special);
            }
        }
        if let Some(slot) = own_specials.get_mut(index_of(spec.id)) {
            *slot = own;
        }
    }
    let mut meta = [BuiltInMeta::EMPTY; TypeId::BUILT_IN_COUNT];
    for spec in BUILT_IN_TYPES {
        if let Some(base) = spec.base
            && let Some(parent) = meta.get_mut(index_of(base))
        {
            parent.subclasses.push(spec.id);
        }
        let Some(entry) = meta.get_mut(index_of(spec.id)) else {
            continue;
        };
        if let Some(base) = spec.base {
            entry.bases = [base];
            entry.bases_len = 1;
        }
        let mut overridden = 0;
        let mut current = Some(*spec);
        while let Some(ancestor) = current {
            entry.mro.push(ancestor.id);
            let mut methods = own_specials
                .get(index_of(ancestor.id))
                .copied()
                .unwrap_or(0);
            if ancestor.id != spec.id {
                methods &= !special_bit(Special::New);
            }
            if ancestor.id != TypeId::OBJECT {
                overridden |= methods;
            }
            entry.has_special |= methods;
            current = ancestor.base.and_then(built_in_spec);
        }
        entry.flags = built_in_flags(spec, overridden, entry.has_special);
    }
    BuiltInTable { meta }
}

/// The types of one engine. A [`TypeId`] is an index into this table.
pub struct TypeTable {
    memory: Memory,
    #[cfg(test)]
    pub(crate) class_limit: usize,
    types: Vec<TypeObject>,
    /// The Python `type` object for each `TypeId`, allocated lazily for unnamed built-ins.
    values: Vec<Cell<Value>>,
    /// Bumped whenever a class attribute change can invalidate an attribute or method cache.
    /// Starts at 1 so an uninitialized cache entry with epoch 0 never matches.
    class_epoch: u64,
}

impl TypeTable {
    /// Creates a table with the built-in types, without allocating their method tables or
    /// unnamed `type` objects.
    pub fn new(account: &Arc<Interrupt>) -> Result<Self, Raised> {
        let table = built_in_table();
        let mut result = Self::empty();
        result.memory.attach(account)?;
        result
            .memory
            .reserve(&mut result.types, TypeId::BUILT_IN_COUNT)?;
        result
            .memory
            .reserve(&mut result.values, TypeId::BUILT_IN_COUNT)?;
        for (spec, meta) in BUILT_IN_TYPES.iter().zip(table.meta.iter()) {
            let mut subclasses = Vec::new();
            result
                .memory
                .reserve(&mut subclasses, meta.subclasses.len())?;
            subclasses.extend_from_slice(&meta.subclasses);
            result.types.push(TypeObject {
                name: Cow::Borrowed(spec.name),
                qualified_name: None,
                bases: Cow::Borrowed(meta.bases()),
                base: spec.base.unwrap_or(TypeId::UNSET),
                mro: Cow::Borrowed(&meta.mro),
                subclasses,
                attributes: NameTable::new(),
                layout: spec.id,
                root_shape: None,
                solid: exception::solid(spec.id, &meta.mro),
                instances: InstanceParts::of_built_in(spec.id),
                can_be_base: spec.can_be_base,
                filled: false,
                flags: meta.flags,
                has_special: meta.has_special,
                specials: None,
            });
            result.values.push(Cell::new(Value::UNSET));
        }
        Ok(result)
    }

    /// The startup tail-call check touches no types.
    pub const fn empty() -> Self {
        Self {
            memory: Memory::new(usize::MAX),
            types: Vec::new(),
            values: Vec::new(),
            #[cfg(test)]
            class_limit: usize::MAX,
            class_epoch: 1,
        }
    }

    /// Monotonic counter that changes when class mutations can invalidate attribute caches.
    #[inline]
    pub const fn class_epoch(&self) -> u64 {
        self.class_epoch
    }

    fn bump_class_epoch(&mut self) {
        self.class_epoch = self.class_epoch.wrapping_add(1).max(1);
    }

    /// Bases are distinct. Reserve every link before adding the first one.
    fn reserve_class(&mut self, bases: &[TypeId]) -> Result<(), Raised> {
        self.memory.reserve(&mut self.types, 1)?;
        self.memory.reserve(&mut self.values, 1)?;
        for &base in bases {
            if let Some(parent) = self.types.get_mut(index_of(base)) {
                self.memory.reserve(&mut parent.subclasses, 1)?;
            }
        }
        Ok(())
    }

    #[cfg(test)]
    fn add_built_in(&mut self, spec: &'static TypeSpec) {
        let mro = match spec.base {
            None => vec![spec.id],
            Some(TypeId::OBJECT) => vec![spec.id, TypeId::OBJECT],
            Some(base) => {
                let mut mro = Vec::with_capacity(3);
                mro.push(spec.id);
                if let Some(object) = self.types.get(index_of(base)) {
                    mro.extend_from_slice(&object.mro);
                }
                mro
            }
        };
        let bases = spec.base.map_or_else(Vec::new, |base| vec![base]);
        self.reserve_class(&bases).unwrap();
        self.memory
            .charge(
                bases
                    .capacity()
                    .strict_add(mro.capacity())
                    .strict_mul(size_of::<TypeId>()),
            )
            .unwrap();
        let object = TypeObject::new(
            Cow::Borrowed(spec.name),
            Cow::Owned(bases),
            Cow::Owned(mro),
            spec.id,
        );
        self.types.push(TypeObject {
            can_be_base: spec.can_be_base,
            filled: true,
            ..object
        });
        self.values.push(Cell::new(Value::UNSET));
    }

    /// Returns a type without a name or methods if `id` is not from this table.
    #[inline]
    pub fn get(&self, id: TypeId) -> &TypeObject {
        const UNKNOWN: &TypeObject = &TypeObject::new(
            Cow::Borrowed(""),
            Cow::Borrowed(&[]),
            Cow::Borrowed(&[]),
            TypeId::UNSET,
        );
        self.types.get(index_of(id)).unwrap_or(UNKNOWN)
    }

    fn get_mut(&mut self, id: TypeId) -> Option<&mut TypeObject> {
        self.types.get_mut(index_of(id))
    }

    #[inline]
    pub(crate) fn value_slot(&self, id: TypeId) -> Option<&Cell<Value>> {
        self.values.get(index_of(id))
    }

    /// The number that the next new class gets.
    pub fn next_id(&self) -> Result<TypeId, Raised> {
        // Exercise exhaustion without allocating all 65,536 types under Miri.
        #[cfg(test)]
        if self.types.len() >= self.class_limit {
            return Err(Raised::memory_error());
        }
        TypeId::from_index(self.types.len())
    }

    /// Says what the instances of a new class have. No instance may exist yet.
    pub fn set_parts(&mut self, id: TypeId, parts: InstanceParts, adds_slots: bool) {
        if let Some(object) = self.get_mut(id) {
            object.instances = parts;
            if adds_slots {
                object.solid = id;
            }
        }
    }

    /// On the first rename the original name becomes the qualified name.
    fn rename(&mut self, id: TypeId, name: &str) -> Result<(), Raised> {
        let object = self.types.get_mut(index_of(id)).ok_or_else(Raised::unset)?;
        let Cow::Owned(current) = &mut object.name else {
            return Err(Raised::unset());
        };
        let old = std::mem::replace(current, copy_name(&mut self.memory, name)?);
        if object.qualified_name.is_none() {
            object.qualified_name = Some(old);
        } else {
            self.memory.release(old.capacity());
        }
        Ok(())
    }

    fn set_qualified_name(&mut self, id: TypeId, name: &str) -> Result<(), Raised> {
        let object = self.types.get_mut(index_of(id)).ok_or_else(Raised::unset)?;
        let name = copy_name(&mut self.memory, name)?;
        if let Some(old) = object.qualified_name.replace(name) {
            self.memory.release(old.capacity());
        }
        Ok(())
    }

    /// Returns an attribute that the type has or inherits, without binding it.
    /// The caller must ensure `id` is filled first, see [`Vm::lookup_type`].
    #[inline]
    pub fn lookup(&self, id: TypeId, name: Symbol) -> Option<Value> {
        let class = self.get(id);
        debug_assert!(class.filled, "the type has no attributes yet");
        if let Some(value) = class.attributes.get(name) {
            return Some(value);
        }
        class
            .mro
            .get(1..)?
            .iter()
            .find_map(|&base| self.get(base).attributes.get(name))
    }

    /// Looks up a special method of a built-in type through its MRO.
    /// The caller must ensure `id` is filled first, see [`Vm::special_value_of`].
    #[cold]
    #[inline(never)]
    pub(crate) fn built_in_special(&self, id: TypeId, method: Special) -> Value {
        let class = self.get(id);
        if (class.has_special & special_bit(method)) == 0 {
            return Value::UNSET;
        }
        if method == Special::Hash && !class.flags.is_hashable() {
            return Value::NONE;
        }
        if method == Special::New {
            // Built-in types never inherit `object.__new__`.
            return class
                .attributes
                .get(method.symbol())
                .unwrap_or(Value::UNSET);
        }
        self.lookup(id, method.symbol()).unwrap_or(Value::UNSET)
    }

    /// Looks up a special method of any type. Built-in types must already be filled if
    /// their method value is needed; prefer [`Vm::special_value_of`] or [`Vm::has_special_of`].
    #[inline]
    pub fn special(&self, id: TypeId, method: Special) -> Value {
        let class = self.get(id);
        if let Some(specials) = class.specials.as_deref() {
            return specials
                .get(method.index())
                .copied()
                .unwrap_or(Value::UNSET);
        }
        if (class.has_special & special_bit(method)) == 0 {
            return Value::UNSET;
        }
        self.built_in_special(id, method)
    }

    /// Returns the user-class special entry if `id` is a user class, or `None` for built-ins.
    #[inline]
    pub(crate) fn user_special(&self, id: TypeId, method: Special) -> Option<Value> {
        self.get(id).specials.as_deref().map(|specials| {
            specials
                .get(method.index())
                .copied()
                .unwrap_or(Value::UNSET)
        })
    }

    /// Whether `id` defines or inherits `method` (even if set to `None`).
    pub fn has_special(&self, id: TypeId, method: Special) -> bool {
        let class = self.get(id);
        if let Some(specials) = class.specials.as_deref() {
            return specials
                .get(method.index())
                .is_some_and(|&entry| entry != Value::UNSET);
        }
        (class.has_special & special_bit(method)) != 0
    }

    /// Computes the cached [`TypeFlags`] of `id` from its layout and special methods.
    #[inline(never)]
    pub(crate) fn compute_flags(&self, id: TypeId) -> TypeFlags {
        let layout = self.get(id).layout;
        let default_new = self.special(TypeId::OBJECT, Special::New);
        let default_init = self.special(TypeId::OBJECT, Special::Init);
        // `type` and `super` have their own ways to find an attribute, and `attribute.rs` knows
        // them. So only a method that differs from the one of the built-in type counts.
        let is_custom =
            |method| !is_built_in(id) && self.special(id, method) != self.special(layout, method);

        let has_default_new = if is_built_in(id) {
            id == TypeId::OBJECT
        } else {
            // A class with other parts can have `object.__new__` too, but that fails.
            let new = self.special(id, Special::New);
            layout == TypeId::OBJECT && new == default_new && new != Value::UNSET
        };
        let has_default_init =
            default_init != Value::UNSET && self.special(id, Special::Init) == default_init;
        let has_custom_getattribute =
            annotations::is_hint(layout) || is_custom(Special::GetAttribute);
        let has_getattr = self.special(id, Special::GetAttr) != Value::UNSET;
        let has_custom_setattr = is_custom(Special::SetAttr);
        let has_custom_delattr = is_custom(Special::DelAttr);
        let is_data_descriptor = matches!(
            layout,
            TypeId::PROPERTY | TypeId::MEMBER_DESCRIPTOR | TypeId::GETSET_DESCRIPTOR
        ) || self.special(id, Special::Set) != Value::UNSET
            || self.special(id, Special::Delete) != Value::UNSET;
        let has_get_descriptor = matches!(
            layout,
            TypeId::FUNCTION
                | TypeId::METHOD_DESCRIPTOR
                | TypeId::PROPERTY
                | TypeId::MEMBER_DESCRIPTOR
                | TypeId::GETSET_DESCRIPTOR
                | TypeId::CLASS_METHOD
                | TypeId::STATIC_METHOD
        ) || self.special(id, Special::Get) != Value::UNSET;
        let has_call = matches!(
            layout,
            TypeId::FUNCTION
                | TypeId::BUILT_IN_FUNCTION
                | TypeId::METHOD_DESCRIPTOR
                | TypeId::BOUND_METHOD
                | TypeId::BUILT_IN_METHOD
                | TypeId::METHOD_WRAPPER
                | TypeId::STATIC_METHOD
        ) || self.special(id, Special::Call) != Value::UNSET;
        let hashable = self.special(id, Special::Hash) != Value::NONE;
        let has_custom_class = has_custom_getattribute
            || (!is_built_in(id)
                && self.special(id, Special::Class)
                    != self.special(TypeId::OBJECT, Special::Class));
        let has_data_descriptor_attr =
            is_built_in(id) || self.get(id).flags.has_data_descriptor_attr();

        TypeFlags::for_patterns(layout)
            .with(TypeFlags::HAS_DEFAULT_NEW, has_default_new)
            .with(TypeFlags::HAS_DEFAULT_INIT, has_default_init)
            .with(TypeFlags::HAS_CUSTOM_GETATTRIBUTE, has_custom_getattribute)
            .with(TypeFlags::HAS_GETATTR, has_getattr)
            .with(TypeFlags::HAS_CUSTOM_SETATTR, has_custom_setattr)
            .with(TypeFlags::HAS_CUSTOM_DELATTR, has_custom_delattr)
            .with(TypeFlags::IS_DATA_DESCRIPTOR, is_data_descriptor)
            .with(TypeFlags::HAS_GET_DESCRIPTOR, has_get_descriptor)
            .with(TypeFlags::HAS_CALL, has_call)
            .with(TypeFlags::HASHABLE, hashable)
            .with(TypeFlags::HAS_CUSTOM_CLASS, has_custom_class)
            .with(
                TypeFlags::HAS_DATA_DESCRIPTOR_ATTR,
                has_data_descriptor_attr,
            )
    }

    /// Every value that belongs to a type. They are roots, because types live as long as
    /// the engine.
    pub fn values(&self) -> impl Iterator<Item = Value> {
        // The special methods are attributes of the type or of a base.
        let attributes = self
            .types
            .iter()
            .filter(|object| object.filled)
            .flat_map(|object| object.attributes.iter().map(|(_, value)| value));
        let type_objects = self
            .values
            .iter()
            .map(Cell::get)
            .filter(|&value| value != Value::UNSET);
        attributes.chain(type_objects)
    }
}

/// Keep the fixed-size lookup table so dispatch can use a single pointer.
fn empty_specials(memory: &mut Memory) -> Result<Box<[Value; Special::COUNT]>, Raised> {
    let mut specials = Vec::new();
    memory.reserve(&mut specials, Special::COUNT)?;
    // Avoid an infallible shrinking allocation when converting to a box.
    if specials.capacity() != Special::COUNT {
        return Err(Raised::memory_error());
    }
    specials.resize(Special::COUNT, Value::UNSET);
    specials
        .into_boxed_slice()
        .try_into()
        .map_err(|_| Raised::unset())
}

fn copy_name(memory: &mut Memory, name: &str) -> Result<String, Raised> {
    let mut bytes = Vec::new();
    memory.reserve(&mut bytes, name.len())?;
    bytes.extend_from_slice(name.as_bytes());
    String::from_utf8(bytes).map_err(|_| Raised::unset())
}

/// A class that [`Vm::publish_class`] creates.
pub struct NewClass {
    pub name: String,
    pub bases: Vec<TypeId>,
    /// The method resolution order without the class itself, which has no id yet.
    pub mro: Vec<TypeId>,
    pub metaclass: TypeId,
    pub attributes: NameTable,
}

/// Creating and changing types.
impl Vm {
    /// Registers the named built-in types in Python. Their attribute tables and the
    /// remaining built-in `type` objects are created lazily on first use.
    pub fn set_up_types(&mut self) -> Result<(), Raised> {
        self.shapes
            .prepare(&Arc::clone(self.interrupt()), ErrorKind::ALL.len())?;
        for &kind in ErrorKind::ALL {
            let id = kind.type_id();
            if let Some(class) = self.types.get_mut(id) {
                class.root_shape = Some(self.shapes.push_root());
            }
        }
        for &id in NAMED_TYPES {
            let value = self.try_type_value(id)?;
            let name = TypeId::BUILT_IN_NAMES
                .get(index_of(id))
                .copied()
                .ok_or_else(Raised::unset)?;
            let name = self.intern(name)?;
            self.interpreter.set_built_in(name, value)?;
        }
        Ok(())
    }

    /// Returns the Python `type` object for `id`, allocating it on first use.
    pub fn try_type_value(&self, id: TypeId) -> Result<Value, Raised> {
        let Some(slot) = self.types.value_slot(id) else {
            return Ok(Value::UNSET);
        };
        let value = slot.get();
        if value != Value::UNSET {
            return Ok(value);
        }
        self.alloc_type_value(id, slot)
    }

    #[cold]
    #[inline(never)]
    fn alloc_type_value(&self, id: TypeId, slot: &Cell<Value>) -> Result<Value, Raised> {
        let value = if id == TypeId::BUILT_IN_METHOD {
            // Programs see one type for functions with and without an object.
            self.try_type_value(TypeId::BUILT_IN_FUNCTION)?
        } else {
            self.heap.try_alloc(Type { id })?
        };
        slot.set(value);
        Ok(value)
    }

    /// Looks up an attribute on `id` or its bases, filling built-in types on first use.
    #[inline]
    pub fn lookup_type(&mut self, id: TypeId, name: Symbol) -> Result<MaybeValue, Raised> {
        if is_built_in(id) && !self.types.get(id).filled {
            self.ensure_mro_filled(id)?;
        }
        Ok(MaybeValue::from_option(self.types.lookup(id, name)))
    }

    /// Returns the special method of `id`, filling built-in types only when needed.
    pub fn special_value_of(&mut self, id: TypeId, method: Special) -> Result<Value, Raised> {
        let class = self.types.get(id);
        if let Some(specials) = class.specials.as_deref() {
            return Ok(specials
                .get(method.index())
                .copied()
                .unwrap_or(Value::UNSET));
        }
        if (class.has_special & special_bit(method)) == 0 {
            return Ok(Value::UNSET);
        }
        self.built_in_special_value(id, method)
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn built_in_special_value(
        &mut self,
        id: TypeId,
        method: Special,
    ) -> Result<Value, Raised> {
        let class = self.types.get(id);
        if (class.has_special & special_bit(method)) == 0 {
            return Ok(Value::UNSET);
        }
        if method == Special::Hash && !class.flags.is_hashable() {
            return Ok(Value::NONE);
        }
        if !class.filled {
            self.ensure_mro_filled(id)?;
        }
        Ok(self.types.built_in_special(id, method))
    }

    /// Populates the attribute tables of every unfilled built-in type in `id`'s MRO.
    /// Bases are filled before subclasses so `filled == true` implies every ancestor in
    /// `mro` is also filled, even if an allocation fails partway through.
    #[cold]
    #[inline(never)]
    pub fn ensure_mro_filled(&mut self, id: TypeId) -> Result<(), Raised> {
        for index in (0..self.types.get(id).mro.len()).rev() {
            if let Some(&class) = self.types.get(id).mro.get(index) {
                self.fill_built_in(class)?;
            }
        }
        Ok(())
    }

    fn fill_built_in(&mut self, id: TypeId) -> Result<(), Raised> {
        if is_built_in(id)
            && !self.types.get(id).filled
            && let Some(&spec) = BUILT_IN_TYPES.get(index_of(id))
        {
            self.fill_type(spec)?;
        }
        Ok(())
    }

    /// Adds a type that is not in [`BUILT_IN_TYPES`]. Its number must be the next one.
    #[cfg(test)]
    pub fn add_test_type(&mut self, spec: &'static TypeSpec) {
        assert_eq!(index_of(spec.id), self.types.types.len());
        self.types.add_built_in(spec);
        self.fill_type(spec).unwrap();
        if let Some(base) = spec.base.and_then(|base| self.types.get_mut(base)) {
            base.subclasses.push(spec.id);
        }
        // The functions in the files of the types do not know this one.
        self.types.get_mut(spec.id).unwrap().layout = TypeId::OBJECT;
        self.ensure_mro_filled(spec.id).unwrap();
        let specials = empty_specials(&mut self.types.memory).unwrap();
        self.find_specials(spec.id, specials);
        let value = self.try_type_value(spec.id).unwrap();
        let name = self.intern(spec.name).unwrap();
        self.interpreter.set_built_in(name, value).unwrap();
    }

    /// Populates the attributes of a built-in type in [`TypeSpec`] declaration order.
    fn fill_type(&mut self, spec: &'static TypeSpec) -> Result<(), Raised> {
        let id = spec.id;
        let count = spec
            .methods
            .len()
            .saturating_add(spec.static_methods.len())
            .saturating_add(spec.class_methods.len())
            .saturating_add(usize::from(spec.new.is_some()))
            .saturating_add(spec.properties.len())
            .saturating_add(usize::from(!spec.hashable));
        let mut attributes = NameTable::with_capacity(self.interrupt(), count)?;
        for &method in spec.methods {
            let function = NativeFunction {
                function: method,
                kind: NativeKind::Method(id),
            };
            let value = self
                .heap
                .try_alloc_with_type(function, TypeId::METHOD_DESCRIPTOR)?;
            let name = self.intern(method.name)?;
            attributes.set(name, value)?;
        }
        let functions = [
            (spec.static_methods, NativeKind::StaticMethod(id)),
            (spec.class_methods, NativeKind::ClassMethod(id)),
            (spec.new.as_slice(), NativeKind::StaticMethod(id)),
        ];
        for (specs, kind) in functions {
            for function in specs {
                let value = self.heap.try_alloc(NativeFunction { function, kind })?;
                let name = self.intern(function.name)?;
                attributes.set(name, value)?;
            }
        }
        for property in spec.properties {
            let value = self.computed(id, property)?;
            let name = self.intern(property.name)?;
            attributes.set(name, value)?;
        }
        if !spec.hashable {
            attributes.set(Special::Hash.symbol(), Value::NONE)?;
        }
        if let Some(object) = self.types.get_mut(id) {
            object.attributes = attributes;
            object.filled = true;
        }
        Ok(())
    }

    /// Creates the descriptor of an attribute that Rust code computes.
    pub fn computed(&self, class: TypeId, spec: &'static PropertySpec) -> Result<Value, Raised> {
        let id = if spec.is_member {
            TypeId::MEMBER_DESCRIPTOR
        } else {
            TypeId::GETSET_DESCRIPTOR
        };
        let member = Member::Computed(spec);
        self.heap
            .try_alloc_with_type(MemberDescriptor { class, member }, id)
    }

    /// Creates the descriptor of a name in the `__slots__` of a class. The value is an
    /// attribute with a name of its own, because each class has its own slot for a name.
    pub fn slot(&mut self, class: TypeId, name: Symbol) -> Result<Value, Raised> {
        let text = self.symbol_name(name);
        let place = format!("{}{} {text}", proxy::HIDDEN, class.0);
        let place = self.intern(&place)?;
        let member = Member::Slot { name, place };
        self.heap.try_alloc(MemberDescriptor { class, member })
    }

    /// Test fixtures supply buffers that did not come from the class builder.
    #[cfg(test)]
    pub fn add_class(&mut self, class: NewClass) -> Result<TypeId, Raised> {
        let mut pending = self.types.memory.staging();
        pending.charge(class.name.capacity())?;
        pending.charge(class.bases.capacity().strict_mul(size_of::<TypeId>()))?;
        pending.charge(class.mro.capacity().strict_mul(size_of::<TypeId>()))?;
        self.publish_class(class, None, pending)
    }

    /// The builder has checked the bases and staged the owned names, bases and MRO.
    /// Keep charges for spare table slots even when a later allocation fails.
    fn publish_class(
        &mut self,
        class: NewClass,
        qualified_name: Option<String>,
        mut pending: Memory,
    ) -> Result<TypeId, Raised> {
        let id = self.types.next_id()?;
        let base = self.best_base(&class.bases)?;
        // Filling a base can fail while interning its names. Do it before publishing
        // the subclass in either the type table or a base's list of subclasses.
        for &ancestor in class.mro.iter().rev() {
            self.fill_built_in(ancestor)?;
        }
        let TypeObject { layout, solid, .. } = *self.types.get(base);
        let mut mro = class.mro;
        pending.reserve(&mut mro, 1)?;
        mro.insert(0, id);
        let specials = empty_specials(&mut pending)?;
        self.types.reserve_class(&class.bases)?;
        self.shapes.reserve_root()?;
        let value = self.try_alloc_as(Type { id }, class.metaclass)?;
        self.types.memory.commit(pending)?;

        // No fallible work remains. Publish the ID, root shape and subclass links together.
        for &base in &class.bases {
            if let Some(base) = self.types.get_mut(base) {
                base.subclasses.push(id);
            }
        }
        let object = TypeObject::new(
            Cow::Owned(class.name),
            Cow::Owned(class.bases),
            Cow::Owned(mro),
            layout,
        );
        self.types.types.push(TypeObject {
            attributes: class.attributes,
            qualified_name,
            base,
            solid,
            root_shape: Some(self.shapes.push_root()),
            filled: true,
            ..object
        });
        self.types.values.push(Cell::new(value));
        self.find_specials(id, specials);
        Ok(id)
    }

    /// Changes or adds an attribute of a class, also for all its subclasses.
    pub fn set_class_attribute(
        &mut self,
        id: TypeId,
        name: Symbol,
        value: Value,
    ) -> Result<(), Raised> {
        let Some(object) = self.types.get_mut(id) else {
            return Ok(());
        };
        let old = object.attributes.replace(name, value)?;
        let is_special = Special::from_symbol(name).is_some();
        // Keep caches alive when replacing plain class data like `Counter.total += 1`.
        let invalidates = old.is_none()
            || is_special
            || old.is_some_and(|old| self.is_cached_class_value(old))
            || self.is_cached_class_value(value);
        if invalidates {
            self.types.bump_class_epoch();
        }
        if is_special {
            self.update_special(id, name);
        }
        if self.may_be_data_descriptor(name, value) {
            self.mark_data_descriptor_attr(id);
        } else if old.is_some_and(|old| self.may_be_data_descriptor(name, old)) {
            self.refresh_data_descriptor_attr(id);
        }
        Ok(())
    }

    /// Whether storing or replacing `value` on a class can affect cached attribute lookups.
    fn is_cached_class_value(&self, value: Value) -> bool {
        let id = self.type_of(value);
        if matches!(id, TypeId::FUNCTION | TypeId::BUILT_IN_FUNCTION) {
            return true;
        }
        self.type_object(id)
            .flags
            .intersects(TypeFlags::HAS_GET_DESCRIPTOR.union(TypeFlags::IS_DATA_DESCRIPTOR))
    }

    /// Removes an attribute of a class, or returns `None` if the class itself does not
    /// have it.
    pub fn remove_class_attribute(&mut self, id: TypeId, name: Symbol) -> Option<Value> {
        let removed = self.types.get_mut(id)?.attributes.remove(name)?;
        self.types.bump_class_epoch();
        self.update_special(id, name);
        if self.may_be_data_descriptor(name, removed) {
            self.refresh_data_descriptor_attr(id);
        }
        Some(removed)
    }

    /// Whether a non-dunder class attribute is a data descriptor or a user-class object that
    /// could gain `__set__` or `__delete__` later.
    fn may_be_data_descriptor(&self, name: Symbol, value: Value) -> bool {
        if self.symbol_name(name).starts_with("__") {
            return false;
        }
        let id = self.type_of(value);
        !is_built_in(id) || self.type_object(id).flags.is_data_descriptor()
    }

    /// Computes [`TypeFlags::HAS_DATA_DESCRIPTOR_ATTR`] for `id` from its MRO.
    fn compute_has_data_descriptor_attr(&self, id: TypeId) -> bool {
        if is_built_in(id) {
            return true;
        }
        self.types.get(id).mro.iter().any(|&class| {
            if class == TypeId::OBJECT {
                return false;
            }
            if is_built_in(class) {
                return true;
            }
            self.types
                .get(class)
                .attributes
                .iter()
                .any(|(name, value)| self.may_be_data_descriptor(name, value))
        })
    }

    /// Marks `id` and all its subclasses as potentially having a non-dunder data descriptor.
    fn mark_data_descriptor_attr(&mut self, id: TypeId) {
        let mut stack = vec![id];
        while let Some(class) = stack.pop() {
            let Some(object) = self.types.get_mut(class) else {
                continue;
            };
            if object.flags.has_data_descriptor_attr() {
                continue;
            }
            object.flags = object.flags.union(TypeFlags::HAS_DATA_DESCRIPTOR_ATTR);
            stack.extend_from_slice(&object.subclasses);
        }
    }

    /// Recomputes [`TypeFlags::HAS_DATA_DESCRIPTOR_ATTR`] for `id` and all its subclasses.
    fn refresh_data_descriptor_attr(&mut self, id: TypeId) {
        let mut seen = vec![false; self.types.types.len()];
        let mut stack = vec![id];
        while let Some(class) = stack.pop() {
            let Some(visited) = seen.get_mut(index_of(class)) else {
                continue;
            };
            if std::mem::replace(visited, true) {
                continue;
            }
            let has_desc = self.compute_has_data_descriptor_attr(class);
            if let Some(object) = self.types.get_mut(class) {
                object.flags = object
                    .flags
                    .with(TypeFlags::HAS_DATA_DESCRIPTOR_ATTR, has_desc);
                stack.extend_from_slice(&object.subclasses);
            }
        }
    }

    /// Fills the boxed special-method table of a new user class.
    fn find_specials(&mut self, id: TypeId, mut specials: Box<[Value; Special::COUNT]>) {
        let object = self.types.get(id);
        // The classes in front of the list win, so they come last.
        for &class in object.mro.iter().rev() {
            for (name, value) in self.types.get(class).attributes.iter() {
                let special = Special::from_symbol(name);
                if let Some(entry) = special.and_then(|name| specials.get_mut(name.index())) {
                    *entry = value;
                }
            }
        }
        if let Some(object) = self.types.get_mut(id) {
            object.specials = Some(specials);
        }
        // This one has an additional rule and also updates `flags`.
        self.find_special(id, Special::New);
        let has_desc = self.compute_has_data_descriptor_attr(id);
        if let Some(object) = self.types.get_mut(id) {
            object.flags = object
                .flags
                .with(TypeFlags::HAS_DATA_DESCRIPTOR_ATTR, has_desc);
        }
    }

    /// Looks up a special method again.
    fn find_special(&mut self, id: TypeId, special: Special) {
        let value = self.types.lookup(id, special.symbol());
        let mut value = value.unwrap_or(Value::UNSET);
        let default_new = self.types.lookup(TypeId::OBJECT, Special::New.symbol());
        let is_default_new = special == Special::New && Some(value) == default_new;
        if is_default_new && is_built_in(id) && id != TypeId::OBJECT {
            // `object.__new__` cannot create an object with the parts of this type.
            value = Value::UNSET;
        }
        if special == Special::New
            && !is_built_in(id)
            && self.special_of(self.types.get(id).base, Special::New) != value
            && self.is_built_in_new(value)
        {
            // `__new__ = object.__new__` in a class changes nothing: `CPython` keeps the function
            // of the base, unless that is written in Python.
            let inherited = self.special_of(self.types.get(id).base, Special::New);
            if self.is_built_in_new(inherited) {
                value = inherited;
            }
        }
        let Some(object) = self.types.get_mut(id) else {
            return;
        };
        if let Some(entry) = object
            .specials
            .as_deref_mut()
            .and_then(|specials| specials.get_mut(special.index()))
        {
            *entry = value;
        }
        let flags = self.types.compute_flags(id);
        if let Some(object) = self.types.get_mut(id) {
            object.flags = flags;
        }
    }

    fn is_built_in_new(&self, value: Value) -> bool {
        self.heap
            .get::<NativeFunction>(value)
            .is_some_and(|new| match new.kind {
                NativeKind::StaticMethod(id) => built_in_spec(id)
                    .and_then(|spec| spec.new.as_ref())
                    .is_some_and(|own| std::ptr::eq(own, new.function)),
                _ => false,
            })
    }

    /// Updates the tables of a class and of its subclasses.
    fn update_special(&mut self, id: TypeId, name: Symbol) {
        let Some(special) = Special::from_symbol(name) else {
            return;
        };
        self.find_special(id, special);
        if self.types.get(id).subclasses.is_empty() {
            return;
        }
        // A class can have several bases, so there can be many ways to the same subclass.
        let mut is_known = vec![false; self.types.types.len()];
        let mut classes = self.types.get(id).subclasses.clone();
        while let Some(id) = classes.pop() {
            let Some(is_known) = is_known.get_mut(index_of(id)) else {
                continue;
            };
            let object = self.types.get(id);
            // A class with its own entry hides the change from its subclasses. A class whose
            // entry stays the same does not: with several bases, a subclass can have found
            // another entry in between.
            if std::mem::replace(is_known, true) || object.attributes.get(name).is_some() {
                continue;
            }
            classes.extend(&object.subclasses);
            self.find_special(id, special);
        }
    }

    /// The built-in type whose functions know the value, see [`TypeObject::layout`].
    #[inline]
    pub fn layout_of(&self, value: Value) -> TypeId {
        let id = self.type_of(value);
        if is_built_in(id) {
            return id;
        }
        self.type_object(id).layout
    }
}

#[inline]
const fn special_bit(method: Special) -> u128 {
    1_u128 << method.index()
}

/// Computes [`TypeFlags`] for a built-in type from its spec and special-method bitmasks
/// without probing attribute tables during startup.
fn built_in_flags(spec: &TypeSpec, overridden: u128, has_special: u128) -> TypeFlags {
    let id = spec.id;
    let has_default_new = id == TypeId::OBJECT;
    let has_default_init = (overridden & special_bit(Special::Init)) == 0;
    let has_getattr = (has_special & special_bit(Special::GetAttr)) != 0;
    let is_data_descriptor =
        matches!(
            id,
            TypeId::PROPERTY | TypeId::MEMBER_DESCRIPTOR | TypeId::GETSET_DESCRIPTOR
        ) || (has_special & (special_bit(Special::Set) | special_bit(Special::Delete))) != 0;
    let has_get_descriptor = matches!(
        id,
        TypeId::FUNCTION
            | TypeId::METHOD_DESCRIPTOR
            | TypeId::PROPERTY
            | TypeId::MEMBER_DESCRIPTOR
            | TypeId::GETSET_DESCRIPTOR
            | TypeId::CLASS_METHOD
            | TypeId::STATIC_METHOD
    ) || (has_special & special_bit(Special::Get)) != 0;
    let has_call = matches!(
        id,
        TypeId::FUNCTION
            | TypeId::BUILT_IN_FUNCTION
            | TypeId::METHOD_DESCRIPTOR
            | TypeId::BOUND_METHOD
            | TypeId::BUILT_IN_METHOD
            | TypeId::METHOD_WRAPPER
            | TypeId::STATIC_METHOD
    ) || (has_special & special_bit(Special::Call)) != 0;
    TypeFlags::for_patterns(id)
        .with(TypeFlags::HAS_DEFAULT_NEW, has_default_new)
        .with(TypeFlags::HAS_DEFAULT_INIT, has_default_init)
        .with(TypeFlags::HAS_CUSTOM_GETATTRIBUTE, annotations::is_hint(id))
        .with(TypeFlags::HAS_CUSTOM_CLASS, annotations::is_hint(id))
        .with(TypeFlags::HAS_GETATTR, has_getattr)
        .with(TypeFlags::IS_DATA_DESCRIPTOR, is_data_descriptor)
        .with(TypeFlags::HAS_GET_DESCRIPTOR, has_get_descriptor)
        .with(TypeFlags::HAS_CALL, has_call)
        .with(TypeFlags::HASHABLE, spec.hashable)
        .with(TypeFlags::HAS_DATA_DESCRIPTOR_ATTR, true)
}

/// Whether this is an exact built-in type. Programs cannot change these.
#[inline]
pub const fn is_built_in(id: TypeId) -> bool {
    index_of(id) < TypeId::BUILT_IN_COUNT
}

/// The static specification of a built-in type.
#[inline]
pub fn built_in_spec(id: TypeId) -> Option<&'static TypeSpec> {
    BUILT_IN_TYPES.get(index_of(id)).copied()
}

/// The names in [`TypeSpec::missing`]. A class of a program has none.
pub fn missing_names(id: TypeId) -> impl Iterator<Item = &'static str> {
    let spec = BUILT_IN_TYPES.get(index_of(id));
    spec.map_or("", |spec| spec.missing)
        .split_ascii_whitespace()
}

/// Whether `CPython` has the attribute on exactly this type and Kringel does not.
pub fn is_missing(id: TypeId, name: &str) -> bool {
    // Many programs look for names that an object does not have. Every object has this
    // type as a base, and it has only names of this kind.
    if id == TypeId::OBJECT && !name.starts_with("__") {
        return false;
    }
    missing_names(id).any(|missing| missing == name)
}

/// The position of a type in the table.
#[allow(clippy::as_conversions, reason = "a `const fn` cannot call `from`")]
const fn index_of(id: TypeId) -> usize {
    id.0 as usize
}

/// In the order of their ids.
macro_rules! built_in_types {
    ([$($spec:expr,)+] $($name:ident = $id:ident : $parent:ident,)+) => {
        static BUILT_IN_TYPES: &[&TypeSpec] = &[
            $($spec,)+
            $(&exception::spec(TypeId::$id, TypeId::$parent),)+
        ];
    };
}

crate::error::exceptions!(built_in_types! {
    &none::UNSET,
    &none::TYPE,
    &bool::TYPE,
    &int::TYPE,
    &str::TYPE,
    &function::TYPE,
    &function::BUILT_IN_FUNCTION,
    &none::ELLIPSIS,
    &none::NOT_IMPLEMENTED,
    &class::OBJECT,
    &class::TYPE,
    &float::TYPE,
    &bytes::TYPE,
    &list::TYPE,
    &tuple::TYPE,
    &range::TYPE,
    &slice::TYPE,
    &dict::TYPE,
    &set::TYPE,
    &set::FROZEN_SET,
    &dict::KEYS,
    &dict::VALUES,
    &dict::ITEMS,
    &iterators::LIST_ITERATOR,
    &iterators::LIST_REVERSE_ITERATOR,
    &iterators::TUPLE_ITERATOR,
    &iterators::RANGE_ITERATOR,
    &iterators::LONG_RANGE_ITERATOR,
    &iterators::STR_ITERATOR,
    &iterators::BYTES_ITERATOR,
    &iterators::DICT_KEY_ITERATOR,
    &iterators::DICT_VALUE_ITERATOR,
    &iterators::DICT_ITEM_ITERATOR,
    &iterators::DICT_REVERSE_KEY_ITERATOR,
    &iterators::DICT_REVERSE_VALUE_ITERATOR,
    &iterators::DICT_REVERSE_ITEM_ITERATOR,
    &iterators::SET_ITERATOR,
    &iterators::SEQUENCE_ITERATOR,
    &iterators::CALLABLE_ITERATOR,
    &iterators::REVERSED,
    &iterators::ENUMERATE,
    &iterators::ZIP,
    &iterators::MAP,
    &iterators::FILTER,
    &function::CELL,
    &function::BOUND_METHOD,
    &function::METHOD_DESCRIPTOR,
    &descriptor::PROPERTY,
    &descriptor::CLASS_METHOD,
    &descriptor::STATIC_METHOD,
    &super_type::SUPER,
    &proxy::MAPPING_PROXY,
    &function::MEMBER_DESCRIPTOR,
    &function::GETSET_DESCRIPTOR,
    &function::BUILT_IN_METHOD,
    &function::METHOD_WRAPPER,
    &exception::TRACEBACK,
    &annotations::UNION,
    &annotations::GENERIC_ALIAS,
    &generator::TYPE,
    &module::TYPE,
    &coroutine::TYPE,
    &coroutine::WRAPPER,
    &function::HOST_FUNCTION,
    &code::TYPE,
});

const _: () = assert!(BUILT_IN_TYPES.len() == TypeId::BUILT_IN_COUNT);

/// The types that have a name in every program.
const NAMED_TYPES: &[TypeId] = &[
    TypeId::BOOL,
    TypeId::INT,
    TypeId::STR,
    TypeId::OBJECT,
    TypeId::TYPE,
    TypeId::FLOAT,
    TypeId::BYTES,
    TypeId::LIST,
    TypeId::TUPLE,
    TypeId::RANGE,
    TypeId::SLICE,
    TypeId::DICT,
    TypeId::SET,
    TypeId::FROZEN_SET,
    TypeId::REVERSED,
    TypeId::ENUMERATE,
    TypeId::ZIP,
    TypeId::MAP,
    TypeId::FILTER,
    TypeId::PROPERTY,
    TypeId::CLASS_METHOD,
    TypeId::STATIC_METHOD,
    TypeId::SUPER,
];

#[cfg(test)]
mod class_budget {
    use super::*;
    use crate::Engine;

    fn table_bytes(table: &TypeTable) -> usize {
        let links: usize = table
            .types
            .iter()
            .map(|class| class.subclasses.capacity())
            .sum();
        table
            .types
            .capacity()
            .strict_mul(size_of::<TypeObject>())
            .strict_add(table.values.capacity().strict_mul(size_of::<Cell<Value>>()))
            .strict_add(links.strict_mul(size_of::<TypeId>()))
    }

    fn simple_class(name: &str) -> NewClass {
        NewClass {
            name: name.into(),
            bases: vec![TypeId::OBJECT],
            mro: vec![TypeId::OBJECT],
            metaclass: TypeId::TYPE,
            attributes: NameTable::new(),
        }
    }

    #[test]
    fn setup_charges_each_engine_for_its_tables_and_subclass_lists() {
        let account = Arc::new(Interrupt::with_memory_limit(usize::MAX - 1));
        let table = TypeTable::new(&account).unwrap();
        let bytes = table_bytes(&table);
        assert_eq!(account.retained(), bytes);
        let short = Arc::new(Interrupt::with_memory_limit(bytes.checked_sub(1).unwrap()));
        assert!(matches!(TypeTable::new(&short), Err(Raised::Stopped)));
        assert_eq!(short.retained(), 0);
        assert_eq!(account.retained(), bytes);
        drop(table);
        assert_eq!(account.retained(), 0);
    }

    #[test]
    fn denied_table_growth_refunds_staged_class_and_keeps_id_and_links() {
        let limit = 1 << 24;
        let mut vm = Vm::try_new(Engine::builder().options, limit).unwrap();
        vm.ensure_mro_filled(TypeId::OBJECT).unwrap();
        let account = Arc::clone(vm.interrupt());
        let next = vm.types.next_id().unwrap();
        let before = account.retained();
        // Enough to stage the class, too little to grow the full table.
        let held = limit
            .strict_sub(before)
            .strict_sub(size_of::<[Value; Special::COUNT]>() + 64);
        account.charge_memory(held).unwrap();
        assert_eq!(vm.add_class(simple_class("C")), Err(Raised::Stopped));
        assert!(account.take_memory_denial());
        account.release_memory(held);
        assert_eq!(account.retained(), before);
        assert_eq!(vm.types.next_id(), Ok(next));
        assert!(!vm.types.get(TypeId::OBJECT).subclasses.contains(&next));
        assert_eq!(vm.add_class(simple_class("C")), Ok(next));
        assert_eq!(vm.types.get(TypeId::OBJECT).subclasses.last(), Some(&next));

        // A one-byte name, one base, two MRO slots and the special-method table.
        let owned = 1 + 3 * size_of::<TypeId>() + size_of::<[Value; Special::COUNT]>();
        assert_eq!(vm.types.memory.used(), table_bytes(&vm.types) + owned);
    }

    #[test]
    fn denied_second_link_keeps_only_the_first_lists_spare_capacity() {
        let limit = 1 << 24;
        let mut vm = Vm::try_new(Engine::builder().options, limit).unwrap();
        let first = vm.add_class(simple_class("A")).unwrap();
        let second = vm.add_class(simple_class("B")).unwrap();
        let next = vm.types.next_id().unwrap();
        let child = || {
            let mut mro = Vec::with_capacity(4);
            mro.extend([first, second, TypeId::OBJECT]);
            NewClass {
                name: "C".into(),
                bases: vec![first, second],
                mro,
                metaclass: TypeId::TYPE,
                attributes: NameTable::new(),
            }
        };
        let account = Arc::clone(vm.interrupt());
        let before = account.retained();
        // Two bases, four MRO slots and room for one subclass link.
        let available = 1 + 7 * size_of::<TypeId>() + size_of::<[Value; Special::COUNT]>();
        let held = limit.strict_sub(before).strict_sub(available);
        account.charge_memory(held).unwrap();
        assert_eq!(vm.add_class(child()), Err(Raised::Stopped));
        assert!(account.take_memory_denial());
        account.release_memory(held);
        assert_eq!(account.retained(), before + size_of::<TypeId>());
        assert_eq!(vm.types.get(first).subclasses.capacity(), 1);
        assert_eq!(vm.types.get(second).subclasses.capacity(), 0);
        assert_eq!(vm.types.get(first).subclasses, []);
        assert_eq!(vm.add_class(child()), Ok(next));
        for parent in [first, second] {
            assert_eq!(vm.types.get(parent).subclasses, [next]);
        }
    }

    #[test]
    fn rename_keeps_the_original_qualified_name_and_refunds_replaced_buffers() {
        let limit = 1 << 24;
        let mut vm = Vm::try_new(Engine::builder().options, limit).unwrap();
        let id = vm.add_class(simple_class("Old")).unwrap();
        let account = Arc::clone(vm.interrupt());
        let before = account.retained();
        vm.types.rename(id, "First").unwrap();
        assert_eq!(vm.types.get(id).qualified_name(), "Old");
        assert_eq!(account.retained(), before + 5);
        let held = limit.strict_sub(account.retained()).strict_sub(2);
        account.charge_memory(held).unwrap();
        assert_eq!(vm.types.rename(id, "New"), Err(Raised::Stopped));
        assert!(account.take_memory_denial());
        assert_eq!(vm.types.get(id).name, "First");
        assert_eq!(vm.types.set_qualified_name(id, "New"), Err(Raised::Stopped));
        assert!(account.take_memory_denial());
        assert_eq!(vm.types.get(id).qualified_name(), "Old");
        account.release_memory(held);
        vm.types.rename(id, "New").unwrap();
        vm.types.set_qualified_name(id, "Q").unwrap();
        assert_eq!(account.retained(), before + 1);
    }
}
