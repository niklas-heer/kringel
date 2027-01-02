//! Attributes of a class that decide what reading, changing or deleting them means:
//! `property`, `classmethod`, `staticmethod`, and the attributes that `__slots__` and Rust
//! code define.

use crate::error::{ErrorKind, Raised};
use crate::heap::{
    ClassMethod, Function, Member, MemberDescriptor, NativeKind, Property, StaticMethod, TypeId,
};
use crate::native::{Args, Keywords, NativeSpec, Parameters};
use crate::types::{PropertySpec, TypeSpec, methods};
use crate::value::Value;
use crate::vm::Vm;

const GET: Parameters = Parameters::positional(&["self", "instance", "owner"]).optional(1);
const SET: Parameters = Parameters::positional(&["self", "instance", "value"]);
const DELETE: Parameters = Parameters::positional(&["self", "instance"]);
const CHANGE: Parameters = Parameters::positional(&["self", "function"]);

/// The constructor of a type whose `__init__` reads the arguments.
macro_rules! empty {
    ($id:expr, $object:expr) => {
        Some(NativeSpec::new(
            "__new__",
            Parameters::positional(&["cls"]).rest().extra_keywords(),
            |vm, args| {
                let class = args.class(vm, $id)?;
                vm.try_alloc_as($object, class)
            },
        ))
    };
}

pub static PROPERTY: TypeSpec = TypeSpec {
    new: empty!(
        TypeId::PROPERTY,
        Property {
            getter: Value::UNSET,
            setter: Value::UNSET,
            deleter: Value::UNSET,
            doc: Value::UNSET,
            name: Value::UNSET,
        }
    ),
    methods: &[
        &NativeSpec::new(
            "__init__",
            Parameters::positional(&["self", "fget", "fset", "fdel", "doc"])
                .optional(4)
                .positional_only(1),
            init_property,
        ),
        &NativeSpec::new("__get__", GET, |vm, args| {
            let (property, object) = (args.receiver(vm), known_instance(vm, args)?);
            vm.read_property(property, object)
        }),
        &NativeSpec::new("__set__", SET, |vm, args| {
            let (property, object) = (args.receiver(vm), args.required(vm, 1));
            vm.write_property(property, object, Some(args.required(vm, 2)))?;
            Ok(Value::NONE)
        }),
        &NativeSpec::new("__delete__", DELETE, |vm, args| {
            vm.write_property(args.receiver(vm), args.required(vm, 1), None)?;
            Ok(Value::NONE)
        }),
        &NativeSpec::new("getter", CHANGE, |vm, args| {
            let function = args.required(vm, 1);
            changed_property(vm, args, [Some(function), None, None])
        }),
        &NativeSpec::new("setter", CHANGE, |vm, args| {
            let function = args.required(vm, 1);
            changed_property(vm, args, [None, Some(function), None])
        }),
        &NativeSpec::new("deleter", CHANGE, |vm, args| {
            let function = args.required(vm, 1);
            changed_property(vm, args, [None, None, Some(function)])
        }),
        &NativeSpec::new("__set_name__", Parameters::SELF.rest(), |vm, args| {
            let count = args.rest_len();
            let Some(name) = args.rest(vm, 1).filter(|_| count == 2) else {
                return Err(Raised::type_error(format!(
                    "__set_name__() takes 2 positional arguments but {count} were given"
                )));
            };
            vm.name_property(args.receiver(vm), name)?;
            Ok(Value::NONE)
        }),
    ],
    properties: &[
        PropertySpec::member("fget", |vm, args| {
            Ok(or_none(vm.object::<Property>(args.receiver(vm))?.getter))
        }),
        PropertySpec::member("fset", |vm, args| {
            Ok(or_none(vm.object::<Property>(args.receiver(vm))?.setter))
        }),
        PropertySpec::member("fdel", |vm, args| {
            Ok(or_none(vm.object::<Property>(args.receiver(vm))?.deleter))
        }),
        PropertySpec {
            is_member: true,
            ..PropertySpec::new(
                "__doc__",
                |vm, args| {
                    let property = vm.object::<Property>(args.receiver(vm))?;
                    match (property.doc, property.getter) {
                        (Value::UNSET, getter) => doc_of(vm, getter),
                        (doc, _) => Ok(doc),
                    }
                },
                Some(|vm, args| {
                    let (property, doc) = (args.receiver(vm), args.required(vm, 1));
                    vm.object_mut::<Property>(property)?.doc = doc;
                    Ok(Value::NONE)
                }),
            )
        },
    ],
    can_be_base: true,
    missing: "__isabstractmethod__",
    ..TypeSpec::built_in(TypeId::PROPERTY)
};

pub static CLASS_METHOD: TypeSpec = TypeSpec {
    new: empty!(
        TypeId::CLASS_METHOD,
        ClassMethod {
            function: Value::UNSET
        }
    ),
    methods: &[
        &NativeSpec::new("__init__", CHANGE, |vm, args| {
            let (method, function) = (args.receiver(vm), args.required(vm, 1));
            let old = std::mem::replace(
                &mut vm.object_mut::<ClassMethod>(method)?.function,
                function,
            );
            if old != Value::UNSET {
                vm.types.bump_class_epoch();
            }
            Ok(Value::NONE)
        }),
        &NativeSpec::new("__get__", GET, |vm, args| {
            let class = match args.get(vm, 2) {
                Some(class) if class != Value::NONE => class,
                _ => {
                    let object = known_instance(vm, args)?;
                    vm.try_type_value(vm.type_of(object))?
                }
            };
            let function = vm.object::<ClassMethod>(args.receiver(vm))?.function;
            vm.bind_class_method(function, class)
        }),
        &methods::REPR,
    ],
    properties: &[
        PropertySpec::member("__func__", wrapped),
        PropertySpec::member("__wrapped__", wrapped),
    ],
    can_be_base: true,
    missing: "__dict__ __isabstractmethod__",
    ..TypeSpec::built_in(TypeId::CLASS_METHOD)
};

pub static STATIC_METHOD: TypeSpec = TypeSpec {
    new: empty!(
        TypeId::STATIC_METHOD,
        StaticMethod {
            function: Value::UNSET
        }
    ),
    methods: &[
        &NativeSpec::new("__init__", CHANGE, |vm, args| {
            let (method, function) = (args.receiver(vm), args.required(vm, 1));
            let old = std::mem::replace(
                &mut vm.object_mut::<StaticMethod>(method)?.function,
                function,
            );
            if old != Value::UNSET {
                vm.types.bump_class_epoch();
            }
            Ok(Value::NONE)
        }),
        &NativeSpec::new("__get__", GET, |vm, args| {
            let function = vm.object::<StaticMethod>(args.receiver(vm))?.function;
            initialized(function, "staticmethod")
        }),
        &CALL,
        &methods::REPR,
    ],
    properties: &[
        PropertySpec::member("__func__", wrapped),
        PropertySpec::member("__wrapped__", wrapped),
    ],
    can_be_base: true,
    missing: "__dict__ __isabstractmethod__",
    ..TypeSpec::built_in(TypeId::STATIC_METHOD)
};

/// `__call__` of everything that `Vm::call_with` calls directly.
pub static CALL: NativeSpec = NativeSpec::new(
    "__call__",
    Parameters::SELF.rest().extra_keywords(),
    |vm, args| {
        let keywords = args
            .extra_keywords(vm)
            .map_or(Keywords::None, Keywords::Dict);
        let mut callee = args.receiver(vm);
        if let Some(method) = vm.heap.get::<StaticMethod>(callee) {
            // A subclass can have a `__call__` of its own that leads here.
            callee = initialized(method.function, "staticmethod")?;
        }
        let first = args.start().saturating_add(1);
        vm.call_with(callee, first, args.rest_len(), keywords)
    },
);

/// `__get__` of functions and of methods that are written in Rust.
pub static GET_METHOD: NativeSpec = NativeSpec::new("__get__", GET, |vm, args| {
    let (function, object) = (args.receiver(vm), known_instance(vm, args)?);
    if object == Value::UNSET {
        return Ok(function);
    }
    if vm.heap.get::<Function>(function).is_none() {
        let (id, name) = super::function::owner_and_name(vm, function)?;
        vm.check_member_object(id, name, object)?;
    }
    vm.try_bound_method(function, object)
});

/// Returns the object that `__get__` gets, or an unset value for a read from the class.
pub fn known_instance(vm: &Vm, args: Args) -> Result<Value, Raised> {
    let object = args.required(vm, 1);
    if object != Value::NONE {
        return Ok(object);
    }
    if args.get(vm, 2).is_none_or(|owner| owner == Value::NONE) {
        return Err(Raised::type_error("__get__(None, None) is invalid"));
    }
    Ok(Value::UNSET)
}

fn or_none(value: Value) -> Value {
    if value == Value::UNSET {
        return Value::NONE;
    }
    value
}

fn wrapped(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    Ok(or_none(vm.wrapped_function(args.receiver(vm))))
}

/// A subclass can forget to call `__init__`.
fn initialized(function: Value, kind: &str) -> Result<Value, Raised> {
    if function == Value::UNSET {
        let message = format!("uninitialized {kind} object");
        return Err(Raised::new(ErrorKind::RuntimeError, message));
    }
    Ok(function)
}

/// The docstring of the getter, or `None`.
fn doc_of(vm: &mut Vm, getter: Value) -> Result<Value, Raised> {
    if getter == Value::UNSET {
        return Ok(Value::NONE);
    }
    let name = vm.intern("__doc__")?;
    Ok(vm.find_attr(getter, name)?.unwrap_or(Value::NONE))
}

fn init_property(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let property = args.receiver(vm);
    let part = |index| args.get(vm, index).filter(|&value| value != Value::NONE);
    let [getter, setter, deleter, doc] = [part(1), part(2), part(3), part(4)];
    let has_doc = doc.is_some();
    let old = vm.object_mut::<Property>(property)?;
    let had_accessor =
        old.getter != Value::UNSET || old.setter != Value::UNSET || old.deleter != Value::UNSET;
    *old = Property {
        getter: getter.unwrap_or(Value::UNSET),
        setter: setter.unwrap_or(Value::UNSET),
        deleter: deleter.unwrap_or(Value::UNSET),
        doc: doc.unwrap_or(Value::UNSET),
        name: Value::UNSET,
    };
    if had_accessor {
        vm.types.bump_class_epoch();
    }
    if vm.type_of(property) != TypeId::PROPERTY {
        // The docstring of the subclass would hide the one of the property.
        let doc = match (doc, getter) {
            (Some(doc), _) => doc,
            (None, Some(getter)) => doc_of(vm, getter)?,
            (None, None) => Value::NONE,
        };
        let name = vm.intern("__doc__")?;
        match vm.set_attr(property, name, doc) {
            // With `__slots__`, there is no place for the docstring of a function.
            Err(raised) if !has_doc && vm.is_error(&raised, ErrorKind::AttributeError) => {}
            done => done?,
        }
    }
    Ok(Value::NONE)
}

/// Creates a property with the same type and one other function.
fn changed_property(vm: &mut Vm, args: Args, changed: [Option<Value>; 3]) -> Result<Value, Raised> {
    let old = args.receiver(vm);
    let property = vm.object::<Property>(old)?;
    let known = [property.getter, property.setter, property.deleter];
    let [getter, setter, deleter] = [0, 1, 2].map(|index: usize| {
        let known = known.get(index).copied().unwrap_or(Value::UNSET);
        let changed = changed.get(index).copied().flatten();
        or_none(
            changed
                .filter(|&value| value != Value::NONE)
                .unwrap_or(known),
        )
    });
    let arguments = [getter, setter, deleter, or_none(property.doc)];
    let class = vm.try_type_value(vm.type_of(old))?;
    let new = vm.call_values(class, None, &arguments, Keywords::None)?;
    // `__init__` of a subclass can have changed the name.
    let name = vm.object::<Property>(old)?.name;
    if let Some(new) = vm.heap.get_mut::<Property>(new) {
        new.name = name;
    }
    Ok(new)
}

impl Vm {
    /// Reads a property for an object, or returns the property itself for a class.
    ///
    /// **A collection can happen inside.** This function keeps its arguments alive as long as it
    /// needs them.
    pub fn read_property(&mut self, property: Value, object: Value) -> Result<Value, Raised> {
        self.can_collect_but_keeps(&[property, object]);
        if object == Value::UNSET {
            return Ok(property);
        }
        let getter = self.object::<Property>(property)?.getter;
        if getter == Value::UNSET {
            return Err(self.no_accessor(property, object, "getter"));
        }
        self.call_values(getter, None, &[object], Keywords::None)
    }

    /// Changes what a property stands for, or deletes it without a value.
    ///
    /// **A collection can happen inside.** This function keeps its arguments alive as long as it
    /// needs them.
    pub fn write_property(
        &mut self,
        property: Value,
        object: Value,
        value: Option<Value>,
    ) -> Result<(), Raised> {
        self.can_collect_but_keeps(&[property, object, value.unwrap_or(Value::UNSET)]);
        let known = self.object::<Property>(property)?;
        let (accessor, kind) = match value {
            Some(_) => (known.setter, "setter"),
            None => (known.deleter, "deleter"),
        };
        if accessor == Value::UNSET {
            return Err(self.no_accessor(property, object, kind));
        }
        match value {
            Some(value) => self.call_values(accessor, None, &[object, value], Keywords::None)?,
            None => self.call_values(accessor, None, &[object], Keywords::None)?,
        };
        Ok(())
    }

    /// `property.__set_name__`
    pub fn name_property(&mut self, property: Value, name: Value) -> Result<(), Raised> {
        self.object_mut::<Property>(property)?.name = name;
        Ok(())
    }

    #[cold]
    fn no_accessor(&mut self, property: Value, object: Value, kind: &str) -> Raised {
        let name = self.object::<Property>(property).map(|known| known.name);
        let name = match name {
            Ok(name) if name != Value::UNSET => match self.repr(name) {
                Ok(name) => self
                    .heap
                    .str(name)
                    .map(|name| format!(" {}", name.as_str())),
                Err(raised) => return raised,
            },
            _ => None,
        };
        let name = name.unwrap_or_default();
        let class = self.type_object(self.type_of(object)).qualified_name();
        Raised::attribute_error(format!("property{name} of '{class}' object has no {kind}"))
    }

    /// Returns what a class method with this function gives for a class.
    ///
    /// **A collection can happen inside.** This function keeps its arguments alive as long as it
    /// needs them.
    pub fn bind_class_method(&mut self, function: Value, class: Value) -> Result<Value, Raised> {
        self.can_collect_but_keeps(&[function, class]);
        let function = initialized(function, "classmethod")?;
        match self.type_of(function) {
            TypeId::CLASS_METHOD => {
                let function = self.object::<ClassMethod>(function)?.function;
                // One class method can contain another one, and so on.
                self.with_stack(|vm| vm.bind_class_method(function, class))
            }
            id if self.type_object(id).flags.has_get_descriptor() => {
                self.with_stack(|vm| vm.bind_values(function, class, class))
            }
            _ => Ok(self.try_bound_method(function, class)?),
        }
    }

    /// The function in a class method or a static method, or an unset value.
    pub fn wrapped_function(&self, method: Value) -> Value {
        if let Some(method) = self.heap.get::<ClassMethod>(method) {
            return method.function;
        }
        self.heap
            .get::<StaticMethod>(method)
            .map_or(Value::UNSET, |method| method.function)
    }

    /// Returns what a static method gives.
    pub fn static_function(&self, method: Value) -> Result<Value, Raised> {
        initialized(
            self.object::<StaticMethod>(method)?.function,
            "staticmethod",
        )
    }
}

/// `repr` of a class method or a static method.
pub fn repr_wrapper(vm: &mut Vm, value: Value) -> Result<Value, Raised> {
    let function = or_none(vm.wrapped_function(value));
    let name = vm.type_name(value).to_owned();
    let function = vm.repr(function)?;
    let function = vm.heap.str(function).map_or("", |text| text.as_str());
    vm.heap.alloc_str(&format!("<{name}({function})>"))
}

/// Attributes from `__slots__` and from Rust code.
impl Vm {
    /// Checks the object of a descriptor that belongs to one class.
    pub fn check_member_object(
        &self,
        class: TypeId,
        name: &str,
        object: Value,
    ) -> Result<(), Raised> {
        if self.is_instance(object, class) {
            return Ok(());
        }
        let (class, given) = (&self.type_object(class).name, self.type_name(object));
        Err(Raised::type_error(format!(
            "descriptor '{name}' for '{class}' objects doesn't apply to a '{given}' object"
        )))
    }

    pub fn member_name(&self, member: Member) -> &str {
        match member {
            Member::Slot { name, .. } => self.symbol_name(name),
            Member::Computed(spec) => spec.name,
        }
    }

    /// Reads a slot or computed member descriptor.
    ///
    /// **A collection can happen inside** computed getters. This function keeps its arguments
    /// alive as long as it needs them.
    pub fn read_member(&mut self, descriptor: Value, object: Value) -> Result<Value, Raised> {
        self.can_collect_but_keeps(&[descriptor, object]);
        let &MemberDescriptor { class, member } = self.object(descriptor)?;
        self.check_member_object(class, self.member_name(member), object)?;
        match member {
            Member::Slot { name, place } => self
                .heap
                .get_attr(object, &self.shapes, place)
                .ok_or_else(|| self.no_attribute(object, name)),
            Member::Computed(spec) => self.with_registers(1, &[object], |vm, start| {
                let kind = NativeKind::Method(class);
                vm.call_native(&spec.get, kind, start, 1, Keywords::None)
            }),
        }
    }

    /// Changes the attribute, or deletes it without a value.
    ///
    /// **A collection can happen inside** computed setters. This function keeps its arguments
    /// alive as long as it needs them.
    pub fn write_member(
        &mut self,
        descriptor: Value,
        object: Value,
        value: Option<Value>,
    ) -> Result<(), Raised> {
        self.can_collect_but_keeps(&[descriptor, object, value.unwrap_or(Value::UNSET)]);
        let &MemberDescriptor { class, member } = self.object(descriptor)?;
        self.check_member_object(class, self.member_name(member), object)?;
        match (member, value) {
            (Member::Slot { place, .. }, Some(value)) => {
                self.heap.set_attr(object, &mut self.shapes, place, value)?;
                Ok(())
            }
            (Member::Slot { name, place }, None) => {
                let removed = self.heap.remove_attr(object, &mut self.shapes, place)?;
                removed
                    .map(drop)
                    .ok_or_else(|| Raised::attribute_error(self.symbol_name(name)))
            }
            (Member::Computed(spec), value) => {
                let value = if value.is_none()
                    && crate::error::ErrorKind::from_type(class).is_some()
                {
                    let Some(reset) = super::exception::deletion(self, object, spec.name)? else {
                        return Ok(());
                    };
                    Some(reset)
                } else {
                    value
                };
                let (Some(value), Some(set)) = (value, spec.set.as_ref()) else {
                    return Err(self.no_member_change(class, spec, value.is_some()));
                };
                self.with_registers(2, &[object, value], |vm, start| {
                    vm.call_native(set, NativeKind::Method(class), start, 2, Keywords::None)
                })?;
                Ok(())
            }
        }
    }

    /// The error for an attribute that Rust code computes.
    #[cold]
    fn no_member_change(&self, class: TypeId, spec: &PropertySpec, is_set: bool) -> Raised {
        let name = spec.name;
        let is_deletable = matches!(
            (class, name),
            (TypeId::FUNCTION, _)
                | (TypeId::PROPERTY, "__doc__")
                | (
                    TypeId::BUILT_IN_FUNCTION | TypeId::BUILT_IN_METHOD,
                    "__module__"
                )
        );
        if is_deletable && !is_set {
            let class = &self.type_object(class).name;
            return Raised::not_supported(&format!("deleting '{name}' of a {class}"));
        }
        if name == "__class__" {
            return Raised::type_error("can't delete __class__ attribute");
        }
        if name == "cell_contents" && spec.set.is_some() {
            return Raised::not_supported("deleting 'cell_contents' of a cell");
        }
        if spec.is_member
            || matches!(name, "__closure__" | "__self__" | "__func__")
            || matches!(class, TypeId::RANGE | TypeId::SLICE)
        {
            return Raised::attribute_error("readonly attribute");
        }
        let class = &self.type_object(class).name;
        Raised::attribute_error(format!(
            "attribute '{name}' of '{class}' objects is not writable"
        ))
    }
}
