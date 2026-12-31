//! `object`, `type`, creating instances, and the types that only classes use.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "register positions are far below the limits of usize"
)]

use crate::error::Raised;
use crate::heap::{ClassMethod, Instance, StaticMethod, Type, TypeId};
use crate::native::{Args, Keywords, NativeSpec, Parameters};
use crate::protocol::identity_hash;
use crate::types::attribute::Binding;
use crate::types::{Comparison, PropertySpec, Special, TypeSpec, is_built_in, methods};
use crate::value::Value;
use crate::vm::Vm;

const ONE: Parameters = Parameters::positional(&["self", "other"]);

pub static OBJECT: TypeSpec = TypeSpec {
    base: None,
    new: Some(NativeSpec::new(
        "__new__",
        Parameters::positional(&["cls"]).rest().extra_keywords(),
        new_object,
    )),
    methods: &[
        NativeSpec::new(
            "__init__",
            Parameters::SELF.rest().extra_keywords(),
            init_object,
        ),
        NativeSpec::new("__repr__", Parameters::SELF, |vm, args| {
            let object = args.receiver(vm);
            default_repr(vm, object)
        }),
        NativeSpec::new("__str__", Parameters::SELF, |vm, args| {
            let object = args.receiver(vm);
            vm.repr(object)
        }),
        NativeSpec::new(
            "__format__",
            Parameters::positional(&["self", "format_spec"]),
            |vm, args| {
                let (object, spec) = (args.receiver(vm), args.required(vm, 1));
                default_format(vm, object, spec)
            },
        ),
        NativeSpec::new("__hash__", Parameters::SELF, |vm, args| {
            let hash = identity_hash(args.receiver(vm));
            Ok(vm.int(hash))
        }),
        NativeSpec::new("__eq__", ONE, |vm, args| {
            let is_same = args.receiver(vm) == args.required(vm, 1);
            Ok(if is_same {
                Value::TRUE
            } else {
                Value::NOT_IMPLEMENTED
            })
        }),
        NativeSpec::new("__ne__", ONE, not_equal),
    ],
    can_be_base: true,
    ..TypeSpec::built_in(TypeId::OBJECT)
};

pub static TYPE: TypeSpec = TypeSpec {
    new: Some(NativeSpec::new(
        "__new__",
        Parameters::positional(&["cls"]).rest().extra_keywords(),
        new_type,
    )),
    methods: &[NativeSpec::new(
        "__call__",
        Parameters::SELF.rest().extra_keywords(),
        call_type,
    )],
    properties: &[PropertySpec::new(
        "__name__",
        |vm, args| {
            let class = vm.object::<Type>(args.receiver(vm))?.id;
            vm.heap.alloc_str(&vm.type_object(class).name)
        },
        None,
    )],
    can_be_base: true,
    ..TypeSpec::built_in(TypeId::TYPE)
};

pub static PROPERTY: TypeSpec = TypeSpec {
    new: Some(NEW_LATER),
    ..TypeSpec::built_in(TypeId::PROPERTY)
};

pub static CLASS_METHOD: TypeSpec = TypeSpec {
    new: Some(NativeSpec::new(
        "__new__",
        Parameters::positional(&["cls", "function"]),
        |vm, args| {
            let class = args.class(vm, TypeId::CLASS_METHOD)?;
            let function = args.required(vm, 1);
            Ok(vm.alloc_as(ClassMethod { function }, class))
        },
    )),
    ..TypeSpec::built_in(TypeId::CLASS_METHOD)
};

pub static STATIC_METHOD: TypeSpec = TypeSpec {
    new: Some(NativeSpec::new(
        "__new__",
        Parameters::positional(&["cls", "function"]),
        |vm, args| {
            let class = args.class(vm, TypeId::STATIC_METHOD)?;
            let function = args.required(vm, 1);
            Ok(vm.alloc_as(StaticMethod { function }, class))
        },
    )),
    ..TypeSpec::built_in(TypeId::STATIC_METHOD)
};

pub static SUPER: TypeSpec = TypeSpec {
    new: Some(NEW_LATER),
    ..TypeSpec::built_in(TypeId::SUPER)
};

pub static MAPPING_PROXY: TypeSpec = TypeSpec {
    methods: &[
        methods::LEN,
        methods::ITER,
        methods::CONTAINS,
        methods::GET_ITEM,
        methods::REPR,
        methods::EQ,
        methods::NE,
    ],
    hashable: false,
    ..TypeSpec::built_in(TypeId::MAPPING_PROXY)
};

/// The constructor of a type that programs cannot create objects of yet.
pub const NEW_LATER: NativeSpec = NativeSpec::new(
    "__new__",
    Parameters::positional(&["cls"]).rest().extra_keywords(),
    |vm, args| {
        let class = args.class(vm, TypeId::OBJECT)?;
        let layout = vm.type_object(class).layout;
        let name = &vm.type_object(layout).name;
        Err(Raised::not_supported(&format!(
            "creating a '{name}' object"
        )))
    },
);

/// Creating objects.
impl Vm {
    /// Calls a class with the `count` arguments after the register at `position`. That
    /// register is free for the call, which can also change the arguments.
    pub fn instantiate(
        &mut self,
        id: TypeId,
        position: usize,
        count: usize,
        keywords: Keywords,
    ) -> Result<Value, Raised> {
        let class = self.type_object(id);
        let (new, init) = (class.special(Special::New), class.special(Special::Init));
        let has_default_init = init == self.default_init();
        if class.has_default_new {
            if has_default_init && (count > 0 || !keywords.is_empty(self)) {
                let name = &self.type_object(id).name;
                return Err(Raised::type_error(format!("{name}() takes no arguments")));
            }
            let object = self.alloc_as(Instance {}, id);
            if has_default_init {
                return Ok(object);
            }
            return self.initialize(object, position, count, keywords);
        }
        if new == Value::UNSET {
            let name = &self.type_object(id).name;
            return Err(Raised::type_error(format!(
                "cannot create '{name}' instances"
            )));
        }
        let class = self.type_object(id).value;
        if has_default_init {
            self.interpreter.set_register(position, class);
            return self.call_with(new, position, count + 1, keywords);
        }
        // `__init__` needs the arguments too, and a call can change its registers.
        let object = self.with_registers(count + 1, [class], |vm, copy| {
            for index in 1..=count {
                let value = vm.interpreter.register(position + index);
                vm.interpreter.set_register(copy + index, value);
            }
            vm.call_with(new, copy, count + 1, keywords)
        })?;
        if !self.is_instance(object, id) {
            return Ok(object);
        }
        self.initialize(object, position, count, keywords)
    }

    fn default_init(&self) -> Value {
        self.type_object(TypeId::OBJECT).special(Special::Init)
    }

    /// Calls `__init__` with the `count` arguments after the register at `position`.
    fn initialize(
        &mut self,
        object: Value,
        position: usize,
        count: usize,
        keywords: Keywords,
    ) -> Result<Value, Raised> {
        // `__init__` can assign another value to `self`.
        self.with_registers(2, [object], |vm, own| {
            let init = vm.special(object, Special::Init);
            let result = if vm.takes_object(init) {
                vm.interpreter.set_register(position, object);
                vm.call_with(init, position, count + 1, keywords)?
            } else {
                let binding = Binding {
                    name: Special::Init.symbol(),
                    object,
                    owner: vm.type_of(object),
                };
                let init = vm.bind(init, binding)?;
                vm.interpreter.set_register(own + 1, init);
                vm.call_with(init, position + 1, count, keywords)?
            };
            if result != Value::NONE {
                let name = vm.type_name(result);
                return Err(Raised::type_error(format!(
                    "__init__() should return None, not '{name}'"
                )));
            }
            Ok(object)
        })
    }
}

fn has_more_arguments(vm: &Vm, args: Args) -> bool {
    let keywords = args
        .extra_keywords(vm)
        .map_or(Keywords::None, Keywords::Dict);
    args.rest_len() > 0 || !keywords.is_empty(vm)
}

/// `object.__new__(cls)`
fn new_object(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let id = args.class(vm, TypeId::OBJECT)?;
    let class = vm.type_object(id);
    if has_more_arguments(vm, args) {
        if !class.has_default_new {
            return Err(Raised::type_error(
                "object.__new__() takes exactly one argument (the type to instantiate)",
            ));
        }
        if class.special(Special::Init) == vm.default_init() {
            let name = &class.name;
            return Err(Raised::type_error(format!("{name}() takes no arguments")));
        }
    }
    if class.layout != TypeId::OBJECT {
        let (name, layout) = (&class.name, &vm.type_object(class.layout).name);
        return Err(Raised::type_error(format!(
            "object.__new__({name}) is not safe, use {layout}.__new__()"
        )));
    }
    Ok(vm.alloc_as(Instance {}, id))
}

/// `object.__init__(self)`
fn init_object(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    if has_more_arguments(vm, args) {
        let class = vm.type_object(vm.type_of(args.receiver(vm)));
        if class.special(Special::Init) != vm.default_init() {
            return Err(Raised::type_error(
                "object.__init__() takes exactly one argument (the instance to initialize)",
            ));
        }
        if class.has_default_new {
            let name = &class.name;
            return Err(Raised::type_error(format!(
                "{name}.__init__() takes exactly one argument (the instance to initialize)"
            )));
        }
    }
    Ok(Value::NONE)
}

/// `object.__ne__` is the opposite of `__eq__`.
fn not_equal(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let (left, right) = (args.receiver(vm), args.required(vm, 1));
    let answer = vm.call_special(left, Special::Eq, &[right])?;
    match answer {
        None | Some(Value::NOT_IMPLEMENTED) => Ok(Value::NOT_IMPLEMENTED),
        Some(answer) => vm.truth(answer).map(|is_equal| Value::bool(!is_equal)),
    }
}

/// `type(object)` returns the class of an object. With three arguments, it creates one.
fn new_type(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let class = args.class(vm, TypeId::TYPE)?;
    let count = args.rest_len();
    if let Some(object) = args.rest(vm, 0)
        && count == 1
        && class == TypeId::TYPE
        && args.extra_keywords(vm).is_none()
    {
        return Ok(vm.type_object(vm.type_of(object)).value);
    }
    if count == 3 {
        return Err(Raised::not_supported("creating a class with 'type'"));
    }
    Err(Raised::type_error("type() takes 1 or 3 arguments"))
}

/// `type.__call__(cls, ...)`
fn call_type(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let class = vm.object::<Type>(args.receiver(vm))?.id;
    let keywords = args
        .extra_keywords(vm)
        .map_or(Keywords::None, Keywords::Dict);
    vm.instantiate(class, args.start(), args.rest_len(), keywords)
}

/// The name of a class with its module in front, as `repr` shows it.
fn full_name(vm: &Vm, id: TypeId) -> String {
    let class = vm.type_object(id);
    let module = vm.find_symbol("__module__");
    let module = module.and_then(|name| class.attributes.get(name));
    match module.and_then(|module| vm.heap.str(module)) {
        Some(module) if !is_built_in(id) => format!("{}.{}", module.as_str(), class.name),
        _ => class.name.clone(),
    }
}

/// `repr` of an object without a rule of its own, such as `<C object at 0x7f0012345678>`.
pub fn default_repr(vm: &Vm, value: Value) -> Result<Value, Raised> {
    let name = full_name(vm, vm.type_of(value));
    let address = address(value);
    vm.heap
        .alloc_str(&format!("<{name} object at {address:#x}>"))
}

/// The number that `repr` shows for an object.
pub fn address(value: Value) -> usize {
    value.as_heap_pointer().map_or(0, <*mut ()>::addr)
}

/// `format` of an object without a rule of its own.
pub fn default_format(vm: &mut Vm, value: Value, spec: Value) -> Result<Value, Raised> {
    let is_empty = vm
        .heap
        .str(spec)
        .is_none_or(|spec| spec.as_str().is_empty());
    if is_empty {
        return vm.str(value);
    }
    let name = vm.type_name(value);
    Err(Raised::type_error(format!(
        "unsupported format string passed to {name}.__format__"
    )))
}

pub fn repr_type(vm: &Vm, value: Value) -> Result<Value, Raised> {
    let id = vm.object::<Type>(value)?.id;
    vm.heap
        .alloc_str(&format!("<class '{}'>", full_name(vm, id)))
}

pub fn repr_super(_vm: &mut Vm, _value: Value) -> Result<Value, Raised> {
    Err(Raised::not_supported("the repr of 'super'"))
}

pub fn proxy_len(_vm: &mut Vm, _proxy: Value) -> Result<usize, Raised> {
    Err(Raised::not_supported("the length of a 'mappingproxy'"))
}

pub fn proxy_iter(_vm: &mut Vm, _proxy: Value) -> Result<Value, Raised> {
    Err(Raised::not_supported("iterating over a 'mappingproxy'"))
}

pub fn proxy_contains(_vm: &mut Vm, _proxy: Value, _key: Value) -> Result<bool, Raised> {
    Err(Raised::not_supported("searching in a 'mappingproxy'"))
}

pub fn proxy_get_item(_vm: &mut Vm, _proxy: Value, _key: Value) -> Result<Value, Raised> {
    Err(Raised::not_supported("reading from a 'mappingproxy'"))
}

pub fn repr_proxy(_vm: &mut Vm, _proxy: Value) -> Result<Value, Raised> {
    Err(Raised::not_supported("the repr of a 'mappingproxy'"))
}

pub fn compare_proxies(
    _vm: &mut Vm,
    _op: Comparison,
    _left: Value,
    _right: Value,
) -> Result<Option<bool>, Raised> {
    Err(Raised::not_supported("comparing a 'mappingproxy'"))
}
