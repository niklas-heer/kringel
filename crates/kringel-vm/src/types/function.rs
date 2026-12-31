//! Functions, methods and the cells that functions share.

use crate::error::Raised;
use crate::heap::{
    BoundMethod, CellObject, Dict, Function, FunctionDetails, NativeFunction, NativeKind, Str,
    TypeId,
};
use crate::native::Args;
use crate::types::class::address;
use crate::types::shape::Symbol;
use crate::types::{Comparison, PropertySpec, TypeSpec, dict, methods};
use crate::value::{MaybeBool, Value};
use crate::vm::Vm;

pub static TYPE: TypeSpec = TypeSpec {
    methods: &[&methods::REPR],
    properties: &[
        PropertySpec::new(
            "__name__",
            |vm, args| {
                let function = vm.object::<Function>(args.receiver(vm))?;
                let changed = details(function).map(|details| details.name);
                match changed {
                    Some(name) if name != Value::UNSET => Ok(name),
                    _ => vm.heap.alloc_str(vm.interpreter.name(function.code)),
                }
            },
            Some(|vm, args| {
                let name = text_argument(vm, args, "__name__")?;
                set_details(vm, args, |details| details.name = name)
            }),
        ),
        PropertySpec::new(
            "__qualname__",
            |vm, args| {
                let name = vm.function_name(args.receiver(vm));
                vm.heap.alloc_str(name)
            },
            Some(|vm, args| {
                let name = text_argument(vm, args, "__qualname__")?;
                set_details(vm, args, |details| details.qualified_name = name)
            }),
        ),
        PropertySpec::new(
            "__doc__",
            |vm, args| {
                let function = vm.object::<Function>(args.receiver(vm))?;
                let changed = details(function).map(|details| details.doc);
                Ok(match changed {
                    Some(doc) if doc != Value::UNSET => doc,
                    _ => vm.interpreter.doc(function.code),
                })
            },
            Some(|vm, args| {
                let doc = args.required(vm, 1);
                set_details(vm, args, |details| details.doc = doc)
            }),
        ),
        PropertySpec::new(
            "__defaults__",
            |vm, args| {
                let function = vm.object::<Function>(args.receiver(vm))?;
                Ok(or_none(function.defaults))
            },
            Some(|vm, args| {
                let defaults = args.required(vm, 1);
                if defaults != Value::NONE && vm.tuple(defaults).is_none() {
                    return Err(Raised::type_error(
                        "__defaults__ must be set to a tuple object",
                    ));
                }
                let function = args.receiver(vm);
                vm.object_mut::<Function>(function)?.defaults = or_unset(defaults);
                Ok(Value::NONE)
            }),
        ),
        PropertySpec::new(
            "__kwdefaults__",
            |vm, args| {
                let function = vm.object::<Function>(args.receiver(vm))?;
                Ok(or_none(function.keyword_defaults))
            },
            Some(|vm, args| {
                let defaults = dict_argument(vm, args, "__kwdefaults__")?;
                let function = args.receiver(vm);
                vm.object_mut::<Function>(function)?.keyword_defaults = defaults;
                Ok(Value::NONE)
            }),
        ),
        PropertySpec::new(
            "__annotations__",
            |vm, args| {
                let read = |details: &FunctionDetails| details.annotations;
                dict_of(vm, args, read, |details, dict| details.annotations = dict)
            },
            Some(|vm, args| {
                let annotations = dict_argument(vm, args, "__annotations__")?;
                set_details(vm, args, |details| details.annotations = annotations)
            }),
        ),
        PropertySpec::new(
            "__dict__",
            |vm, args| {
                let read = |details: &FunctionDetails| details.attributes;
                dict_of(vm, args, read, |details, dict| details.attributes = dict)
            },
            Some(|vm, args| {
                let attributes = args.required(vm, 1);
                if vm.heap.get::<Dict>(attributes).is_none() {
                    let name = vm.type_name(attributes);
                    return Err(Raised::type_error(format!(
                        "__dict__ must be set to a dictionary, not a '{name}'"
                    )));
                }
                set_details(vm, args, |details| details.attributes = attributes)
            }),
        ),
        PropertySpec::new(
            "__module__",
            |vm, _args| vm.heap.alloc_str(MODULE),
            Some(|vm, args| {
                let module = vm.heap.str(args.required(vm, 1));
                if module.is_some_and(|module| module.as_str() == MODULE) {
                    // `functools.wraps` copies the name from another function.
                    return Ok(Value::NONE);
                }
                Err(Raised::not_supported("changing '__module__' of a function"))
            }),
        ),
        PropertySpec::new(
            "__closure__",
            |vm, args| {
                let function = vm.object::<Function>(args.receiver(vm))?;
                if function.closure.is_empty() {
                    return Ok(Value::NONE);
                }
                vm.heap.alloc_tuple(&function.closure)
            },
            None,
        ),
    ],
    missing: "__builtins__ __call__ __code__ __get__ __globals__ __type_params__",
    ..TypeSpec::built_in(TypeId::FUNCTION)
};

/// The name of the module of every function, because there is only one module.
const MODULE: &str = "__main__";

const NATIVE_NAMES: &[PropertySpec] = &[
    PropertySpec::new(
        "__name__",
        |vm, args| {
            let function = vm.object::<NativeFunction>(args.receiver(vm))?;
            vm.heap.alloc_str(function.function.name)
        },
        None,
    ),
    PropertySpec::new(
        "__qualname__",
        |vm, args| {
            let name = native_name(vm, args.receiver(vm))?;
            vm.heap.alloc_str(&name)
        },
        None,
    ),
];

pub static BUILT_IN_FUNCTION: TypeSpec = TypeSpec {
    methods: &[&methods::REPR],
    properties: NATIVE_NAMES,
    missing: "__call__ __module__ __self__ __text_signature__",
    ..TypeSpec::built_in(TypeId::BUILT_IN_FUNCTION)
};

pub static METHOD_DESCRIPTOR: TypeSpec = TypeSpec {
    methods: &[&methods::REPR],
    properties: NATIVE_NAMES,
    missing: "__call__ __get__ __objclass__ __text_signature__",
    ..TypeSpec::built_in(TypeId::METHOD_DESCRIPTOR)
};

pub static BOUND_METHOD: TypeSpec = TypeSpec {
    methods: &[&methods::REPR, &methods::EQ, &methods::NE, &methods::HASH],
    properties: &[
        PropertySpec::new(
            "__self__",
            |vm, args| Ok(vm.object::<BoundMethod>(args.receiver(vm))?.receiver),
            None,
        ),
        PropertySpec::new(
            "__func__",
            |vm, args| {
                let function = vm.object::<BoundMethod>(args.receiver(vm))?.function;
                if vm.heap.get::<NativeFunction>(function).is_some() {
                    return Err(Raised::attribute_error(
                        "'builtin_function_or_method' object has no attribute '__func__'",
                    ));
                }
                Ok(function)
            },
            None,
        ),
        PropertySpec::new(
            "__doc__",
            |vm, args| {
                let function = vm.innermost_function(args.receiver(vm));
                let name = vm.intern("__doc__");
                vm.get_attr(function, name)
            },
            None,
        ),
    ],
    missing: "__call__",
    ..TypeSpec::built_in(TypeId::BOUND_METHOD)
};

pub static CELL: TypeSpec = TypeSpec {
    properties: &[PropertySpec::new(
        "cell_contents",
        |vm, args| match vm.object::<CellObject>(args.receiver(vm))?.value {
            Value::UNSET => Err(Raised::value_error("Cell is empty")),
            value => Ok(value),
        },
        Some(|vm, args| {
            let (cell, value) = (args.receiver(vm), args.required(vm, 1));
            vm.object_mut::<CellObject>(cell)?.value = value;
            Ok(Value::NONE)
        }),
    )],
    ..TypeSpec::built_in(TypeId::CELL)
};

fn details(function: &Function) -> Option<&FunctionDetails> {
    function.details.as_deref()
}

fn or_none(value: Value) -> Value {
    match value {
        Value::UNSET => Value::NONE,
        value => value,
    }
}

fn or_unset(value: Value) -> Value {
    match value {
        Value::NONE => Value::UNSET,
        value => value,
    }
}

/// Returns the new value of an attribute that must be a string.
fn text_argument(vm: &Vm, args: Args, name: &str) -> Result<Value, Raised> {
    let value = args.required(vm, 1);
    if vm.heap.str(value).is_none() {
        return Err(Raised::type_error(format!(
            "{name} must be set to a string object"
        )));
    }
    Ok(value)
}

/// Returns the new value of an attribute that must be a dictionary. `None` removes it.
fn dict_argument(vm: &Vm, args: Args, name: &str) -> Result<Value, Raised> {
    let value = args.required(vm, 1);
    if value != Value::NONE && vm.heap.get::<Dict>(value).is_none() {
        return Err(Raised::type_error(format!(
            "{name} must be set to a dict object"
        )));
    }
    Ok(or_unset(value))
}

fn set_details(
    vm: &mut Vm,
    args: Args,
    change: impl FnOnce(&mut FunctionDetails),
) -> Result<Value, Raised> {
    let function = args.receiver(vm);
    vm.change_details(function, change)?;
    Ok(Value::NONE)
}

/// Returns a dictionary of the function, and creates it first if there is none.
fn dict_of(
    vm: &mut Vm,
    args: Args,
    read: impl FnOnce(&FunctionDetails) -> Value,
    write: impl FnOnce(&mut FunctionDetails, Value),
) -> Result<Value, Raised> {
    let function = args.receiver(vm);
    let known = details(vm.object::<Function>(function)?).map(read);
    if let Some(known) = known
        && known != Value::UNSET
    {
        return Ok(known);
    }
    let new = dict::new(vm);
    vm.change_details(function, |details| write(details, new))?;
    Ok(new)
}

/// What a function keeps for its attributes.
impl Vm {
    pub fn change_details(
        &mut self,
        function: Value,
        change: impl FnOnce(&mut FunctionDetails),
    ) -> Result<(), Raised> {
        self.change(function, |function: &mut Function| {
            let details = function.details.get_or_insert_with(|| {
                Box::new(FunctionDetails {
                    name: Value::UNSET,
                    qualified_name: Value::UNSET,
                    doc: Value::UNSET,
                    annotations: Value::UNSET,
                    attributes: Value::UNSET,
                })
            });
            change(details);
        })
    }

    /// The name of a Python function in error messages, such as `C.f`.
    pub fn function_name(&self, function: Value) -> &str {
        let Some(function) = self.heap.get::<Function>(function) else {
            return "";
        };
        let changed = details(function).and_then(|details| self.heap.str(details.qualified_name));
        changed.map_or_else(
            || self.interpreter.qualified_name(function.code),
            |name| name.as_str(),
        )
    }

    /// The dictionary with the attributes that a program gave to a function.
    fn function_attributes(&self, function: Value) -> Option<Value> {
        let details = details(self.heap.get::<Function>(function)?)?;
        (details.attributes != Value::UNSET).then_some(details.attributes)
    }

    pub fn function_attribute(&self, function: Value, name: Symbol) -> Option<Value> {
        let attributes = self.function_attributes(function)?;
        self.find_name(attributes, self.symbol_value(name))
            .map(|(_, value)| value)
    }

    pub fn set_function_attribute(
        &mut self,
        function: Value,
        name: Symbol,
        value: Value,
    ) -> Result<(), Raised> {
        let attributes = if let Some(attributes) = self.function_attributes(function) {
            attributes
        } else {
            let new = dict::new(self);
            self.change_details(function, |details| details.attributes = new)?;
            new
        };
        let name = self.symbol_value(name);
        dict::insert(self, attributes, name, value).map(drop)
    }

    pub fn remove_function_attribute(
        &mut self,
        function: Value,
        name: Symbol,
    ) -> Result<Option<Value>, Raised> {
        let Some(attributes) = self.function_attributes(function) else {
            return Ok(None);
        };
        let Some((index, value)) = self.find_name(attributes, self.symbol_value(name)) else {
            return Ok(None);
        };
        self.object_mut::<Dict>(attributes)?.table.remove(index);
        Ok(Some(value))
    }
}

/// The name of a built-in function with its class, such as `list.append`.
pub fn native_name(vm: &Vm, value: Value) -> Result<String, Raised> {
    let function = vm.object::<NativeFunction>(value)?;
    let name = function.function.name;
    Ok(match function.kind {
        NativeKind::Method(class)
        | NativeKind::ClassMethod(class)
        | NativeKind::StaticMethod(class) => {
            format!("{}.{name}", vm.type_object(class).name)
        }
        NativeKind::Function => name.to_owned(),
    })
}

/// `repr` of everything that is called directly.
pub fn repr(vm: &Vm, value: Value) -> Result<Value, Raised> {
    if vm.heap.get::<Function>(value).is_some() {
        let name = vm.function_name(value);
        let address = address(value);
        return vm
            .heap
            .alloc_str(&format!("<function {name} at {address:#x}>"));
    }
    let function = vm.object::<NativeFunction>(value)?;
    let name = function.function.name;
    let text = match function.kind {
        NativeKind::Method(class) => {
            let class = &vm.type_object(class).name;
            let kind = if name.starts_with("__") {
                "slot wrapper"
            } else {
                "method"
            };
            format!("<{kind} '{name}' of '{class}' objects>")
        }
        _ => format!("<built-in function {name}>"),
    };
    vm.heap.alloc_str(&text)
}

pub fn repr_method(vm: &mut Vm, value: Value) -> Result<Value, Raised> {
    let method = vm.object::<BoundMethod>(value)?;
    let (function, receiver) = (method.function, method.receiver);
    if let Some(function) = vm.heap.get::<NativeFunction>(function) {
        let name = function.function.name;
        let class = vm.type_name(receiver);
        let address = address(receiver);
        let text = format!("<built-in method {name} of {class} object at {address:#x}>");
        return vm.heap.alloc_str(&text);
    }
    // Any other object can have a name too.
    let name = vm.intern("__qualname__");
    let name = vm.find_attr(function, name)?;
    let receiver = vm.repr(receiver)?;
    let text = |value| vm.heap.str(value).map(Str::as_str);
    let name = name.and_then(text).unwrap_or("?");
    let receiver = text(receiver).unwrap_or_default();
    vm.heap
        .alloc_str(&format!("<bound method {name} of {receiver}>"))
}

/// Two methods are equal if they have the same function and the same object.
pub fn compare_methods(
    vm: &mut Vm,
    op: Comparison,
    left: Value,
    right: Value,
) -> Result<MaybeBool, Raised> {
    let method = |value| vm.heap.get::<BoundMethod>(value);
    let (Some(left), Some(right)) = (method(left), method(right)) else {
        return Ok(MaybeBool::NONE);
    };
    let is_equal = left.function == right.function && left.receiver == right.receiver;
    Ok(match op {
        Comparison::Eq => MaybeBool::some(is_equal),
        Comparison::Ne => MaybeBool::some(!is_equal),
        _ => MaybeBool::NONE,
    })
}

pub fn hash_method(vm: &mut Vm, value: Value) -> Result<i64, Raised> {
    let method = vm.object::<BoundMethod>(value)?;
    let (function, receiver) = (method.function, method.receiver);
    let hash = vm.hash(function)?;
    Ok(hash ^ crate::protocol::identity_hash(receiver))
}
