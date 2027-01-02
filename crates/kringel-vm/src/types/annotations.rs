//! Runtime values of expressions such as `int | None` and `list[int]`.

use crate::error::{ErrorKind, Raised};
use crate::heap::{GenericAlias, Type, TypeId, Union};
use crate::native::{Args, Keywords, NativeSpec, Parameters};
use crate::protocol::avoid_minus_one;
use crate::types::str::{TextBuilder, repr_with};
use crate::types::{Comparison, PropertySpec, TypeSpec, attribute, list, methods, set, str, tuple};
use crate::value::{MaybeBool, MaybeValue, Value};
use crate::vm::Vm;

const ONE: Parameters = Parameters::positional(&["self", "other"]);

pub const CLASS_GET_ITEM: NativeSpec = NativeSpec::new(
    "__class_getitem__",
    Parameters::positional(&["cls", "item"]),
    |vm, args| alias(vm, args.receiver(vm), args.required(vm, 1)),
);

static GET_ATTRIBUTE: NativeSpec = NativeSpec::new(
    "__getattribute__",
    Parameters::positional(&["self", "name"]),
    get_attribute,
);

// There are no free type parameters in the supported syntax.
const PARAMETERS: PropertySpec =
    PropertySpec::new("__parameters__", |vm, _| vm.heap.alloc_tuple(&[]), None);

pub static UNION: TypeSpec = TypeSpec {
    methods: &[
        &methods::REPR,
        &methods::HASH,
        &methods::EQ,
        &methods::NE,
        &methods::OR,
        &methods::ROR,
        &methods::GET_ITEM,
        &GET_ATTRIBUTE,
    ],
    properties: &[
        PropertySpec::member("__args__", |vm, args| {
            Ok(vm.object::<Union>(args.receiver(vm))?.args)
        }),
        PARAMETERS,
    ],
    ..TypeSpec::built_in(TypeId::UNION)
};

pub static GENERIC_ALIAS: TypeSpec = TypeSpec {
    new: Some(NativeSpec::new(
        "__new__",
        Parameters::positional(&["cls", "origin", "args"]),
        |vm, args| {
            args.class(vm, TypeId::GENERIC_ALIAS)?;
            alias(vm, args.required(vm, 1), args.required(vm, 2))
        },
    )),
    methods: &[
        &methods::REPR,
        &methods::HASH,
        &methods::EQ,
        &methods::NE,
        &methods::OR,
        &methods::ROR,
        &methods::GET_ITEM,
        &GET_ATTRIBUTE,
        &NativeSpec::new("__call__", Parameters::SELF.rest().extra_keywords(), call),
        &NativeSpec::new("__mro_entries__", ONE, |vm, args| {
            let origin = vm.object::<GenericAlias>(args.receiver(vm))?.origin;
            vm.heap.alloc_tuple(&[origin])
        }),
        &NativeSpec::new("__instancecheck__", ONE, |_, _| {
            Err(Raised::type_error(
                "isinstance() argument 2 cannot be a parameterized generic",
            ))
        }),
        &NativeSpec::new("__subclasscheck__", ONE, |_, _| {
            Err(Raised::type_error(
                "issubclass() argument 2 cannot be a parameterized generic",
            ))
        }),
    ],
    properties: &[
        PropertySpec::member("__args__", |vm, args| {
            Ok(vm.object::<GenericAlias>(args.receiver(vm))?.args)
        }),
        PropertySpec::member("__origin__", |vm, args| {
            Ok(vm.object::<GenericAlias>(args.receiver(vm))?.origin)
        }),
        PARAMETERS,
    ],
    missing: "__iter__ __unpacked__ __typing_unpacked_tuple_args__",
    ..TypeSpec::built_in(TypeId::GENERIC_ALIAS)
};

pub const fn is_hint(id: TypeId) -> bool {
    matches!(id, TypeId::UNION | TypeId::GENERIC_ALIAS)
}

/// Ordinary lookups on an alias go to its origin, except for the alias's own metadata.
/// Special methods for operators and class checks still come from the alias type.
fn get_attribute(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let object = args.receiver(vm);
    let name = args.required(vm, 1);
    let text = str::read(vm, name)?.as_str();
    if let Some(alias) = vm.heap.get::<GenericAlias>(object) {
        if !matches!(
            text,
            "__origin__"
                | "__args__"
                | "__parameters__"
                | "__mro_entries__"
                | "__class__"
                | "__reduce__"
                | "__reduce_ex__"
                | "__copy__"
                | "__deepcopy__"
                | "__unpacked__"
                | "__typing_unpacked_tuple_args__"
        ) {
            return vm.get_attr_value(alias.origin, name);
        }
    } else if text == "__module__" {
        return vm.heap.alloc_str("types");
    }
    (attribute::GET_ATTRIBUTE_OF_OBJECT.code)(vm, args)
}

pub fn alias(vm: &Vm, origin: Value, key: Value) -> Result<Value, Raised> {
    let args = if vm.tuple(key).is_some() {
        key
    } else {
        vm.heap.alloc_tuple(&[key])?
    };
    vm.heap.try_alloc(GenericAlias { origin, args })
}

fn call(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let alias = args.receiver(vm);
    let origin = vm.object::<GenericAlias>(alias)?.origin;
    let keywords = args
        .extra_keywords(vm)
        .map_or(Keywords::None, Keywords::Dict);
    let result = vm.call_with(
        origin,
        args.start().saturating_add(1),
        args.rest_len(),
        keywords,
    )?;
    // Built-in containers have no writable attributes. Subclasses can keep the alias.
    let name = vm.intern("__orig_class__")?;
    if let Err(error) = vm.with_roots(&[result], |vm| {
        vm.set_attr_in_registers(result, name, alias)
    }) && !vm.is_error(&error, ErrorKind::AttributeError)
        && !vm.is_error(&error, ErrorKind::TypeError)
    {
        return Err(error);
    }
    Ok(result)
}

pub fn resubscribe(vm: &mut Vm, value: Value) -> Result<Value, Raised> {
    let text = vm.repr(value)?;
    let name = str::read(vm, text)?.as_str();
    Err(Raised::type_error(format!("{name} is not a generic class")))
}

/// An existing union already contains distinct, normalized members in display order.
fn members(vm: &Vm, value: Value) -> Option<&[Value]> {
    vm.tuple(vm.heap.get::<Union>(value)?.args)
}

pub fn union(vm: &mut Vm, left: Value, right: Value) -> Result<MaybeValue, Raised> {
    let allowed =
        |v| v == Value::NONE || vm.heap.get::<Type>(v).is_some() || is_hint(vm.type_of(v));
    if !allowed(left) || !allowed(right) {
        return Ok(MaybeValue::NONE);
    }
    let normalize = |v| {
        if v == Value::NONE {
            vm.try_type_value(TypeId::NONE)
        } else {
            Ok(v)
        }
    };
    let (left, right) = (normalize(left)?, normalize(right)?);
    let first = members(vm, left).unwrap_or_else(|| std::slice::from_ref(&left));
    let count = members(vm, right).map_or(1, <[Value]>::len);
    let mut items = list::vec_for(vm, first.len().saturating_add(count))?;
    items.extend_from_slice(first);
    // Compare aliases by value, classes by identity. Neither needs to be hashable.
    'next: for index in 0..count {
        let item = members(vm, right)
            .and_then(|values| values.get(index))
            .copied()
            .unwrap_or(right);
        for &seen in &items {
            vm.check_stop()?;
            vm.charge_step()?;
            if item == seen
                || (vm.type_of(item) == TypeId::GENERIC_ALIAS
                    && vm.type_of(seen) == TypeId::GENERIC_ALIAS
                    && vm.equal(seen, item)?)
            {
                continue 'next;
            }
        }
        items.push(item);
    }
    let result = if let [only] = items.as_slice() {
        *only
    } else {
        let args = vm.heap.alloc_tuple(&items)?;
        vm.heap.try_alloc(Union { args })?
    };
    Ok(MaybeValue::some(result))
}

/// `CPython` uses sets for equality and hashing, but does not hash during construction.
fn member_set(vm: &mut Vm, value: Value) -> Result<Value, Raised> {
    let args = vm.object::<Union>(value)?.args;
    let result = set::try_new(vm)?;
    vm.with_roots(&[result, args], |vm| set::update(vm, result, args))?;
    Ok(result)
}

pub fn compare(
    vm: &mut Vm,
    op: Comparison,
    left: Value,
    right: Value,
) -> Result<MaybeBool, Raised> {
    if !matches!(op, Comparison::Eq | Comparison::Ne) || vm.type_of(left) != vm.type_of(right) {
        return Ok(MaybeBool::NONE);
    }
    if let Some(a) = vm.heap.get::<GenericAlias>(left) {
        let b = vm.object::<GenericAlias>(right)?;
        let (origin, other, args, rest) = (a.origin, b.origin, a.args, b.args);
        let same = vm.equal(origin, other)? && vm.equal(args, rest)?;
        return Ok(MaybeBool::some(same == (op == Comparison::Eq)));
    }
    let first = member_set(vm, left)?;
    vm.with_roots(&[first], |vm| {
        let second = member_set(vm, right)?;
        vm.with_roots(&[second], |vm| set::compare(vm, op, first, second))
    })
}

pub fn hash(vm: &mut Vm, value: Value) -> Result<i64, Raised> {
    if let Some(alias) = vm.heap.get::<GenericAlias>(value) {
        let (origin, args) = (alias.origin, alias.args);
        return Ok(avoid_minus_one(vm.hash(origin)? ^ vm.hash(args)?));
    }
    let members = member_set(vm, value)?;
    set::hash(vm, members)
}

pub fn repr(vm: &mut Vm, value: Value) -> Result<Value, Raised> {
    repr_with(vm, value, write_repr)
}

fn write_repr(vm: &mut Vm, text: &mut TextBuilder, value: Value) -> Result<(), Raised> {
    let is_union = vm.type_of(value) == TypeId::UNION;
    let (args, separator) = if let Some(alias) = vm.heap.get::<GenericAlias>(value) {
        let (origin, args) = (alias.origin, alias.args);
        write_type(vm, text, origin)?;
        text.push(vm, "[")?;
        if tuple::items(vm, args).is_empty() {
            text.push(vm, "()")?;
        }
        (args, ", ")
    } else {
        (vm.object::<Union>(value)?.args, " | ")
    };
    let mut index = 0_usize;
    while let Some(&item) = tuple::items(vm, args).get(index) {
        vm.check_stop()?;
        vm.charge_step()?;
        if index != 0 {
            text.push(vm, separator)?;
        }
        if is_union && item == vm.try_type_value(TypeId::NONE)? {
            text.push(vm, "None")?;
        } else {
            write_type(vm, text, item)?;
        }
        index = index.saturating_add(1);
    }
    if !is_union {
        text.push(vm, "]")?;
    }
    Ok(())
}

fn write_type(vm: &mut Vm, text: &mut TextBuilder, value: Value) -> Result<(), Raised> {
    if value == Value::ELLIPSIS {
        return text.push(vm, "...");
    }
    let origin = vm.intern("__origin__")?;
    let args = vm.intern("__args__")?;
    if vm.find_attr(value, origin)?.is_some() && vm.find_attr(value, args)?.is_some() {
        return text.push_repr(vm, value);
    }
    let qualified = vm.intern("__qualname__")?;
    let module = vm.intern("__module__")?;
    if let Some(name) = vm.find_attr(value, qualified)?
        && let Some(module) = vm.find_attr(value, module)?
        && let (Some(name), Some(module)) = (vm.heap.str(name), vm.heap.str(module))
    {
        if module.as_str() != "builtins" {
            text.push(vm, module.as_str())?;
            text.push(vm, ".")?;
        }
        return text.push(vm, name.as_str());
    }
    text.push_repr(vm, value)
}
