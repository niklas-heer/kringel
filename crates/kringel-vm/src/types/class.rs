//! `object`, `type`, creating instances, and the types that only classes use.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "register positions are far below the limits of usize"
)]

use crate::error::Raised;
use crate::heap::{
    CellObject, ClassMethod, Dict, Instance, NativeFunction, NativeKind, StaticMethod, Type, TypeId,
};
use crate::native::{Args, Keywords, NativeSpec, Parameters};
use crate::protocol::identity_hash;
use crate::types::attribute::Binding;
use crate::types::{
    Comparison, NameTable, NewClass, PropertySpec, Special, TypeSpec, built_in_spec, dict,
    is_built_in, methods,
};
use crate::value::{MaybeBool, Value};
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
            default_repr(vm, object)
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
            Ok(vm.int(hash))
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
    ],
    properties: &[PropertySpec::new(
        "__class__",
        |vm, args| Ok(vm.type_value(vm.type_of(args.receiver(vm)))),
        Some(|_vm, _args| Err(Raised::not_supported("changing '__class__'"))),
    )],
    can_be_base: true,
    missing: "__delattr__ __dir__ __doc__ __ge__ __getattribute__ __getstate__ __gt__ \
              __init_subclass__ __le__ __lt__ __reduce__ __reduce_ex__ __setattr__ __sizeof__ \
              __subclasshook__",
    ..TypeSpec::built_in(TypeId::OBJECT)
};

pub static TYPE: TypeSpec = TypeSpec {
    new: Some(NativeSpec::new(
        "__new__",
        Parameters::positional(&["cls"]).rest().extra_keywords(),
        new_type,
    )),
    methods: &[
        &methods::REPR,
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
            Some(|_vm, _args| Err(Raised::not_supported("changing '__bases__'"))),
        ),
        PropertySpec::new(
            "__mro__",
            |vm, args| {
                let class = vm.object::<Type>(args.receiver(vm))?.id;
                class_tuple(vm, &vm.type_object(class).mro)
            },
            None,
        ),
    ],
    can_be_base: true,
    missing: "__annotations__ __base__ __basicsize__ __dict__ __dictoffset__ __flags__ \
              __instancecheck__ __itemsize__ __module__ __or__ __prepare__ __ror__ \
              __subclasscheck__ __subclasses__ __text_signature__ __type_params__ \
              __weakrefoffset__ mro",
    ..TypeSpec::built_in(TypeId::TYPE)
};

pub static PROPERTY: TypeSpec = TypeSpec {
    new: Some(NEW_LATER),
    missing: "__delete__ __get__ __isabstractmethod__ __set__ __set_name__ deleter fdel fget \
              fset getter setter",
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
    missing: "__dict__ __func__ __get__ __isabstractmethod__ __wrapped__",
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
    missing: "__call__ __dict__ __func__ __get__ __isabstractmethod__ __wrapped__",
    ..TypeSpec::built_in(TypeId::STATIC_METHOD)
};

pub static SUPER: TypeSpec = TypeSpec {
    new: Some(NEW_LATER),
    missing: "__get__ __self__ __self_class__ __thisclass__",
    ..TypeSpec::built_in(TypeId::SUPER)
};

pub static MAPPING_PROXY: TypeSpec = TypeSpec {
    methods: &[
        &methods::LEN,
        &methods::ITER,
        &methods::CONTAINS,
        &methods::GET_ITEM,
        &methods::REPR,
        &methods::EQ,
        &methods::NE,
    ],
    missing: "__class_getitem__ __ior__ __or__ __reversed__ __ror__ copy get items keys values",
    ..TypeSpec::built_in(TypeId::MAPPING_PROXY)
};

/// Returns a class and its new name.
fn new_name(vm: &Vm, args: Args, attribute: &str) -> Result<(TypeId, String), Raised> {
    let class = vm.object::<Type>(args.receiver(vm))?.id;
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
    let classes = classes.iter().map(|&id| vm.type_value(id));
    vm.heap.alloc_tuple(&classes.collect::<Vec<_>>())
}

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
        let (object, needs_init) = self.create(id, position, count, keywords)?;
        if !needs_init {
            return Ok(object);
        }
        self.initialize(object, position, count, keywords)
    }

    /// Creates an object like [`Vm::instantiate`], and returns whether its `__init__` must
    /// run now. The arguments are still there then.
    pub fn create(
        &mut self,
        id: TypeId,
        position: usize,
        count: usize,
        keywords: Keywords,
    ) -> Result<(Value, bool), Raised> {
        let class = self.type_object(id);
        let has_default_init = class.flags.has_default_init();
        if class.has_default_new {
            if has_default_init && (count > 0 || !keywords.is_empty(self)) {
                return Err(self.no_arguments(id));
            }
            return Ok((self.alloc_as(Instance {}, id), !has_default_init));
        }
        // Built-in constructors with `object.__init__` (such as `range`, `int`, `str`)
        // run directly from `TypeSpec::new` without filling their attribute tables.
        if is_built_in(id) && has_default_init {
            let Some(new) = built_in_spec(id).and_then(|spec| spec.new.as_ref()) else {
                let name = &self.type_object(id).name;
                return Err(Raised::type_error(format!(
                    "cannot create '{name}' instances"
                )));
            };
            let class = self.type_value(id);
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
        let class = self.type_value(id);
        if has_default_init && self.heap.get::<NativeFunction>(new).is_some() {
            self.interpreter.set_register(position, class);
            let object = self.call_with(new, position, count + 1, keywords)?;
            return Ok((object, false));
        }
        // `__init__` needs the arguments too, and a call can change its registers.
        let object = self.with_registers(count + 1, &[class], |vm, copy| {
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

    /// Calls `__init__` with the `count` arguments after the register at `position`.
    pub fn initialize(
        &mut self,
        object: Value,
        position: usize,
        count: usize,
        keywords: Keywords,
    ) -> Result<Value, Raised> {
        // `__init__` can assign another value to `self`.
        self.with_registers(2, &[object], |vm, own| {
            let init = vm.special_value_of(vm.type_of(object), Special::Init)?;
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

/// Creating classes.
impl Vm {
    /// Runs a class statement: `body` fills a new namespace, and the class gets its
    /// contents. `keywords` is a dictionary or unset. All values must be in registers.
    pub fn build_class(
        &mut self,
        body: Value,
        name: Value,
        bases: Value,
        keywords: Value,
    ) -> Result<Value, Raised> {
        if keywords != Value::UNSET && !Keywords::Dict(keywords).is_empty(self) {
            return Err(Raised::not_supported("keywords in a class statement"));
        }
        let mut base_ids = Vec::new();
        for &base in self.tuple(bases).unwrap_or_default() {
            if self.type_of(base) != TypeId::TYPE {
                let name = self.type_name(base);
                return Err(Raised::not_supported(&format!(
                    "a base of the type '{name}'"
                )));
            }
            base_ids.push(self.object::<Type>(base)?.id);
        }
        if base_ids.is_empty() {
            base_ids.push(TypeId::OBJECT);
        }
        let namespace = dict::new(self);
        self.with_roots(&[namespace], |vm| {
            vm.call_values(body, None, &[namespace], Keywords::None)?;
            // From here on, only a `__hash__` of a key could run Python code, and all keys
            // are strings.
            vm.without_collection(|vm| vm.class_from(name, &base_ids, namespace))
        })
    }

    /// Creates a class with the contents of a namespace.
    fn class_from(
        &mut self,
        name: Value,
        bases: &[TypeId],
        namespace: Value,
    ) -> Result<Value, Raised> {
        self.check_bases(bases)?;
        let mut attributes = NameTable::new();
        let mut qualified_name = None;
        let mut cell = None;
        let mut index = 0;
        while let Some(entry) = dict::next_entry::<Dict>(self, namespace, index)? {
            index = entry.next;
            let Some(text) = self.heap.str(entry.key) else {
                continue;
            };
            let text = text.as_str().to_owned();
            let symbol = self.intern(&text);
            self.check_class_attribute(symbol)?;
            let value = match text.as_str() {
                "__qualname__" => {
                    qualified_name = Some(self.checked_name(entry.item)?);
                    continue;
                }
                "__classcell__" => {
                    cell = Some(self.checked_cell(entry.item)?);
                    continue;
                }
                "__new__" => self.wrap_function(entry.item, false),
                "__init_subclass__" | "__class_getitem__" => self.wrap_function(entry.item, true),
                _ => entry.item,
            };
            if self.has_special(value, Special::SetName) {
                return Err(Raised::not_supported("'__set_name__'"));
            }
            attributes.set(symbol, value)?;
        }
        let doc = self.intern("__doc__");
        if attributes.get(doc).is_none() {
            attributes.set(doc, Value::NONE)?;
        }
        let mro = self.resolution_order(bases)?;
        if mro
            .iter()
            .any(|&class| self.has_special_of(class, Special::InitSubclass))
        {
            return Err(Raised::not_supported("'__init_subclass__' of a base"));
        }
        // Equal objects need equal hashes, so a class must define both.
        let hash = Special::Hash.symbol();
        if attributes.get(Special::Eq.symbol()).is_some() && attributes.get(hash).is_none() {
            attributes.set(hash, Value::NONE)?;
        }
        let name = self.heap.str(name).map_or("", |name| name.as_str());
        let id = self.add_class(NewClass {
            name: name.to_owned(),
            bases: bases.to_vec(),
            mro,
            metaclass: TypeId::TYPE,
            attributes,
        })?;
        self.types.set_qualified_name(id, qualified_name);
        let class = self.type_value(id);
        if let Some(cell) = cell {
            self.object_mut::<CellObject>(cell)?.value = class;
        }
        Ok(class)
    }

    fn checked_name(&self, name: Value) -> Result<String, Raised> {
        let Some(text) = self.heap.str(name) else {
            let given = self.type_name(name);
            return Err(Raised::type_error(format!(
                "type __qualname__ must be a str, not {given}"
            )));
        };
        Ok(text.as_str().to_owned())
    }

    fn checked_cell(&mut self, cell: Value) -> Result<Value, Raised> {
        if self.heap.get::<CellObject>(cell).is_some() {
            return Ok(cell);
        }
        let class = repr_type(self, self.type_value(self.type_of(cell)))?;
        let class = self.heap.str(class).map_or("", |class| class.as_str());
        Err(Raised::type_error(format!(
            "__classcell__ must be a nonlocal cell, not {class}"
        )))
    }

    /// A few methods work without an instance, even if the program does not say so.
    fn wrap_function(&self, value: Value, is_class_method: bool) -> Value {
        if self.type_of(value) != TypeId::FUNCTION {
            return value;
        }
        let function = value;
        if is_class_method {
            self.heap.alloc(ClassMethod { function })
        } else {
            self.heap.alloc(StaticMethod { function })
        }
    }

    /// Checks whether instances can have the parts of all these types.
    fn check_bases(&self, bases: &[TypeId]) -> Result<(), Raised> {
        let mut layout = TypeId::OBJECT;
        for &base in bases {
            let class = self.type_object(base);
            let name = &class.name;
            if !class.can_be_base {
                return Err(if is_later_base(base) {
                    Raised::not_supported(&format!("'{name}' as a base"))
                } else {
                    Raised::type_error(format!("type '{name}' is not an acceptable base type"))
                });
            }
            if class.layout == TypeId::TYPE {
                return Err(Raised::not_supported("a metaclass"));
            }
            if class.layout != TypeId::OBJECT {
                if layout != TypeId::OBJECT && layout != class.layout {
                    return Err(Raised::type_error(
                        "multiple bases have instance lay-out conflict",
                    ));
                }
                layout = class.layout;
            }
        }
        Ok(())
    }

    /// Computes the order in which attributes are searched, without the class itself. This
    /// is the C3 algorithm: every class comes before its bases, and the order of the bases
    /// stays in each class.
    fn resolution_order(&self, bases: &[TypeId]) -> Result<Vec<TypeId>, Raised> {
        let duplicate = bases.iter().enumerate().find(|&(index, base)| {
            let later = bases.iter().skip(index.saturating_add(1));
            later.into_iter().any(|other| other == base)
        });
        if let Some((_, &base)) = duplicate {
            let name = &self.type_object(base).name;
            return Err(Raised::type_error(format!("duplicate base class {name}")));
        }
        let mut lists: Vec<&[TypeId]> = bases
            .iter()
            .map(|&base| self.type_object(base).mro.as_ref())
            .collect();
        if let &[only] = lists.as_slice() {
            return Ok(only.to_vec());
        }
        lists.push(bases);
        let mut order = Vec::new();
        loop {
            lists.retain(|list| !list.is_empty());
            if lists.is_empty() {
                return Ok(order);
            }
            let is_free = |class: &TypeId| {
                let mut rest = lists.iter().filter_map(|list| list.get(1..));
                !rest.any(|rest| rest.contains(class))
            };
            let mut heads = lists.iter().filter_map(|list| list.first());
            let Some(&next) = heads.find(|class| is_free(class)) else {
                return Err(self.no_order(&lists));
            };
            for list in &mut lists {
                if let Some((first, rest)) = list.split_first()
                    && *first == next
                {
                    *list = rest;
                }
            }
            order.push(next);
        }
    }

    #[cold]
    fn no_order(&self, lists: &[&[TypeId]]) -> Raised {
        let mut classes: Vec<TypeId> = Vec::new();
        for &class in lists.iter().filter_map(|list| list.first()) {
            if !classes.contains(&class) {
                classes.push(class);
            }
        }
        let names = classes.iter().map(|&id| self.type_object(id).name.as_ref());
        let names = names.collect::<Vec<_>>().join(", ");
        Raised::type_error(format!(
            "Cannot create a consistent method resolution\norder (MRO) for bases {names}"
        ))
    }
}

/// Whether `CPython` accepts this type as a base, but the engine does not yet.
const fn is_later_base(id: TypeId) -> bool {
    matches!(
        id,
        TypeId::PROPERTY
            | TypeId::CLASS_METHOD
            | TypeId::STATIC_METHOD
            | TypeId::SUPER
            | TypeId::ENUMERATE
            | TypeId::ZIP
            | TypeId::MAP
            | TypeId::FILTER
            | TypeId::REVERSED
    )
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
        if class.flags.has_default_init() {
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
        if !class.flags.has_default_init() {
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
    match answer.into_option() {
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
        return Ok(vm.type_value(vm.type_of(object)));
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
        Some(module) if !is_built_in(id) && module.as_str() != "builtins" => {
            format!("{}.{}", module.as_str(), class.qualified_name())
        }
        _ => class.name.as_ref().to_owned(),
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
) -> Result<MaybeBool, Raised> {
    Err(Raised::not_supported("comparing a 'mappingproxy'"))
}
