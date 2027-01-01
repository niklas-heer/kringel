//! Attributes: `x.name`, `x.name = value` and `del x.name`.
//!
//! An attribute of a class often needs its object. A function becomes a method, for
//! example. That step is [`Vm::bind`].

use crate::error::{ErrorKind, Raised};
use crate::heap::{
    BoundMethod, ClassMethod, Dict, NativeFunction, NativeKind, StaticMethod, Super, Type, TypeId,
};
use crate::native::{Args, Keywords, NativeSpec, Parameters};
use crate::table::Search;
use crate::types::descriptor::known_instance;
use crate::types::function::{is_slot_wrapper, owner_and_name};
use crate::types::shape::Symbol;
use crate::types::super_type::Inherited;
use crate::types::{Special, is_built_in, is_missing, proxy};
use crate::value::{MaybeValue, Value};
use crate::vm::Vm;

/// What [`Vm::find_method`] returns.
pub struct FoundMethod {
    pub function: Value,
    /// The first argument, or an unset value if the call only gets its own arguments.
    pub receiver: Value,
    /// Whether every object with the same shape gives the same function, as long as the epoch
    /// of the classes stays the same.
    pub is_plain: bool,
}

/// `__get__` of class methods that are written in Rust. In `CPython` they have a type of their
/// own. Here they share it with functions such as `len`, which have no `__get__`.
static GET_CLASS_METHOD: NativeSpec = NativeSpec::new(
    "__get__",
    Parameters::positional(&["self", "instance", "owner"]).optional(1),
    |vm, args| {
        let (method, object) = (args.receiver(vm), known_instance(vm, args)?);
        let owner = args.get(vm, 2).filter(|&owner| owner != Value::NONE);
        let class = match owner {
            None => vm.type_of(object),
            Some(owner) => match vm.heap.get::<Type>(owner) {
                Some(class) => class.id,
                None => return Err(no_owner(vm, method, owner)?),
            },
        };
        vm.bind(method, object, class)
    },
);

#[cold]
#[inline(never)]
fn no_owner(vm: &Vm, method: Value, owner: Value) -> Result<Raised, Raised> {
    let (class, name) = owner_and_name(vm, method)?;
    let (class, given) = (&vm.type_object(class).name, vm.type_name(owner));
    Ok(Raised::type_error(format!(
        "descriptor '{name}' for type '{class}' needs a type, not a '{given}' as arg 2"
    )))
}

/// The operators of Python for attributes. No collection happens while they run.
impl Vm {
    /// `object.name`
    pub fn get_attr(&mut self, object: Value, name: Symbol) -> Result<Value, Raised> {
        self.without_collection(|vm| vm.get_attr_in_registers(object, name))
    }

    /// Like [`Vm::get_attr`], but returns `None` if that raises `AttributeError`. Other
    /// errors stay errors.
    #[inline]
    pub fn find_attr(&mut self, object: Value, name: Symbol) -> Result<Option<Value>, Raised> {
        self.without_collection(|vm| vm.find_attr_in_registers(object, name))
            .map(MaybeValue::into_option)
    }

    /// `object.name = value`
    pub fn set_attr(&mut self, object: Value, name: Symbol, value: Value) -> Result<(), Raised> {
        self.without_collection(|vm| vm.set_attr_in_registers(object, name, value))
    }

    /// `del object.name`
    pub fn delete_attr(&mut self, object: Value, name: Symbol) -> Result<(), Raised> {
        self.without_collection(|vm| vm.delete_attr_in_registers(object, name))
    }
}

/// The attributes that an instance itself has.
impl Vm {
    pub fn own_attribute(&self, object: Value, name: Symbol) -> Option<Value> {
        if self.type_of(object) == TypeId::FUNCTION {
            return self.function_attribute(object, name);
        }
        self.heap.get_attr(object, &self.shapes, name)
    }

    /// Returns the old value, or `None` if the object does not have the attribute.
    pub fn remove_own_attribute(
        &mut self,
        object: Value,
        name: Symbol,
    ) -> Result<Option<Value>, Raised> {
        if self.type_of(object) == TypeId::FUNCTION {
            return self.remove_function_attribute(object, name);
        }
        self.heap.remove_attr(object, &mut self.shapes, name)
    }
}

/// Reading.
impl Vm {
    /// Like [`Vm::get_attr`], but allows collections. The object must be in a register.
    pub fn get_attr_in_registers(&mut self, object: Value, name: Symbol) -> Result<Value, Raised> {
        let owner = self.type_of(object);
        let flags = self.type_object(owner).flags;
        let found = if flags.has_getattr() || flags.has_custom_getattribute() {
            self.ask_class(object, name, owner)?
        } else {
            self.read_attr(object, name)?
        };
        found.ok_or_else(|| self.no_attribute(object, name))
    }

    /// Reads an attribute of an object whose class has `__getattribute__` or `__getattr__`.
    #[inline(never)]
    fn ask_class(
        &mut self,
        object: Value,
        name: Symbol,
        owner: TypeId,
    ) -> Result<MaybeValue, Raised> {
        let name_value = self.symbol_value(name);
        // Reading can replace this method, and `CPython` calls the old one then.
        let fallback = self.special_value_of(owner, Special::GetAttr)?;
        self.with_roots(&[fallback], |vm| {
            let found = if vm.type_object(owner).flags.has_custom_getattribute() {
                vm.call_special_in_registers(object, Special::GetAttribute, &[name_value])
            } else {
                vm.read_attr(object, name)
            };
            let is_missing = match &found {
                Ok(value) => !value.is_some(),
                Err(raised) => raised.is(ErrorKind::AttributeError),
            };
            if !is_missing || fallback == Value::UNSET {
                return found;
            }
            vm.call_special_entry(owner, object, fallback, &[name_value])
                .map(MaybeValue::some)
        })
    }

    /// Like [`Vm::find_attr`], but allows collections. The object must be in a register.
    pub fn find_attr_in_registers(
        &mut self,
        object: Value,
        name: Symbol,
    ) -> Result<MaybeValue, Raised> {
        let flags = self.type_object(self.type_of(object)).flags;
        let found = if flags.has_getattr() || flags.has_custom_getattribute() {
            self.get_attr_in_registers(object, name)
                .map(MaybeValue::some)
        } else {
            // This does not create an error for the usual case.
            self.read_attr(object, name)
        };
        match found {
            Err(raised) if raised.is(ErrorKind::AttributeError) => Ok(MaybeValue::NONE),
            found => found,
        }
    }

    /// Reads an attribute as the type of the object does it, without asking methods of the
    /// program.
    pub fn read_attr(&mut self, object: Value, name: Symbol) -> Result<MaybeValue, Raised> {
        let owner = self.type_of(object);
        if owner == TypeId::SUPER
            && let Some(found) = self.find_inherited(object, name)?
        {
            let Inherited {
                attribute,
                object,
                owner,
            } = found;
            return self.bind(attribute, object, owner).map(MaybeValue::some);
        }
        let from_type = self.lookup_type(owner, name)?;
        if let Some(attribute) = from_type.into_option()
            && self.reads_first(attribute)
        {
            return self.bind(attribute, object, owner).map(MaybeValue::some);
        }
        if let Some(class) = self.heap.get::<Type>(object) {
            let class = class.id;
            if let Some(attribute) = self.lookup_type(class, name)?.into_option() {
                return self
                    .bind(attribute, Value::UNSET, class)
                    .map(MaybeValue::some);
            }
        } else if let Some(value) = self.own_attribute(object, name) {
            return Ok(MaybeValue::some(value));
        }
        self.read_from_type(object, name, owner, from_type)
    }

    /// The end of reading an attribute, when the object itself does not have it.
    fn read_from_type(
        &mut self,
        object: Value,
        name: Symbol,
        owner: TypeId,
        mut from_type: MaybeValue,
    ) -> Result<MaybeValue, Raised> {
        let wrapped = self.wrapped_function(object);
        if wrapped != Value::UNSET && self.is_copied_name(name) {
            // `CPython` copies these from the function when it creates the class method. The
            // method can lose its function while this runs.
            let found = self.with_roots(&[wrapped], |vm| {
                vm.with_stack(|vm| vm.find_attr_in_registers(wrapped, name))
            })?;
            if found.is_some() {
                return Ok(found);
            }
            // The program can have changed the class, and then the old value can be gone.
            from_type = self.lookup_type(owner, name)?;
        }
        if let Some(attribute) = from_type.into_option() {
            return self.bind(attribute, object, owner).map(MaybeValue::some);
        }
        if owner == TypeId::BOUND_METHOD {
            // A method has the attributes of its function too.
            let function = self.innermost_function(object);
            // If the function does not have it either, the error names the function.
            return self
                .get_attr_in_registers(function, name)
                .map(MaybeValue::some);
        }
        if self.symbol_name(name) == "__get__"
            && let Some(function) = self.heap.get::<NativeFunction>(object)
            && matches!(function.kind, NativeKind::ClassMethod(_))
        {
            let get = self.heap.alloc(NativeFunction {
                function: &GET_CLASS_METHOD,
                kind: NativeKind::Method(owner),
            });
            return Ok(MaybeValue::some(self.bound_method(get, object)));
        }
        self.check_known(object, name)?;
        Ok(MaybeValue::NONE)
    }

    /// Finds the attribute that an object without an attribute of this name gets from its class,
    /// if that is a plain value. Returns the class that has it, the position in its table, and
    /// the value.
    pub fn find_class_value(&self, object: Value, name: Symbol) -> Option<(TypeId, usize, Value)> {
        if self.copies_attribute(object, name) {
            return None;
        }
        let classes = &self.type_object(self.type_of(object)).mro;
        let (class, position) = classes.iter().find_map(|&class| {
            let position = self.type_object(class).attributes.position(name)?;
            Some((class, position))
        })?;
        let value = self.class_value(class, position, name)?;
        let kind = self.type_of(value);
        let flags = self.type_object(kind).flags;
        let is_plain = !matches!(kind, TypeId::FUNCTION | TypeId::BUILT_IN_FUNCTION)
            && !flags.has_get_descriptor()
            && !flags.is_data_descriptor();
        is_plain.then_some((class, position, value))
    }

    /// Returns the value at one position in the table of a class, if it still has this name.
    #[inline]
    pub fn class_value(&self, class: TypeId, position: usize, name: Symbol) -> Option<Value> {
        let (found, value) = self.type_object(class).attributes.entry(position)?;
        (found == name).then_some(value)
    }

    /// Whether a class method or a static method gets this attribute from its function.
    fn is_copied_name(&self, name: Symbol) -> bool {
        matches!(
            self.symbol_name(name),
            "__name__" | "__qualname__" | "__doc__" | "__module__" | "__annotations__"
        )
    }

    /// Whether the object is a class method or a static method, and has or can get this
    /// attribute from its function. The shape does not say if there is a function already.
    fn copies_attribute(&self, object: Value, name: Symbol) -> bool {
        (self.heap.get::<ClassMethod>(object).is_some()
            || self.heap.get::<StaticMethod>(object).is_some())
            && self.is_copied_name(name)
    }

    /// `object.__getattribute__` for a class or a `super` object, which have other ways to
    /// find an attribute: only the attributes of the class itself count, and nothing is bound
    /// to it.
    fn read_as_object(&mut self, object: Value, name: Symbol) -> Result<MaybeValue, Raised> {
        let owner = self.type_of(object);
        let from_type = self.lookup_type(owner, name)?;
        if let Some(attribute) = from_type.into_option()
            && self.reads_first(attribute)
        {
            return self.bind(attribute, object, owner).map(MaybeValue::some);
        }
        if let Some(class) = self.heap.get::<Type>(object).map(|class| class.id) {
            self.ensure_mro_filled(class)?;
            if let Some(value) = self.type_object(class).attributes.get(name) {
                return Ok(MaybeValue::some(value));
            }
        }
        self.read_from_type(object, name, owner, from_type)
    }

    /// Prepares a call of `object.name`.
    ///
    /// This finds the same as [`Vm::get_attr_in_registers`], but creates no method object
    /// that only the call would use.
    pub fn find_method(&mut self, object: Value, name: Symbol) -> Result<FoundMethod, Raised> {
        let owner = self.type_of(object);
        if !self.type_object(owner).flags.has_custom_getattribute()
            && let Some(function) = self.find_function(object, name, owner)?
        {
            return Ok(FoundMethod {
                function,
                receiver: object_of(self, object, owner),
                is_plain: true,
            });
        }
        let attribute = self.get_attr_in_registers(object, name)?;
        Ok(FoundMethod {
            function: attribute,
            receiver: Value::UNSET,
            is_plain: false,
        })
    }

    /// Returns the function that `object.name(...)` calls with the object in front of the
    /// arguments, or `None` if it is not that simple. That includes everything that fails:
    /// then the program sees the error of reading the attribute.
    fn find_function(
        &mut self,
        object: Value,
        name: Symbol,
        owner: TypeId,
    ) -> Result<Option<Value>, Raised> {
        if owner == TypeId::SUPER {
            let found = self.find_inherited(object, name)?;
            return Ok(found
                .filter(|found| {
                    found.object != Value::UNSET
                        && self.binds_to(found.attribute, self.type_of(found.object))
                })
                .map(|found| found.attribute));
        }
        let from_type = self.lookup_type(owner, name)?.into_option();
        let Some(class) = self.heap.get::<Type>(object).map(|class| class.id) else {
            // `CPython` checks the object of a method that is written in C only after the
            // arguments, except for classes with `__getattr__`.
            let checks = self.type_object(owner).flags.has_getattr();
            return Ok(from_type.filter(|&attribute| {
                self.takes_object(attribute)
                    && (!checks || self.binds_to(attribute, owner))
                    && self.own_attribute(object, name).is_none()
                    && !self.copies_attribute(object, name)
            }));
        };
        if from_type.is_some_and(|attribute| self.reads_first(attribute)) {
            return Ok(None);
        }
        // An attribute of the class wins over a method of its metaclass.
        let Some(attribute) = self.lookup_type(class, name)?.into_option() else {
            return Ok(from_type.filter(|&attribute| self.binds_to(attribute, owner)));
        };
        if self.type_of(attribute) != TypeId::CLASS_METHOD {
            return Ok(None);
        }
        let function = self.object::<ClassMethod>(attribute)?.function;
        Ok((self.type_of(function) == TypeId::FUNCTION).then_some(function))
    }

    /// Whether an attribute of the class wins over one of the instance.
    pub fn reads_first(&self, attribute: Value) -> bool {
        let flags = self.type_object(self.type_of(attribute)).flags;
        // Without `__get__`, the class has nothing to say about reading.
        flags.is_data_descriptor() && flags.has_get_descriptor()
    }

    pub fn is_data_descriptor(&self, attribute: Value) -> bool {
        self.type_object(self.type_of(attribute))
            .flags
            .is_data_descriptor()
    }

    /// Whether this attribute of a class becomes a method with the object as its first
    /// argument. A call can then pass both without creating the method.
    #[inline]
    pub fn takes_object(&self, attribute: Value) -> bool {
        matches!(
            self.type_of(attribute),
            TypeId::FUNCTION | TypeId::METHOD_DESCRIPTOR
        )
    }

    /// Whether this attribute becomes a method of objects with this class. A method of a
    /// built-in type can be in any class, but works only with objects of its own type.
    fn binds_to(&self, attribute: Value, owner: TypeId) -> bool {
        self.takes_object(attribute)
            && self
                .heap
                .get::<NativeFunction>(attribute)
                .is_none_or(|function| match function.kind {
                    NativeKind::Method(class) => self.is_subclass(owner, class),
                    _ => true,
                })
    }

    /// Returns what a program gets when it reads an attribute that a class has.
    ///
    /// `object` is [`Value::UNSET`] if the attribute was read from the class. `owner` is the
    /// class of the object, or the class itself.
    pub fn bind(
        &mut self,
        attribute: Value,
        object: Value,
        owner: TypeId,
    ) -> Result<Value, Raised> {
        match self.type_of(attribute) {
            TypeId::FUNCTION | TypeId::METHOD_DESCRIPTOR if object == Value::UNSET => Ok(attribute),
            TypeId::FUNCTION => Ok(self.bound_method(attribute, object)),
            TypeId::METHOD_DESCRIPTOR => {
                let (class, name) = owner_and_name(self, attribute)?;
                self.check_member_object(class, name, object)?;
                Ok(self.bound_method(attribute, object))
            }
            TypeId::MEMBER_DESCRIPTOR | TypeId::GETSET_DESCRIPTOR => {
                if object == Value::UNSET {
                    return Ok(attribute);
                }
                self.read_member(attribute, object)
            }
            TypeId::BUILT_IN_FUNCTION => {
                let function = self.object::<NativeFunction>(attribute)?;
                let NativeKind::ClassMethod(class) = function.kind else {
                    return Ok(attribute);
                };
                if !self.is_subclass(owner, class) {
                    let name = function.function.name;
                    let [class, given] = [class, owner].map(|id| &self.type_object(id).name);
                    return Err(Raised::type_error(format!(
                        "descriptor '{name}' requires a subtype of '{class}' but received '{given}'"
                    )));
                }
                Ok(self.bound_method(attribute, self.type_value(owner)))
            }
            TypeId::PROPERTY => self.read_property(attribute, object),
            TypeId::STATIC_METHOD => self.static_function(attribute),
            TypeId::CLASS_METHOD => {
                let function = self.object::<ClassMethod>(attribute)?.function;
                let class = self.type_value(owner);
                self.bind_class_method(function, class)
            }
            TypeId::SUPER => self.bind_super(attribute, object),
            id if is_built_in(id) => Ok(attribute),
            _ => {
                let class = self.type_value(owner);
                let object = if object == Value::UNSET {
                    Value::NONE
                } else {
                    object
                };
                self.bind_values(attribute, object, class)
            }
        }
    }

    /// Asks the attribute itself with `__get__`.
    pub fn bind_values(
        &mut self,
        attribute: Value,
        object: Value,
        class: Value,
    ) -> Result<Value, Raised> {
        let get = self.special_value_of(self.type_of(attribute), Special::Get)?;
        if get == Value::UNSET {
            return Ok(attribute);
        }
        // `CPython` does not bind this method, so a static method gets the attribute too.
        self.call_values(get, Some(attribute), &[object, class], Keywords::None)
    }

    /// Returns the function of a method. It can be a method itself, and so on.
    pub fn innermost_function(&self, method: Value) -> Value {
        let mut function = method;
        while let Some(method) = self.heap.get::<BoundMethod>(function) {
            function = method.function;
        }
        function
    }

    /// Creates a function that already has its first argument.
    pub fn bound_method(&self, function: Value, receiver: Value) -> Value {
        let native = self.heap.get::<NativeFunction>(function);
        let id = match native.map(|native| (native.kind, native.function.name)) {
            Some((NativeKind::Method(class), name)) if is_slot_wrapper(class, name) => {
                TypeId::METHOD_WRAPPER
            }
            Some((NativeKind::Method(_) | NativeKind::ClassMethod(_), _)) => {
                TypeId::BUILT_IN_METHOD
            }
            _ => TypeId::BOUND_METHOD,
        };
        self.heap
            .alloc_with_type(BoundMethod { function, receiver }, id)
    }
}

/// The first argument of a method that [`Vm::find_function`] has found.
fn object_of(vm: &Vm, object: Value, owner: TypeId) -> Value {
    if owner == TypeId::SUPER
        && let Some(known) = vm.heap.get::<Super>(object)
    {
        return known.object;
    }
    object
}

/// Changing.
impl Vm {
    /// Like [`Vm::set_attr`], but allows collections. The values must be in registers.
    pub fn set_attr_in_registers(
        &mut self,
        object: Value,
        name: Symbol,
        value: Value,
    ) -> Result<(), Raised> {
        let owner = self.type_of(object);
        if self.type_object(owner).flags.has_custom_setattr() {
            let name = self.symbol_value(name);
            self.call_special_in_registers(object, Special::SetAttr, &[name, value])?;
            return Ok(());
        }
        self.write_attr(object, name, value)
    }

    /// Changes an attribute as the type of the object does it, without asking a `__setattr__`
    /// of the program.
    fn write_attr(&mut self, object: Value, name: Symbol, value: Value) -> Result<(), Raised> {
        let class = self.heap.get::<Type>(object).map(|class| class.id);
        if let Some(class) = class {
            self.check_mutable(class, name)?;
        }
        let owner = self.type_of(object);
        let attribute = self.lookup_type(owner, name)?;
        if let Some(attribute) = attribute.into_option()
            && self.is_data_descriptor(attribute)
        {
            return self.write_descriptor(attribute, object, Some(value));
        }
        if let Some(class) = class {
            self.check_class_attribute(name)?;
            return self.set_class_attribute(class, name, value);
        }
        if owner == TypeId::FUNCTION {
            self.check_function_name(name, Some(value))?;
            return self.set_function_attribute(object, name, value);
        }
        if self.type_object(owner).instances.has_dict
            && self.heap.set_attr(object, &mut self.shapes, name, value)?
        {
            return Ok(());
        }
        Err(self.no_change(object, name, attribute.is_some()))
    }

    /// Like [`Vm::delete_attr`], but allows collections. The object must be in a register.
    pub fn delete_attr_in_registers(&mut self, object: Value, name: Symbol) -> Result<(), Raised> {
        let owner = self.type_of(object);
        if self.type_object(owner).flags.has_custom_delattr() {
            let name = self.symbol_value(name);
            self.call_special_in_registers(object, Special::DelAttr, &[name])?;
            return Ok(());
        }
        self.erase_attr(object, name)
    }

    /// Like [`Vm::write_attr`], for deleting.
    fn erase_attr(&mut self, object: Value, name: Symbol) -> Result<(), Raised> {
        let class = self.heap.get::<Type>(object).map(|class| class.id);
        if let Some(class) = class {
            self.check_mutable(class, name)?;
            self.check_deletable(class, name)?;
        }
        let owner = self.type_of(object);
        let attribute = self.lookup_type(owner, name)?;
        if let Some(attribute) = attribute.into_option()
            && self.is_data_descriptor(attribute)
        {
            return self.write_descriptor(attribute, object, None);
        }
        if owner == TypeId::FUNCTION {
            self.check_function_name(name, None)?;
        }
        if self.copies_attribute(object, name) {
            let (name, class) = (self.symbol_name(name), &self.type_object(owner).name);
            return Err(Raised::not_supported(&format!(
                "deleting '{name}' of a '{class}' object"
            )));
        }
        let is_removed = match class {
            Some(class) => self.remove_class_attribute(class, name).is_some(),
            None => self.remove_own_attribute(object, name)?.is_some(),
        };
        if is_removed {
            return Ok(());
        }
        if class.is_some() || self.type_object(owner).instances.has_dict {
            self.check_known(object, name)?;
            return Err(self.no_attribute(object, name));
        }
        Err(self.no_change(object, name, attribute.is_some()))
    }

    /// Lets a data descriptor change the attribute, or delete it without a value.
    fn write_descriptor(
        &mut self,
        attribute: Value,
        object: Value,
        value: Option<Value>,
    ) -> Result<(), Raised> {
        match self.type_of(attribute) {
            TypeId::PROPERTY => return self.write_property(attribute, object, value),
            TypeId::MEMBER_DESCRIPTOR | TypeId::GETSET_DESCRIPTOR => {
                return self.write_member(attribute, object, value);
            }
            _ => {}
        }
        let (done, missing) = match value {
            Some(value) => (
                self.call_special_in_registers(attribute, Special::Set, &[object, value])?,
                "__set__",
            ),
            None => (
                self.call_special_in_registers(attribute, Special::Delete, &[object])?,
                "__delete__",
            ),
        };
        done.ok_or_else(|| Raised::attribute_error(missing))
            .map(|_| ())
    }

    /// Returns an error for the attributes of functions that `CPython` has and the engine does
    /// not. Without this, they would become ordinary attributes.
    fn check_function_name(&self, name: Symbol, value: Option<Value>) -> Result<(), Raised> {
        Err(match self.symbol_name(name) {
            "__code__" => Raised::type_error("__code__ must be set to a code object"),
            "__globals__" | "__builtins__" => Raised::attribute_error("readonly attribute"),
            "__type_params__" if value.is_none_or(|value| self.tuple(value).is_none()) => {
                Raised::type_error("__type_params__ must be set to a tuple")
            }
            "__type_params__" => Raised::not_supported("changing '__type_params__' of a function"),
            _ => return Ok(()),
        })
    }

    pub fn check_mutable(&self, class: TypeId, name: Symbol) -> Result<(), Raised> {
        if is_built_in(class) {
            let class = &self.type_object(class).name;
            let name = self.symbol_name(name);
            return Err(Raised::type_error(format!(
                "cannot set '{name}' attribute of immutable type '{class}'"
            )));
        }
        Ok(())
    }

    /// Returns an error for the attributes that every class must have.
    fn check_deletable(&self, class: TypeId, name: Symbol) -> Result<(), Raised> {
        let name = self.symbol_name(name);
        if matches!(
            name,
            "__name__" | "__qualname__" | "__module__" | "__bases__" | "__doc__"
        ) {
            // `CPython` says this about every class, also about one that can change.
            let class = &self.type_object(class).name;
            return Err(Raised::type_error(format!(
                "cannot delete '{name}' attribute of immutable type '{class}'"
            )));
        }
        Ok(())
    }
}

/// Attributes of `CPython` that are not there yet. An `AttributeError` would be wrong.
impl Vm {
    /// Returns an error if every such object has the attribute in `CPython`.
    #[cold]
    #[inline(never)]
    fn check_known(&self, object: Value, name: Symbol) -> Result<(), Raised> {
        let text = self.symbol_name(name);
        let class = self.heap.get::<Type>(object).map(|class| class.id);
        let types = class.into_iter().chain([self.type_of(object)]);
        for id in types.flat_map(|id| self.type_object(id).mro.as_ref()) {
            if is_built_in(*id) && is_missing(*id, text) {
                let id = &self.type_object(*id).name;
                return Err(Raised::not_supported(&format!(
                    "the attribute '{text}' of '{id}'"
                )));
            }
        }
        if proxy::is_of_instance(self, object)
            && matches!(
                text,
                "clear" | "pop" | "popitem" | "setdefault" | "update" | "fromkeys"
            )
        {
            return Err(Raised::not_supported("changing '__dict__'"));
        }
        Ok(())
    }

    /// Returns an error for a name that changes how a class works in a way that the
    /// engine does not know yet.
    pub fn check_class_attribute(&self, name: Symbol) -> Result<(), Raised> {
        let name = self.symbol_name(name);
        let is_unknown = matches!(name, "__del__" | "__abstractmethods__");
        if is_unknown {
            return Err(Raised::not_supported(&format!("'{name}' in a class")));
        }
        Ok(())
    }
}

/// Errors.
impl Vm {
    /// The error for an attribute that the object does not have.
    #[cold]
    pub fn no_attribute(&self, object: Value, name: Symbol) -> Raised {
        let name = self.symbol_name(name);
        if let Some(class) = self.heap.get::<Type>(object) {
            let class = &self.type_object(class.id).name;
            return Raised::attribute_error(format!(
                "type object '{class}' has no attribute '{name}'"
            ));
        }
        let class = self.type_name(object);
        Raised::attribute_error(format!("'{class}' object has no attribute '{name}'"))
    }

    #[cold]
    fn no_change(&self, object: Value, name: Symbol, exists: bool) -> Raised {
        let text = self.symbol_name(name);
        let class = self.type_object(self.type_of(object));
        if class.instances.has_dict {
            return Raised::not_supported(&format!("a new attribute of a '{}' object", class.name));
        }
        let missing = class
            .mro
            .iter()
            .find(|&&id| is_built_in(id) && is_missing(id, text));
        let Some(&owner) = missing else {
            if !exists {
                return self.no_attribute(object, name);
            }
            return self.read_only(object, name);
        };
        // These attributes do not exist yet, but every way to change them fails. So this
        // can say the same as `CPython`, which has three texts for it.
        match text {
            "start" | "stop" | "step" => Raised::attribute_error("readonly attribute"),
            "real" | "imag" | "numerator" | "denominator" | "__self__" | "__text_signature__" => {
                let owner = &self.type_object(owner).name;
                Raised::attribute_error(format!(
                    "attribute '{text}' of '{owner}' objects is not writable"
                ))
            }
            _ => self.read_only(object, name),
        }
    }

    #[cold]
    fn read_only(&self, object: Value, name: Symbol) -> Raised {
        let class = self.type_name(object);
        let name = self.symbol_name(name);
        Raised::attribute_error(format!("'{class}' object attribute '{name}' is read-only"))
    }
}

/// Dictionaries with attributes.
impl Vm {
    /// Searches for a string in a dictionary that has only strings as keys.
    pub fn find_name(&self, dict: Value, name: Value) -> Option<(usize, Value)> {
        let text = self.heap.str(name)?;
        let table = &self.heap.get::<Dict>(dict)?.table;
        let mut search = Search::new();
        loop {
            let (index, key) = table.candidate(text.hash(), &mut search)?;
            let key = self.heap.str(key);
            if key.is_some_and(|key| key.as_str() == text.as_str()) {
                return table.entry(index).map(|(_, _, value)| (index, value));
            }
        }
    }
}

const NAME: Parameters = Parameters::positional(&["self", "name"]);
const NAME_AND_VALUE: Parameters = Parameters::positional(&["self", "name", "value"]);

/// `__getattribute__` of `type` and `super`. The one of `object` is in `class.rs`.
pub static GET_ATTRIBUTE: NativeSpec = NativeSpec::new("__getattribute__", NAME, |vm, args| {
    let (object, name) = (args.receiver(vm), name_argument(vm, args)?);
    vm.read_attr(object, name)?
        .ok_or_else(|| vm.no_attribute(object, name))
});

pub static GET_ATTRIBUTE_OF_OBJECT: NativeSpec =
    NativeSpec::new("__getattribute__", NAME, |vm, args| {
        let (object, name) = (args.receiver(vm), name_argument(vm, args)?);
        if !matches!(vm.layout_of(object), TypeId::TYPE | TypeId::SUPER) {
            return vm
                .read_attr(object, name)?
                .ok_or_else(|| vm.no_attribute(object, name));
        }
        vm.read_as_object(object, name)?.ok_or_else(|| {
            let (class, name) = (vm.type_name(object), vm.symbol_name(name));
            Raised::attribute_error(format!("'{class}' object has no attribute '{name}'"))
        })
    });

pub static SET_ATTRIBUTE: NativeSpec =
    NativeSpec::new("__setattr__", NAME_AND_VALUE, |vm, args| {
        let (object, name) = (args.receiver(vm), name_argument(vm, args)?);
        vm.write_attr(object, name, args.required(vm, 2))?;
        Ok(Value::NONE)
    });

pub static SET_ATTRIBUTE_OF_OBJECT: NativeSpec =
    NativeSpec::new("__setattr__", NAME_AND_VALUE, |vm, args| {
        check_layout(vm, args, "__setattr__")?;
        (SET_ATTRIBUTE.code)(vm, args)
    });

pub static DELETE_ATTRIBUTE: NativeSpec = NativeSpec::new("__delattr__", NAME, |vm, args| {
    let (object, name) = (args.receiver(vm), name_argument(vm, args)?);
    vm.erase_attr(object, name)?;
    Ok(Value::NONE)
});

pub static DELETE_ATTRIBUTE_OF_OBJECT: NativeSpec =
    NativeSpec::new("__delattr__", NAME, |vm, args| {
        check_layout(vm, args, "__delattr__")?;
        (DELETE_ATTRIBUTE.code)(vm, args)
    });

/// `object.__setattr__` would get around the checks of `type.__setattr__`.
fn check_layout(vm: &Vm, args: Args, method: &str) -> Result<(), Raised> {
    let object = args.receiver(vm);
    if vm.layout_of(object) == TypeId::TYPE {
        let class = vm.type_name(object);
        return Err(Raised::type_error(format!(
            "can't apply this {method} to {class} object"
        )));
    }
    Ok(())
}

fn name_argument(vm: &mut Vm, args: Args) -> Result<Symbol, Raised> {
    vm.attribute_name(args.required(vm, 1))
}

impl Vm {
    /// Returns the symbol for the name of an attribute that a program computes.
    pub fn attribute_name(&mut self, name: Value) -> Result<Symbol, Raised> {
        let Some(text) = self.heap.str(name) else {
            let given = self.type_name(name);
            return Err(Raised::type_error(format!(
                "attribute name must be string, not '{given}'"
            )));
        };
        let text = text.as_str().to_owned();
        if text.starts_with(proxy::HIDDEN) {
            return Err(Raised::not_supported("an attribute with this name"));
        }
        Ok(self.intern(&text))
    }
}
