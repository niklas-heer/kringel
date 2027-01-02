//! Functions, methods and the cells that functions share.

use std::ptr;

use crate::error::Raised;
use crate::heap::{
    BoundMethod, CellObject, Dict, Function, FunctionDetails, Member, MemberDescriptor, Module,
    NativeFunction, NativeKind, Str, TypeId,
};
use crate::native::{Args, NativeSpec, Parameters};
use crate::types::class::address;
use crate::types::descriptor::{CALL, GET_METHOD, known_instance};
use crate::types::shape::Symbol;
use crate::types::{Comparison, PropertySpec, TypeSpec, dict, methods, proxy};
use crate::value::{MaybeBool, MaybeValue, Value};
use crate::vm::Vm;

pub static TYPE: TypeSpec = TypeSpec {
    methods: &[&methods::REPR, &GET_METHOD, &CALL],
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
                    return Err(proxy::no_dictionary(vm, attributes));
                }
                set_details(vm, args, |details| details.attributes = attributes)
            }),
        ),
        PropertySpec::new(
            "__module__",
            |vm, args| defining_name(vm, args.receiver(vm)),
            Some(|vm, args| {
                let current = defining_name(vm, args.receiver(vm))?;
                let module = vm.heap.str(args.required(vm, 1));
                if module.is_some_and(|module| {
                    vm.heap
                        .str(current)
                        .is_some_and(|name| name.as_str() == module.as_str())
                }) {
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
    missing: "__builtins__ __code__ __globals__ __type_params__",
    ..TypeSpec::built_in(TypeId::FUNCTION)
};

fn defining_name(vm: &Vm, function: Value) -> Result<Value, Raised> {
    let function = vm.object::<Function>(function)?;
    if let Some(details) = details(function)
        && details.module_name != Value::UNSET
    {
        return Ok(details.module_name);
    }
    let module = vm.interpreter.defining_module(function.code);
    Ok(vm
        .heap
        .get::<Module>(module)
        .map_or(vm.interpreter.main_name, |owner| owner.name))
}

const NAME: PropertySpec = PropertySpec::new(
    "__name__",
    |vm, args| {
        let function = vm.innermost_function(args.receiver(vm));
        let (_, name) = owner_and_name(vm, function)?;
        vm.heap.alloc_str(name)
    },
    None,
);

const QUALIFIED_NAME: PropertySpec = PropertySpec::new(
    "__qualname__",
    |vm, args| {
        let name = native_name(vm, args.receiver(vm))?;
        vm.heap.alloc_str(&name)
    },
    None,
);

/// The name of something that belongs to a class. `CPython` reads it without a function.
const MEMBER_NAME: PropertySpec = PropertySpec {
    is_member: true,
    ..NAME
};

const OWNER: PropertySpec = PropertySpec::member("__objclass__", |vm, args| {
    let function = vm.innermost_function(args.receiver(vm));
    let (owner, _) = owner_and_name(vm, function)?;
    vm.try_type_value(owner)
});

const RECEIVER: PropertySpec = PropertySpec::new("__self__", receiver, None);

fn change_module(_vm: &mut Vm, _args: Args) -> Result<Value, Raised> {
    Err(Raised::not_supported(
        "changing '__module__' of a built-in function",
    ))
}

pub static HOST_FUNCTION: TypeSpec = TypeSpec {
    methods: &[&methods::REPR, &CALL],
    properties: &[
        NAME,
        QUALIFIED_NAME,
        PropertySpec::member("__module__", |vm, args| {
            Ok(vm
                .object::<crate::heap::HostFunction>(args.receiver(vm))?
                .module)
        }),
    ],
    missing: "__self__ __text_signature__",
    ..TypeSpec::built_in(TypeId::HOST_FUNCTION)
};

pub static BUILT_IN_FUNCTION: TypeSpec = TypeSpec {
    methods: &[&methods::REPR, &CALL],
    properties: &[
        NAME,
        QUALIFIED_NAME,
        PropertySpec::new(
            "__module__",
            |vm, args| {
                let function = vm.object::<NativeFunction>(args.receiver(vm))?;
                match function.kind {
                    NativeKind::Function => vm.heap.alloc_str("builtins"),
                    _ => Ok(Value::NONE),
                }
            },
            Some(change_module),
        ),
    ],
    missing: "__self__ __text_signature__",
    ..TypeSpec::built_in(TypeId::BUILT_IN_FUNCTION)
};

/// A method of a built-in type together with its object, such as `[].append`.
pub static BUILT_IN_METHOD: TypeSpec = TypeSpec {
    base: Some(TypeId::BUILT_IN_FUNCTION),
    methods: BOUND,
    properties: &[
        RECEIVER,
        NAME,
        QUALIFIED_NAME,
        PropertySpec::new(
            "__module__",
            |_vm, _args| Ok(Value::NONE),
            Some(change_module),
        ),
    ],
    ..TypeSpec::built_in(TypeId::BUILT_IN_METHOD)
};

/// Like [`BUILT_IN_METHOD`], for the special methods of an operator, such as `[].__len__`.
pub static METHOD_WRAPPER: TypeSpec = TypeSpec {
    methods: BOUND,
    properties: &[
        PropertySpec {
            is_member: true,
            ..RECEIVER
        },
        NAME,
        QUALIFIED_NAME,
        PropertySpec {
            is_member: false,
            ..OWNER
        },
    ],
    missing: "__text_signature__",
    ..TypeSpec::built_in(TypeId::METHOD_WRAPPER)
};

/// The methods of everything that is a function with its first argument.
const BOUND: &[&NativeSpec] = &[
    &methods::REPR,
    &methods::EQ,
    &methods::NE,
    &methods::HASH,
    &CALL,
];

pub static METHOD_DESCRIPTOR: TypeSpec = TypeSpec {
    methods: &[&methods::REPR, &GET_METHOD, &CALL],
    properties: &[MEMBER_NAME, QUALIFIED_NAME, OWNER],
    missing: "__text_signature__",
    ..TypeSpec::built_in(TypeId::METHOD_DESCRIPTOR)
};

const GET_MEMBER: NativeSpec = NativeSpec::new(
    "__get__",
    Parameters::positional(&["self", "instance", "owner"]).optional(1),
    |vm, args| {
        let (member, object) = (args.receiver(vm), known_instance(vm, args)?);
        if object == Value::UNSET {
            return Ok(member);
        }
        vm.read_member(member, object)
    },
);

const SET_MEMBER: NativeSpec = NativeSpec::new(
    "__set__",
    Parameters::positional(&["self", "instance", "value"]),
    |vm, args| {
        let (member, object) = (args.receiver(vm), args.required(vm, 1));
        vm.write_member(member, object, Some(args.required(vm, 2)))?;
        Ok(Value::NONE)
    },
);

const DELETE_MEMBER: NativeSpec = NativeSpec::new(
    "__delete__",
    Parameters::positional(&["self", "instance"]),
    |vm, args| {
        vm.write_member(args.receiver(vm), args.required(vm, 1), None)?;
        Ok(Value::NONE)
    },
);

/// An attribute from `__slots__`, and some of those that Rust code computes.
pub static MEMBER_DESCRIPTOR: TypeSpec = TypeSpec {
    methods: &[&methods::REPR, &GET_MEMBER, &SET_MEMBER, &DELETE_MEMBER],
    properties: &[
        MEMBER_NAME,
        QUALIFIED_NAME,
        OWNER,
        PropertySpec::new(
            "__doc__",
            |vm, args| match vm.object::<MemberDescriptor>(args.receiver(vm))?.member {
                Member::Slot { .. } => Ok(Value::NONE),
                Member::Computed(_) => Err(no_doc()),
            },
            None,
        ),
    ],
    ..TypeSpec::built_in(TypeId::MEMBER_DESCRIPTOR)
};

pub static GETSET_DESCRIPTOR: TypeSpec = TypeSpec {
    methods: &[&methods::REPR, &GET_MEMBER, &SET_MEMBER, &DELETE_MEMBER],
    properties: &[
        MEMBER_NAME,
        QUALIFIED_NAME,
        OWNER,
        PropertySpec::new("__doc__", |_vm, _args| Err(no_doc()), None),
    ],
    ..TypeSpec::built_in(TypeId::GETSET_DESCRIPTOR)
};

fn no_doc() -> Raised {
    Raised::not_supported("the docstring of a built-in attribute")
}

fn receiver(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    Ok(vm.object::<BoundMethod>(args.receiver(vm))?.receiver)
}

pub static BOUND_METHOD: TypeSpec = TypeSpec {
    methods: &[
        &methods::REPR,
        &methods::EQ,
        &methods::NE,
        &methods::HASH,
        &CALL,
    ],
    properties: &[
        PropertySpec::member("__self__", receiver),
        PropertySpec::member("__func__", |vm, args| {
            Ok(vm.object::<BoundMethod>(args.receiver(vm))?.function)
        }),
        PropertySpec::new(
            "__doc__",
            |vm, args| {
                let function = vm.innermost_function(args.receiver(vm));
                let name = vm.intern("__doc__")?;
                vm.get_attr(function, name)
            },
            None,
        ),
    ],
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
    let new = dict::try_new(vm)?;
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
        if self.object::<Function>(function)?.details.is_none() {
            self.interrupt()
                .charge_memory(size_of::<FunctionDetails>())?;
        }
        self.change(function, |function: &mut Function| {
            let details = function.details.get_or_insert_with(|| {
                Box::new(FunctionDetails {
                    module_name: Value::UNSET,
                    builtins: Value::UNSET,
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

    pub fn function_attribute(&self, function: Value, name: Symbol) -> Result<MaybeValue, Raised> {
        let Some(attributes) = self.function_attributes(function) else {
            return Ok(MaybeValue::NONE);
        };
        let found = self.find_name(attributes, self.symbol_value(name)?);
        Ok(MaybeValue::from_option(found.map(|(_, value)| value)))
    }

    pub fn set_function_attribute(
        &mut self,
        function: Value,
        name: Symbol,
        value: Value,
    ) -> Result<(), Raised> {
        let name = self.symbol_value(name)?;
        let attributes = if let Some(attributes) = self.function_attributes(function) {
            attributes
        } else {
            let new = dict::try_new(self)?;
            self.change_details(function, |details| details.attributes = new)?;
            new
        };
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
        let Some((index, value)) = self.find_name(attributes, self.symbol_value(name)?) else {
            return Ok(None);
        };
        dict::remove_index::<Dict>(self, attributes, index)?;
        Ok(Some(value))
    }
}

/// The class and the name of a function or a descriptor that is written in Rust. The class is
/// unset for a function that belongs to none.
pub fn owner_and_name(vm: &Vm, value: Value) -> Result<(TypeId, &str), Raised> {
    if let Some(&MemberDescriptor { class, member }) = vm.heap.get(value) {
        return Ok((class, vm.member_name(member)));
    }
    if let Some(function) = vm.heap.get::<crate::heap::HostFunction>(value) {
        let name = vm.heap.str(function.name).ok_or_else(Raised::unset)?;
        return Ok((TypeId::UNSET, name.as_str()));
    }
    let function = vm.object::<NativeFunction>(value)?;
    let class = match function.kind {
        NativeKind::Method(class)
        | NativeKind::ClassMethod(class)
        | NativeKind::StaticMethod(class) => class,
        NativeKind::Function => TypeId::UNSET,
    };
    Ok((class, function.function.name))
}

/// The name with the class, such as `list.append`.
pub fn native_name(vm: &Vm, value: Value) -> Result<String, Raised> {
    let (class, name) = owner_and_name(vm, vm.innermost_function(value))?;
    if class == TypeId::UNSET {
        return Ok(name.to_owned());
    }
    let class = vm.type_object(class).qualified_name();
    Ok(format!("{class}.{name}"))
}

/// Whether `CPython` calls this method of a built-in type for an operator. Its other methods
/// have another type, even if their name looks the same.
pub fn is_slot_wrapper(class: TypeId, name: &str) -> bool {
    if !name.starts_with("__") {
        return false;
    }
    match name {
        "__getitem__" => !matches!(class, TypeId::LIST | TypeId::DICT),
        "__contains__" => !matches!(class, TypeId::DICT | TypeId::SET | TypeId::FROZEN_SET),
        "__reversed__" | "__sizeof__" | "__format__" | "__round__" | "__trunc__" | "__floor__"
        | "__ceil__" | "__getnewargs__" | "__dir__" | "__reduce__" | "__reduce_ex__"
        | "__getstate__" | "__bytes__" | "__subclasses__" | "__set_name__" | "__length_hint__"
        | "__instancecheck__" | "__subclasscheck__" => false,
        _ => true,
    }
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
    if let Some(method) = vm.heap.get::<BoundMethod>(value) {
        let (_, name) = owner_and_name(vm, method.function)?;
        return repr_built_in_method(vm, name, method.receiver, vm.type_of(value));
    }
    let (class, name) = owner_and_name(vm, value)?;
    let class_name = &vm.type_object(class).name;
    let kind = match vm.type_of(value) {
        TypeId::MEMBER_DESCRIPTOR => "member",
        TypeId::GETSET_DESCRIPTOR => "attribute",
        TypeId::METHOD_DESCRIPTOR if is_slot_wrapper(class, name) => "slot wrapper",
        TypeId::METHOD_DESCRIPTOR => "method",
        _ if class == TypeId::UNSET => {
            return vm.heap.alloc_str(&format!("<built-in function {name}>"));
        }
        _ => {
            let class = vm.try_type_value(class)?;
            return repr_built_in_method(vm, name, class, TypeId::BUILT_IN_METHOD);
        }
    };
    vm.heap
        .alloc_str(&format!("<{kind} '{name}' of '{class_name}' objects>"))
}

fn repr_built_in_method(vm: &Vm, name: &str, receiver: Value, id: TypeId) -> Result<Value, Raised> {
    let (class, address) = (vm.type_name(receiver), address(receiver));
    vm.heap.alloc_str(&if id == TypeId::METHOD_WRAPPER {
        format!("<method-wrapper '{name}' of {class} object at {address:#x}>")
    } else {
        format!("<built-in method {name} of {class} object at {address:#x}>")
    })
}

pub fn repr_method(vm: &mut Vm, value: Value) -> Result<Value, Raised> {
    let method = vm.object::<BoundMethod>(value)?;
    let (function, receiver) = (method.function, method.receiver);
    // Any other object can have a name too.
    let name = vm.intern("__qualname__")?;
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
    let is_equal =
        is_same_function(vm, left.function, right.function) && left.receiver == right.receiver;
    Ok(match op {
        Comparison::Eq => MaybeBool::some(is_equal),
        Comparison::Ne => MaybeBool::some(!is_equal),
        _ => MaybeBool::NONE,
    })
}

/// Whether two functions are one. A function that is written in Rust can have several objects,
/// because reading `__get__` of a class method creates one each time.
fn is_same_function(vm: &Vm, left: Value, right: Value) -> bool {
    let native = |value| vm.heap.get::<NativeFunction>(value);
    left == right
        || native(left)
            .zip(native(right))
            .is_some_and(|(left, right)| {
                ptr::eq(left.function, right.function) && left.kind == right.kind
            })
}

pub fn hash_method(vm: &mut Vm, value: Value) -> Result<i64, Raised> {
    let method = vm.object::<BoundMethod>(value)?;
    let (function, receiver) = (method.function, method.receiver);
    let hash = match vm.heap.get::<NativeFunction>(function) {
        // The same for all objects of this function, see `is_same_function`.
        Some(native) => i64::try_from(ptr::from_ref(native.function).addr() >> 4).unwrap_or(0),
        None => vm.hash(function)?,
    };
    Ok(hash ^ crate::protocol::identity_hash(receiver))
}
