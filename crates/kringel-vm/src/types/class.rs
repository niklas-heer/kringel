//! `object`, `type` and creating instances. `build.rs` creates classes.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "register positions are far below the limits of usize"
)]

use crate::builtins;
use crate::error::Raised;
use crate::heap::{Instance, NativeFunction, NativeKind, StaticMethod, Type, TypeId};
use crate::native::{Args, Keywords, NativeSpec, Parameters};
use crate::protocol::identity_hash;
use crate::types::methods::bad_format_spec;
use crate::types::{
    PropertySpec, Special, TypeSpec, annotations, attribute, build, built_in_spec, descriptor,
    dict, is_built_in, list, methods, proxy,
};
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
        &NativeSpec::new(
            "__init__",
            Parameters::SELF.rest().extra_keywords(),
            init_object,
        ),
        &NativeSpec::new("__repr__", Parameters::SELF, |vm, args| {
            let object = args.receiver(vm);
            repr_object(vm, object)
        }),
        &NativeSpec::new("__str__", Parameters::SELF, |vm, args| {
            let object = args.receiver(vm);
            vm.repr(object)
        }),
        &NativeSpec::new(
            "__format__",
            Parameters::positional(&["self", "format_spec"]),
            |vm, args| {
                let (object, spec) = (args.receiver(vm), args.required(vm, 1));
                default_format(vm, object, spec)
            },
        ),
        &NativeSpec::new("__hash__", Parameters::SELF, |vm, args| {
            let hash = identity_hash(args.receiver(vm));
            vm.try_int(hash)
        }),
        &NativeSpec::new("__eq__", ONE, |vm, args| {
            let is_same = args.receiver(vm) == args.required(vm, 1);
            Ok(if is_same {
                Value::TRUE
            } else {
                Value::NOT_IMPLEMENTED
            })
        }),
        &NativeSpec::new("__ne__", ONE, not_equal),
        &NativeSpec::new("__lt__", ONE, no_order),
        &NativeSpec::new("__le__", ONE, no_order),
        &NativeSpec::new("__gt__", ONE, no_order),
        &NativeSpec::new("__ge__", ONE, no_order),
        &attribute::GET_ATTRIBUTE_OF_OBJECT,
        &attribute::SET_ATTRIBUTE_OF_OBJECT,
        &attribute::DELETE_ATTRIBUTE_OF_OBJECT,
        &NativeSpec::new("__dir__", Parameters::SELF, builtins::dir_of_object),
    ],
    class_methods: &[NativeSpec::new(
        "__init_subclass__",
        Parameters::positional(&["cls"]),
        |_vm, _args| Ok(Value::NONE),
    )],
    properties: &[PropertySpec::new(
        "__class__",
        |vm, args| vm.try_type_value(vm.type_of(args.receiver(vm))),
        Some(|vm, args| {
            let given = args.required(vm, 1);
            if vm.heap.get::<Type>(given).is_none() {
                let given = vm.type_name(given);
                return Err(Raised::type_error(format!(
                    "__class__ must be set to a class, not '{given}' object"
                )));
            }
            Err(Raised::not_supported("changing '__class__'"))
        }),
    )],
    can_be_base: true,
    missing: "__doc__ __getstate__ __reduce__ __reduce_ex__ __sizeof__ \
              __subclasshook__",
    ..TypeSpec::built_in(TypeId::OBJECT)
};

pub static TYPE: TypeSpec = TypeSpec {
    new: Some(NativeSpec::new(
        "__new__",
        Parameters::positional(&["cls"]).rest().extra_keywords(),
        build::new_type,
    )),
    class_methods: &[NativeSpec::new(
        "__prepare__",
        Parameters::positional(&["cls"]).rest().extra_keywords(),
        |vm, _args| dict::try_new(vm),
    )],
    methods: &[
        &methods::REPR,
        &methods::OR,
        &methods::ROR,
        &NativeSpec::new("__dir__", Parameters::SELF, builtins::dir_of_class),
        &NativeSpec::new(
            "__instancecheck__",
            Parameters::positional(&["self", "instance"]),
            |vm, args| {
                let (class, object) = (args.receiver(vm), args.required(vm, 1));
                builtins::has_class(vm, object, class).map(Value::bool)
            },
        ),
        &NativeSpec::new(
            "__subclasscheck__",
            Parameters::positional(&["self", "subclass"]),
            |vm, args| {
                let (class, derived) = (args.receiver(vm), args.required(vm, 1));
                builtins::has_base(vm, derived, class).map(Value::bool)
            },
        ),
        &attribute::GET_ATTRIBUTE,
        &attribute::SET_ATTRIBUTE,
        &attribute::DELETE_ATTRIBUTE,
        &NativeSpec::new(
            "__init__",
            Parameters::SELF.rest().extra_keywords(),
            |vm, args| {
                let count = args.rest_len();
                if count != 1 && count != 3 {
                    return Err(Raised::type_error("type.__init__() takes 1 or 3 arguments"));
                }
                if count == 1 && has_keywords(vm, args) {
                    return Err(Raised::type_error(
                        "type.__init__() takes no keyword arguments",
                    ));
                }
                Ok(Value::NONE)
            },
        ),
        &NativeSpec::new("mro", Parameters::SELF, |vm, args| {
            let class = vm.object::<Type>(args.receiver(vm))?.id;
            let order = vm.type_object(class).mro.iter();
            let order = order
                .map(|&id| vm.try_type_value(id))
                .collect::<Result<_, _>>()?;
            list::try_new(vm, order)
        }),
        &NativeSpec::new("__subclasses__", Parameters::SELF, |vm, args| {
            let class = vm.object::<Type>(args.receiver(vm))?.id;
            let classes = vm.type_object(class).subclasses.iter();
            let classes = classes
                .map(|&id| vm.try_type_value(id))
                .collect::<Result<_, _>>()?;
            list::try_new(vm, classes)
        }),
        &NativeSpec::new(
            "__call__",
            Parameters::SELF.rest().extra_keywords(),
            call_type,
        ),
    ],
    properties: &[
        PropertySpec::new(
            "__name__",
            |vm, args| {
                let class = vm.object::<Type>(args.receiver(vm))?.id;
                vm.heap.alloc_str(&vm.type_object(class).name)
            },
            Some(|vm, args| {
                let (class, name) = new_name(vm, args, "__name__")?;
                if name.contains('\0') {
                    return Err(Raised::value_error(
                        "type name must not contain null characters",
                    ));
                }
                vm.types.rename(class, name);
                Ok(Value::NONE)
            }),
        ),
        PropertySpec::new(
            "__qualname__",
            |vm, args| {
                let class = vm.object::<Type>(args.receiver(vm))?.id;
                vm.heap.alloc_str(vm.type_object(class).qualified_name())
            },
            Some(|vm, args| {
                let (class, name) = new_name(vm, args, "__qualname__")?;
                vm.types.set_qualified_name(class, Some(name));
                Ok(Value::NONE)
            }),
        ),
        PropertySpec::new(
            "__bases__",
            |vm, args| {
                let class = vm.object::<Type>(args.receiver(vm))?.id;
                let bases = &vm.type_object(class).bases;
                class_tuple(vm, bases)
            },
            Some(|vm, args| {
                let given = args.required(vm, 1);
                if vm.tuple(given).is_none() {
                    let class = vm.object::<Type>(args.receiver(vm))?.id;
                    let (class, given) = (&vm.type_object(class).name, vm.type_name(given));
                    return Err(Raised::type_error(format!(
                        "can only assign tuple to {class}.__bases__, not {given}"
                    )));
                }
                Err(Raised::not_supported("changing '__bases__'"))
            }),
        ),
        PropertySpec::new(
            "__mro__",
            |vm, args| {
                let class = vm.object::<Type>(args.receiver(vm))?.id;
                class_tuple(vm, &vm.type_object(class).mro)
            },
            None,
        ),
        PropertySpec::member("__base__", |vm, args| {
            let class = vm.object::<Type>(args.receiver(vm))?.id;
            Ok(match vm.type_object(class).base {
                TypeId::UNSET => Value::NONE,
                base => vm.try_type_value(base)?,
            })
        }),
        PropertySpec::new("__dict__", proxy::view, None),
        PropertySpec::new(
            "__module__",
            read_module,
            Some(|vm, args| write_entry(vm, args, "__module__")),
        ),
        PropertySpec::new(
            "__doc__",
            read_doc,
            Some(|vm, args| write_entry(vm, args, "__doc__")),
        ),
        PropertySpec::new(
            "__annotations__",
            read_annotations,
            Some(|vm, args| write_entry(vm, args, "__annotations__")),
        ),
    ],
    can_be_base: true,
    missing: "__basicsize__ __dictoffset__ __flags__ \
              __itemsize__ __text_signature__ __type_params__ \
              __weakrefoffset__",
    ..TypeSpec::built_in(TypeId::TYPE)
};

/// Changes an attribute that has a function only for reading.
fn write_entry(vm: &mut Vm, args: Args, name: &str) -> Result<Value, Raised> {
    let class = vm.object::<Type>(args.receiver(vm))?.id;
    let name = vm.intern(name)?;
    vm.set_class_attribute(class, name, args.required(vm, 1))?;
    Ok(Value::NONE)
}

/// Returns an attribute that the class itself has, and not only a base.
fn own_entry(vm: &Vm, class: TypeId, name: &str) -> Option<Value> {
    let name = vm.find_symbol(name)?;
    vm.type_object(class).attributes.get(name)
}

fn read_module(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let class = vm.object::<Type>(args.receiver(vm))?.id;
    if is_built_in(class) {
        return vm.heap.alloc_str(if annotations::is_hint(class) {
            "types"
        } else {
            "builtins"
        });
    }
    own_entry(vm, class, "__module__").ok_or_else(|| Raised::attribute_error("__module__"))
}

fn read_doc(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let class = vm.object::<Type>(args.receiver(vm))?.id;
    if is_built_in(class) {
        let class = &vm.type_object(class).name;
        return Err(Raised::not_supported(&format!(
            "the attribute '__doc__' of '{class}'"
        )));
    }
    let Some(doc) = own_entry(vm, class, "__doc__") else {
        return Ok(Value::NONE);
    };
    vm.bind(doc, Value::UNSET, class)
}

/// A class without annotations gets a dictionary for them when a program asks.
fn read_annotations(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let class = vm.object::<Type>(args.receiver(vm))?.id;
    if is_built_in(class) {
        let class = &vm.type_object(class).name;
        return Err(Raised::attribute_error(format!(
            "type object '{class}' has no attribute '__annotations__'"
        )));
    }
    if let Some(known) = own_entry(vm, class, "__annotations__") {
        return vm.bind(known, Value::UNSET, class);
    }
    let new = dict::try_new(vm)?;
    let name = vm.intern("__annotations__")?;
    vm.set_class_attribute(class, name, new)?;
    Ok(new)
}

/// Returns a class and its new name.
fn new_name(vm: &mut Vm, args: Args, attribute: &str) -> Result<(TypeId, String), Raised> {
    let class = vm.object::<Type>(args.receiver(vm))?.id;
    let symbol = vm.intern(attribute)?;
    vm.check_mutable(class, symbol)?;
    let value = args.required(vm, 1);
    let Some(name) = vm.heap.str(value) else {
        let (class, given) = (&vm.type_object(class).name, vm.type_name(value));
        return Err(Raised::type_error(format!(
            "can only assign string to {class}.{attribute}, not '{given}'"
        )));
    };
    Ok((class, name.as_str().to_owned()))
}

fn class_tuple(vm: &Vm, classes: &[TypeId]) -> Result<Value, Raised> {
    let classes = classes.iter().map(|&id| vm.try_type_value(id));
    vm.heap
        .alloc_tuple(&classes.collect::<Result<Vec<_>, _>>()?)
}

/// Creating objects.
impl Vm {
    /// Calls a class with the `count` arguments after the register at `position`. That
    /// register is free for the call, which can also change the arguments.
    ///
    /// **A collection can happen inside.** The registers keep the arguments alive.
    pub fn instantiate(
        &mut self,
        id: TypeId,
        position: usize,
        count: usize,
        keywords: Keywords,
    ) -> Result<Value, Raised> {
        self.can_collect_in_call(Value::UNSET, keywords);
        let (object, needs_init) = self.create(id, position, count, keywords)?;
        if !needs_init {
            return Ok(object);
        }
        self.initialize(object, position, count, keywords)
    }

    /// Creates an object like [`Vm::instantiate`], and returns whether its `__init__` must
    /// run now. The arguments are still there then.
    ///
    /// **A collection can happen inside.** The registers keep the arguments alive, but nothing keeps
    /// the new object afterwards.
    pub fn create(
        &mut self,
        id: TypeId,
        position: usize,
        count: usize,
        keywords: Keywords,
    ) -> Result<(Value, bool), Raised> {
        self.can_collect_in_call(Value::UNSET, keywords);
        let class = self.type_object(id);
        let has_default_init = class.flags.has_default_init();
        if class.flags.has_default_new() {
            if has_default_init && (count > 0 || !keywords.is_empty(self)) {
                return Err(self.no_arguments(id));
            }
            return Ok((self.try_alloc_as(Instance {}, id)?, !has_default_init));
        }
        // Built-in constructors with `object.__init__` (such as `range`, `int`, `str`)
        // run directly from `TypeSpec::new` without filling their attribute tables.
        // `type.__init__` only checks the arguments, and `type.__new__` has done that.
        if is_built_in(id) && (has_default_init || id == TypeId::TYPE) {
            let Some(new) = built_in_spec(id).and_then(|spec| spec.new.as_ref()) else {
                let name = self.class_name(id);
                return Err(Raised::type_error(format!(
                    "cannot create '{name}' instances"
                )));
            };
            let class = self.try_type_value(id)?;
            self.interpreter.set_register(position, class);
            let object = self.with_stack(|vm| {
                vm.call_native(
                    new,
                    NativeKind::StaticMethod(id),
                    position,
                    count + 1,
                    keywords,
                )
            })?;
            return Ok((object, false));
        }
        let new = self.special_value_of(id, Special::New)?;
        if new == Value::UNSET {
            let name = &self.type_object(id).name;
            return Err(Raised::type_error(format!(
                "cannot create '{name}' instances"
            )));
        }
        let class = self.try_type_value(id)?;
        if has_default_init && self.heap.get::<NativeFunction>(new).is_some() {
            self.interpreter.set_register(position, class);
            let object = self.call_with(new, position, count + 1, keywords)?;
            return Ok((object, false));
        }
        let new = self.constructor(id, new)?;
        // `__init__` needs the arguments too, and a call can change its registers.
        let object = self.with_registers(count + 2, &[new, class], |vm, copy| {
            let copy = copy + 1;
            for index in 1..=count {
                let value = vm.interpreter.register(position + index);
                vm.interpreter.set_register(copy + index, value);
            }
            vm.call_with(new, copy, count + 1, keywords)
        })?;
        // The object can belong to a subclass that has an `__init__` of its own.
        let has_init = !self
            .type_object(self.type_of(object))
            .flags
            .has_default_init();
        Ok((object, has_init && self.is_instance(object, id)))
    }

    /// Returns the function to create an object, from the entry `__new__` of a class. It is
    /// called with the class as its first argument.
    ///
    /// **A collection can happen inside**, in `__get__`. This function keeps `new` alive as long
    /// as it needs it.
    pub fn constructor(&mut self, id: TypeId, new: Value) -> Result<Value, Raised> {
        self.can_collect_but_keeps(&[new]);
        if self.type_of(new) == TypeId::STATIC_METHOD {
            // This is the usual way, because every function in a class becomes one.
            return Ok(self.object::<StaticMethod>(new)?.function);
        }
        self.bind(new, Value::UNSET, id)
    }

    /// Calls `__init__` with the `count` arguments after the register at `position`.
    ///
    /// **A collection can happen inside.** This function keeps the object alive during the call.
    /// `keywords` must be a root.
    pub fn initialize(
        &mut self,
        object: Value,
        position: usize,
        count: usize,
        keywords: Keywords,
    ) -> Result<Value, Raised> {
        self.can_collect_in_call(object, keywords);
        // `__init__` can assign another value to `self`.
        self.with_registers(2, &[object], |vm, own| {
            let init = vm.special_value_of(vm.type_of(object), Special::Init)?;
            let result = if vm.takes_object(init) {
                vm.interpreter.set_register(position, object);
                vm.call_with(init, position, count + 1, keywords)?
            } else {
                let init = vm.bind(init, object, vm.type_of(object))?;
                vm.interpreter.set_register(own + 1, init);
                vm.call_with(init, position + 1, count, keywords)?
            };
            if result != Value::NONE {
                return Err(vm.wrong_init_result(result));
            }
            Ok(object)
        })
    }

    #[cold]
    #[inline(never)]
    pub fn wrong_init_result(&self, result: Value) -> Raised {
        let name = self.type_name(result);
        Raised::type_error(format!("__init__() should return None, not '{name}'"))
    }

    /// The error for arguments to a class without an `__init__` and a `__new__`.
    #[cold]
    pub fn no_arguments(&self, id: TypeId) -> Raised {
        let name = &self.type_object(id).name;
        Raised::type_error(format!("{name}() takes no arguments"))
    }
}

fn has_keywords(vm: &Vm, args: Args) -> bool {
    let keywords = args.extra_keywords(vm);
    keywords.is_some_and(|keywords| !Keywords::Dict(keywords).is_empty(vm))
}

fn has_more_arguments(vm: &Vm, args: Args) -> bool {
    args.rest_len() > 0 || has_keywords(vm, args)
}

/// `object` has no order.
const fn no_order(_vm: &mut Vm, _args: Args) -> Result<Value, Raised> {
    Ok(Value::NOT_IMPLEMENTED)
}

/// `object.__new__(cls)`
fn new_object(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let id = args.class(vm, TypeId::OBJECT)?;
    let class = vm.type_object(id);
    if class.layout != TypeId::OBJECT {
        return Err(vm.wrong_new(id));
    }
    if has_more_arguments(vm, args) {
        if !class.flags.has_default_new() {
            return Err(Raised::type_error(
                "object.__new__() takes exactly one argument (the type to instantiate)",
            ));
        }
        if class.flags.has_default_init() {
            let name = &class.name;
            return Err(Raised::type_error(format!("{name}() takes no arguments")));
        }
    }
    vm.try_alloc_as(Instance {}, id)
}

impl Vm {
    /// The error of `object.__new__` for a class with other parts than `object`. It names the
    /// nearest class whose `__new__` is not written in Python.
    #[cold]
    fn wrong_new(&self, id: TypeId) -> Raised {
        let layout = self.type_object(id).layout;
        let new = self.special_of(layout, Special::New);
        let mut nearest = id;
        while nearest != layout && self.special_of(nearest, Special::New) != new {
            nearest = self.type_object(nearest).base;
        }
        let (name, nearest) = (&self.type_object(id).name, &self.type_object(nearest).name);
        Raised::type_error(format!(
            "object.__new__({name}) is not safe, use {nearest}.__new__()"
        ))
    }
}

/// `object.__init__(self)`
fn init_object(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    if has_more_arguments(vm, args) {
        let class = vm.type_object(vm.type_of(args.receiver(vm)));
        if !class.flags.has_default_init() {
            return Err(Raised::type_error(
                "object.__init__() takes exactly one argument (the instance to initialize)",
            ));
        }
        if class.flags.has_default_new() {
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
    match answer.into_option() {
        None | Some(Value::NOT_IMPLEMENTED) => Ok(Value::NOT_IMPLEMENTED),
        Some(answer) => vm.truth(answer).map(|is_equal| Value::bool(!is_equal)),
    }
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
    if is_built_in(id) {
        return vm.class_name(id).to_owned();
    }
    let module = vm.find_symbol("__module__");
    let module = module.and_then(|name| class.attributes.get(name));
    match module.and_then(|module| vm.heap.str(module)) {
        Some(module) if module.as_str() != "builtins" => {
            format!("{}.{}", module.as_str(), class.qualified_name())
        }
        _ => class.name.as_ref().to_owned(),
    }
}

/// `repr` of an object of a built-in type without a function of its own in `protocol.rs`.
pub fn default_repr(vm: &mut Vm, value: Value) -> Result<Value, Raised> {
    if vm.wrapped_function(value) != Value::UNSET {
        return vm.with_stack(|vm| descriptor::repr_wrapper(vm, value));
    }
    repr_object(vm, value)
}

/// `object.__repr__`, such as `<C object at 0x7f0012345678>`.
fn repr_object(vm: &Vm, value: Value) -> Result<Value, Raised> {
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
    let Some(text) = vm.heap.str(spec) else {
        return Err(bad_format_spec(vm, spec));
    };
    if text.as_str().is_empty() {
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
