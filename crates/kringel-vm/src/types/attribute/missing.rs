//! The attributes of built-in types that Python 3.12 has and Kringel does not have yet.
//!
//! Reading one of them raises an error that says so, instead of an `AttributeError`. Remove
//! a name here when its type gets the attribute. A test compares this list with `CPython`.

use crate::heap::TypeId;

/// The missing names of each type, without those of its bases.
const MISSING: &[(TypeId, &str)] = &[
    (
        TypeId::INT,
        "__abs__ __ceil__ __divmod__ __floor__ __getnewargs__ __rdivmod__ __round__ __trunc__ \
         as_integer_ratio bit_count bit_length conjugate denominator from_bytes imag \
         is_integer numerator real to_bytes",
    ),
    (
        TypeId::STR,
        "__getnewargs__ capitalize casefold center count encode endswith expandtabs find \
         format format_map index isalnum isalpha isascii isdecimal isdigit isidentifier \
         islower isnumeric isprintable isspace istitle isupper join ljust lower lstrip \
         maketrans partition removeprefix removesuffix replace rfind rindex rjust rpartition \
         rsplit rstrip split splitlines startswith strip swapcase title translate upper zfill",
    ),
    (
        TypeId::FUNCTION,
        "__builtins__ __call__ __code__ __get__ __globals__ __type_params__",
    ),
    (
        TypeId::BUILT_IN_FUNCTION,
        "__call__ __module__ __self__ __text_signature__",
    ),
    (TypeId::NOT_IMPLEMENTED, "__bool__"),
    (
        TypeId::OBJECT,
        "__delattr__ __dir__ __doc__ __ge__ __getattribute__ __getstate__ __gt__ \
         __init_subclass__ __le__ __lt__ __reduce__ __reduce_ex__ __setattr__ __sizeof__ \
         __subclasshook__",
    ),
    (
        TypeId::TYPE,
        "__annotations__ __base__ __basicsize__ __dict__ __dictoffset__ __flags__ \
         __instancecheck__ __itemsize__ __module__ __or__ __prepare__ __ror__ \
         __subclasscheck__ __subclasses__ __text_signature__ __type_params__ \
         __weakrefoffset__ mro",
    ),
    (
        TypeId::FLOAT,
        "__abs__ __add__ __ceil__ __divmod__ __floor__ __floordiv__ __getformat__ \
         __getnewargs__ __mod__ __mul__ __neg__ __pos__ __pow__ __radd__ __rdivmod__ \
         __rfloordiv__ __rmod__ __rmul__ __round__ __rpow__ __rsub__ __rtruediv__ __sub__ \
         __truediv__ __trunc__ as_integer_ratio conjugate fromhex hex imag is_integer real",
    ),
    (
        TypeId::BYTES,
        "__buffer__ __bytes__ __getnewargs__ capitalize center count decode endswith \
         expandtabs find fromhex hex index isalnum isalpha isascii isdigit islower isspace \
         istitle isupper join ljust lower lstrip maketrans partition removeprefix \
         removesuffix replace rfind rindex rjust rpartition rsplit rstrip split splitlines \
         startswith strip swapcase title translate upper zfill",
    ),
    (
        TypeId::LIST,
        "__class_getitem__ __reversed__ clear copy count extend index insert pop remove \
         reverse sort",
    ),
    (
        TypeId::TUPLE,
        "__class_getitem__ __getnewargs__ count index",
    ),
    (TypeId::RANGE, "__reversed__ count index start step stop"),
    (TypeId::SLICE, "indices start step stop"),
    (
        TypeId::DICT,
        "__class_getitem__ __reversed__ clear copy fromkeys get pop popitem setdefault update",
    ),
    (
        TypeId::SET,
        "__class_getitem__ add clear copy difference difference_update discard intersection \
         intersection_update isdisjoint issubset issuperset pop remove symmetric_difference \
         symmetric_difference_update union update",
    ),
    (
        TypeId::FROZEN_SET,
        "__class_getitem__ copy difference intersection isdisjoint issubset issuperset \
         symmetric_difference union",
    ),
    (TypeId::DICT_KEYS, "__reversed__ isdisjoint mapping"),
    (TypeId::DICT_VALUES, "__reversed__ mapping"),
    (TypeId::DICT_ITEMS, "__reversed__ isdisjoint mapping"),
    (TypeId::LIST_ITERATOR, "__length_hint__ __setstate__"),
    (
        TypeId::LIST_REVERSE_ITERATOR,
        "__length_hint__ __setstate__",
    ),
    (TypeId::TUPLE_ITERATOR, "__length_hint__ __setstate__"),
    (TypeId::RANGE_ITERATOR, "__length_hint__ __setstate__"),
    (TypeId::LONG_RANGE_ITERATOR, "__length_hint__ __setstate__"),
    (TypeId::STR_ITERATOR, "__length_hint__ __setstate__"),
    (TypeId::BYTES_ITERATOR, "__length_hint__ __setstate__"),
    (TypeId::DICT_KEY_ITERATOR, "__length_hint__"),
    (TypeId::DICT_VALUE_ITERATOR, "__length_hint__"),
    (TypeId::DICT_ITEM_ITERATOR, "__length_hint__"),
    (TypeId::DICT_REVERSE_KEY_ITERATOR, "__length_hint__"),
    (TypeId::DICT_REVERSE_VALUE_ITERATOR, "__length_hint__"),
    (TypeId::DICT_REVERSE_ITEM_ITERATOR, "__length_hint__"),
    (TypeId::SET_ITERATOR, "__length_hint__"),
    (TypeId::SEQUENCE_ITERATOR, "__length_hint__ __setstate__"),
    (TypeId::REVERSED, "__length_hint__ __setstate__"),
    (TypeId::ENUMERATE, "__class_getitem__"),
    (TypeId::ZIP, "__setstate__"),
    (TypeId::BOUND_METHOD, "__call__"),
    (
        TypeId::METHOD_DESCRIPTOR,
        "__call__ __get__ __objclass__ __text_signature__",
    ),
    (
        TypeId::PROPERTY,
        "__delete__ __get__ __isabstractmethod__ __set__ __set_name__ deleter fdel fget fset \
         getter setter",
    ),
    (
        TypeId::CLASS_METHOD,
        "__dict__ __func__ __get__ __isabstractmethod__ __wrapped__",
    ),
    (
        TypeId::STATIC_METHOD,
        "__call__ __dict__ __func__ __get__ __isabstractmethod__ __wrapped__",
    ),
    (
        TypeId::SUPER,
        "__get__ __self__ __self_class__ __thisclass__",
    ),
    (
        TypeId::MAPPING_PROXY,
        "__class_getitem__ __ior__ __or__ __reversed__ __ror__ copy get items keys values",
    ),
];

/// Whether `CPython` has the attribute on exactly this type and Kringel does not.
pub fn is_missing(id: TypeId, name: &str) -> bool {
    // Many programs look for names that an object does not have. Every object has this
    // type as a base, and it has only names of this kind.
    if id == TypeId::OBJECT && !name.starts_with("__") {
        return false;
    }
    names(id).any(|missing| missing == name)
}

pub fn names(id: TypeId) -> impl Iterator<Item = &'static str> {
    let types = MISSING.iter().filter(move |(missing, _)| *missing == id);
    types.flat_map(|(_, names)| names.split(' '))
}
