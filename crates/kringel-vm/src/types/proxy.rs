//! `mappingproxy`: the live view of attributes that `__dict__` returns.
//!
//! `CPython` gives instances a real dictionary. Here the attributes are in shapes and slots,
//! so `x.__dict__` is a view too. It prints like a dictionary, and it always shows the current
//! attributes, but programs cannot change them through it. Such a change says that it is not
//! supported.
//!
//! `keys()`, `values()`, `items()` and `iter()` show the attributes of the moment in which they
//! were created.

use crate::error::Raised;
use crate::heap::{MappingProxy, Type, TypeId};
use crate::native::{Args, Keywords, NativeSpec, Parameters};
use crate::types::shape::Symbol;
use crate::types::{Comparison, TypeSpec, dict, is_built_in, is_missing, methods};
use crate::value::{MaybeBool, Value};
use crate::vm::Vm;

/// The attributes for `__slots__` have names that start like this. No program can write one,
/// and views do not show them.
pub const HIDDEN: &str = "\0slot ";

/// Returns what the method of the same name returns for a dictionary with these attributes.
macro_rules! from_copy {
    ($name:literal) => {
        &NativeSpec::new($name, Parameters::SELF, |vm, args| {
            let copy = copy(vm, args.receiver(vm))?;
            let name = vm.intern($name)?;
            let method = vm.get_attr(copy, name)?;
            vm.call_values(method, None, &[], Keywords::None)
        })
    };
}

pub static MAPPING_PROXY: TypeSpec = TypeSpec {
    new: Some(NativeSpec::new(
        "__new__",
        Parameters::positional(&["cls", "mapping"]),
        |_vm, _args| Err(Raised::not_supported("creating a 'mappingproxy' object")),
    )),
    methods: &[
        &methods::LEN,
        &methods::ITER,
        &methods::CONTAINS,
        &methods::GET_ITEM,
        &methods::REPR,
        &NativeSpec::new("__str__", Parameters::SELF, |vm, args| {
            str_proxy(vm, args.receiver(vm))
        }),
        &methods::EQ,
        &methods::NE,
        &NativeSpec::new(
            "get",
            Parameters::positional(&["self", "key", "default"]).optional(1),
            |vm, args| {
                let found = find(vm, args.receiver(vm), args.required(vm, 1))?;
                Ok(found.or_else(|| args.get(vm, 2)).unwrap_or(Value::NONE))
            },
        ),
        &NativeSpec::new("copy", Parameters::SELF, |vm, args| {
            copy(vm, args.receiver(vm))
        }),
        from_copy!("keys"),
        from_copy!("values"),
        from_copy!("items"),
    ],
    class_methods: &[super::annotations::CLASS_GET_ITEM],
    missing: "__ior__ __or__ __reversed__ __ror__",
    ..TypeSpec::built_in(TypeId::MAPPING_PROXY)
};

/// The names of the attributes with their values, in the order in which they were added.
fn entries(vm: &mut Vm, proxy: Value) -> Result<Vec<(Symbol, Value)>, Raised> {
    let object = vm.object::<MappingProxy>(proxy)?.object;
    if let Some(id) = vm.heap.get::<Type>(object).map(|class| class.id) {
        if is_built_in(id) {
            // Some attributes are missing, so the answer would be wrong.
            return Err(Raised::not_supported(
                "all attributes of a built-in type in '__dict__'",
            ));
        }
        return Ok(vm.type_object(id).attributes.iter().collect());
    }
    let shape = vm.heap.shape(object);
    let Some(attributes) = vm.heap.attributes(object) else {
        return Ok(Vec::new());
    };
    let names = attributes.names(shape, &vm.shapes).into_iter();
    let visible = names.filter(|&name| !vm.symbol_name(name).starts_with(HIDDEN));
    let entry = |name| {
        let value = attributes.get(shape, &vm.shapes, name)?;
        Some((name, value))
    };
    Ok(visible.filter_map(entry).collect())
}

/// Returns a new dictionary with the attributes.
pub fn copy(vm: &mut Vm, proxy: Value) -> Result<Value, Raised> {
    let entries = entries(vm, proxy)?;
    let copy = dict::try_new(vm)?;
    for (name, value) in entries {
        vm.charge_step()?;
        let name = vm.symbol_value(name)?;
        dict::insert(vm, copy, name, value)?;
    }
    Ok(copy)
}

fn find(vm: &mut Vm, proxy: Value, key: Value) -> Result<Option<Value>, Raised> {
    let object = vm.object::<MappingProxy>(proxy)?.object;
    let class = vm.heap.get::<Type>(object).map(|class| class.id);
    if let Some(id) = class {
        // This also gives numbers to the names.
        vm.ensure_mro_filled(id)?;
    }
    let Some(text) = vm.heap.str(key) else {
        // All names are strings, but a key without a hash is an error.
        vm.hash(key)?;
        return Ok(None);
    };
    let text = text.as_str();
    if let Some(id) = class
        && is_built_in(id)
        && is_missing(id, text)
    {
        let class = &vm.type_object(id).name;
        return Err(Raised::not_supported(&format!(
            "the attribute '{text}' of '{class}'"
        )));
    }
    let Some(name) = vm.find_symbol(text) else {
        return Ok(None);
    };
    if let Some(id) = class {
        return Ok(vm.type_object(id).attributes.get(name));
    }
    if text.starts_with(HIDDEN) {
        return Ok(None);
    }
    Ok(vm.heap.get_attr(object, &vm.shapes, name))
}

/// Whether the view belongs to an object that has a real dictionary in `CPython`.
pub fn is_of_instance(vm: &Vm, value: Value) -> bool {
    let proxy = vm.heap.get::<MappingProxy>(value);
    proxy.is_some_and(|proxy| vm.heap.get::<Type>(proxy.object).is_none())
}

pub fn proxy_len(vm: &mut Vm, proxy: Value) -> Result<usize, Raised> {
    Ok(entries(vm, proxy)?.len())
}

pub fn proxy_iter(vm: &mut Vm, proxy: Value) -> Result<Value, Raised> {
    let copy = copy(vm, proxy)?;
    dict::iter(vm, copy)
}

pub fn proxy_contains(vm: &mut Vm, proxy: Value, key: Value) -> Result<bool, Raised> {
    Ok(find(vm, proxy, key)?.is_some())
}

pub fn proxy_get_item(vm: &mut Vm, proxy: Value, key: Value) -> Result<Value, Raised> {
    find(vm, proxy, key)?.ok_or_else(|| Raised::key_error(vm, key))
}

/// The error for a change of an item, or `None` for other objects and for the views that are
/// read-only in `CPython` too.
#[cold]
pub fn no_proxy_change(vm: &Vm, value: Value) -> Option<Raised> {
    is_of_instance(vm, value).then(|| Raised::not_supported("changing '__dict__'"))
}

/// `str` shows the attributes like a dictionary.
pub fn str_proxy(vm: &mut Vm, proxy: Value) -> Result<Value, Raised> {
    // An attribute can lead back to the object, and each view makes a new copy. So this
    // remembers the object instead.
    let object = vm.object::<MappingProxy>(proxy)?.object;
    if !vm.enter_repr(object)? {
        return vm.heap.alloc_str("{...}");
    }
    let text = copy(vm, proxy).and_then(|copy| vm.repr(copy));
    vm.leave_repr(object);
    text
}

pub fn repr_proxy(vm: &mut Vm, proxy: Value) -> Result<Value, Raised> {
    let text = str_proxy(vm, proxy)?;
    if is_of_instance(vm, proxy) {
        return Ok(text);
    }
    let text = vm.heap.str(text).map_or("", |text| text.as_str());
    vm.heap.alloc_str(&format!("mappingproxy({text})"))
}

pub fn compare_proxies(
    vm: &mut Vm,
    op: Comparison,
    left: Value,
    right: Value,
) -> Result<MaybeBool, Raised> {
    if !matches!(op, Comparison::Eq | Comparison::Ne) {
        return Ok(MaybeBool::NONE);
    }
    let left = copy(vm, left)?;
    let right = match vm.type_of(right) {
        TypeId::MAPPING_PROXY => copy(vm, right)?,
        _ => right,
    };
    let is_equal = vm.equal(left, right)?;
    Ok(MaybeBool::some(is_equal == (op == Comparison::Eq)))
}

/// `x.__dict__`
pub fn view(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let object = args.receiver(vm);
    vm.heap.try_alloc(MappingProxy { object })
}

/// `x.__dict__ = value`
pub fn replace(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let given = args.required(vm, 1);
    if vm.layout_of(given) != TypeId::DICT && !is_of_instance(vm, given) {
        return Err(no_dictionary(vm, given));
    }
    Err(Raised::not_supported("changing '__dict__'"))
}

/// The error for a value that cannot be the `__dict__` of an object.
pub fn no_dictionary(vm: &Vm, given: Value) -> Raised {
    let given = vm.type_name(given);
    Raised::type_error(format!(
        "__dict__ must be set to a dictionary, not a '{given}'"
    ))
}
