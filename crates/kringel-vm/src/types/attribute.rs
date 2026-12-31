//! Attributes: `x.name`, `x.name = value` and `del x.name`.
//!
//! An attribute of a class often needs its object. A function becomes a method, for
//! example. That step is [`Vm::bind`].

use crate::error::{ErrorKind, Raised};
use crate::heap::{
    BoundMethod, ClassMethod, Dict, NativeFunction, NativeKind, Property, StaticMethod, Type,
    TypeId,
};
use crate::native::Keywords;
use crate::table::Search;
use crate::types::shape::Symbol;
use crate::types::{Special, is_built_in, is_missing};
use crate::value::{MaybeValue, Value};
use crate::vm::Vm;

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

    /// Whether the object can have attributes of its own.
    pub fn has_own_attributes(&self, object: Value) -> bool {
        self.heap.attributes(object).is_some() || self.type_of(object) == TypeId::FUNCTION
    }

    /// Returns `false` if the object cannot have attributes of its own.
    pub fn set_own_attribute(
        &mut self,
        object: Value,
        name: Symbol,
        value: Value,
    ) -> Result<bool, Raised> {
        if self.type_of(object) == TypeId::FUNCTION {
            return self
                .set_function_attribute(object, name, value)
                .map(|()| true);
        }
        self.heap.set_attr(object, &mut self.shapes, name, value)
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

/// What `bind` needs to know about the place where an attribute was found.
#[derive(Debug, Clone, Copy)]
pub struct Binding {
    pub name: Symbol,
    /// [`Value::UNSET`] if the attribute was read from the class.
    pub object: Value,
    /// The class of the object, or the class itself.
    pub owner: TypeId,
}

/// Reading.
impl Vm {
    /// Like [`Vm::get_attr`], but allows collections. The object must be in a register.
    pub fn get_attr_in_registers(&mut self, object: Value, name: Symbol) -> Result<Value, Raised> {
        let found = match self.read_attr(object, name) {
            Ok(value) if value.is_some() => return Ok(value.unwrap_or(Value::NONE)),
            Err(raised) if !raised.is(ErrorKind::AttributeError) => return Err(raised),
            found => found,
        };
        // A class can compute the attributes that are missing.
        let name_value = self.symbol_value(name);
        if let Some(value) = self
            .call_special_in_registers(object, Special::GetAttr, &[name_value])?
            .into_option()
        {
            return Ok(value);
        }
        found?.ok_or_else(|| self.no_attribute(object, name))
    }

    /// Like [`Vm::find_attr`], but allows collections. The object must be in a register.
    pub fn find_attr_in_registers(
        &mut self,
        object: Value,
        name: Symbol,
    ) -> Result<MaybeValue, Raised> {
        let has_default = self.special(object, Special::GetAttr) != Value::UNSET;
        let found = if has_default {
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

    /// Reads an attribute without asking `__getattr__`.
    fn read_attr(&mut self, object: Value, name: Symbol) -> Result<MaybeValue, Raised> {
        let owner = self.type_of(object);
        let binding = Binding {
            name,
            object,
            owner,
        };
        let from_type = self.types.lookup(owner, name);
        if let Some(attribute) = from_type
            && self.reads_first(attribute)
        {
            return self.bind(attribute, binding).map(MaybeValue::some);
        }
        if let Some(class) = self.heap.get::<Type>(object) {
            let owner = class.id;
            if let Some(attribute) = self.types.lookup(owner, name) {
                let binding = Binding {
                    name,
                    object: Value::UNSET,
                    owner,
                };
                return self.bind(attribute, binding).map(MaybeValue::some);
            }
        } else if let Some(value) = self.own_attribute(object, name) {
            return Ok(MaybeValue::some(value));
        }
        if let Some(attribute) = from_type {
            return self.bind(attribute, binding).map(MaybeValue::some);
        }
        if owner == TypeId::BOUND_METHOD {
            // A method has the attributes of its function too.
            let function = self.innermost_function(object);
            return self.find_attr_in_registers(function, name);
        }
        self.check_known(object, name)?;
        Ok(MaybeValue::NONE)
    }

    /// Prepares a call of `object.name`. Returns the function and its first argument, or
    /// the attribute and an unset value.
    ///
    /// This finds the same as [`Vm::get_attr_in_registers`], but creates no method object
    /// that only the call would use.
    pub fn find_method(&mut self, object: Value, name: Symbol) -> Result<(Value, Value), Raised> {
        let owner = self.type_of(object);
        if owner != TypeId::TYPE {
            if let Some(attribute) = self.types.lookup(owner, name)
                && self.takes_object(attribute)
                && self.own_attribute(object, name).is_none()
            {
                return Ok((attribute, object));
            }
        } else if let Some(class) = self.heap.get::<Type>(object)
            && let Some(attribute) = self.types.lookup(class.id, name)
            && self.type_of(attribute) == TypeId::CLASS_METHOD
            && let Some(method) = self.heap.get::<ClassMethod>(attribute)
            && self.type_of(method.function) == TypeId::FUNCTION
            && self.types.lookup(TypeId::TYPE, name).is_none()
        {
            return Ok((method.function, object));
        }
        let attribute = self.get_attr_in_registers(object, name)?;
        Ok((attribute, Value::UNSET))
    }

    /// Whether an attribute of the class wins over one of the instance.
    fn reads_first(&self, attribute: Value) -> bool {
        if self.type_of(attribute) == TypeId::PROPERTY {
            return true;
        }
        // Without `__get__`, the class has nothing to say about reading.
        self.special(attribute, Special::Get) != Value::UNSET && self.is_data_descriptor(attribute)
    }

    fn is_data_descriptor(&self, attribute: Value) -> bool {
        let class = self.type_object(self.type_of(attribute));
        self.heap.get::<Property>(attribute).is_some()
            || class.special(Special::Set) != Value::UNSET
            || class.special(Special::Delete) != Value::UNSET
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

    /// Returns what a program gets when it reads an attribute that a class has.
    pub fn bind(&mut self, attribute: Value, binding: Binding) -> Result<Value, Raised> {
        let Binding {
            name,
            object,
            owner,
        } = binding;
        let is_method = match self.type_of(attribute) {
            TypeId::FUNCTION | TypeId::METHOD_DESCRIPTOR => {
                if object == Value::UNSET {
                    return Ok(attribute);
                }
                return Ok(self.bound_method(attribute, object));
            }
            TypeId::BUILT_IN_FUNCTION => {
                let function = self.heap.get::<NativeFunction>(attribute);
                function.is_some_and(|function| matches!(function.kind, NativeKind::ClassMethod(_)))
            }
            id if is_built_in(id) => false,
            _ => return self.bind_object(attribute, binding),
        };
        let class = self.type_object(owner).value;
        if is_method {
            return Ok(self.bound_method(attribute, class));
        }
        if let Some(method) = self.heap.get::<ClassMethod>(attribute) {
            let function = method.function;
            if self.has_get(function) {
                let binding = Binding {
                    name,
                    object: class,
                    owner,
                };
                // One class method can contain another one, and so on.
                return self.with_stack(|vm| vm.bind(function, binding));
            }
            return Ok(self.bound_method(function, class));
        }
        if let Some(method) = self.heap.get::<StaticMethod>(attribute) {
            return Ok(method.function);
        }
        if let Some(property) = self.heap.get::<Property>(attribute)
            && object != Value::UNSET
        {
            let getter = property.getter;
            if getter == Value::UNSET {
                return Err(self.no_accessor(object, name, "getter"));
            }
            return self.call_values(getter, None, &[object], Keywords::None);
        }
        Ok(attribute)
    }

    /// Whether reading this attribute from a class can return something else.
    fn has_get(&self, attribute: Value) -> bool {
        match self.type_of(attribute) {
            TypeId::FUNCTION
            | TypeId::METHOD_DESCRIPTOR
            | TypeId::BOUND_METHOD
            | TypeId::PROPERTY
            | TypeId::CLASS_METHOD
            | TypeId::STATIC_METHOD => true,
            _ => self.special(attribute, Special::Get) != Value::UNSET,
        }
    }

    /// Asks the attribute itself with `__get__`.
    fn bind_object(&mut self, attribute: Value, binding: Binding) -> Result<Value, Raised> {
        let object = match binding.object {
            Value::UNSET => Value::NONE,
            object => object,
        };
        let class = self.type_object(binding.owner).value;
        let get = self.special(attribute, Special::Get);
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
        self.heap.alloc(BoundMethod { function, receiver })
    }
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
        let class = self.heap.get::<Type>(object).map(|class| class.id);
        if let Some(class) = class {
            self.check_mutable(class, name)?;
        }
        let owner = self.type_of(object);
        let attribute = self.types.lookup(owner, name);
        if let Some(attribute) = attribute
            && self.is_data_descriptor(attribute)
        {
            if let Some(property) = self.heap.get::<Property>(attribute) {
                let (getter, setter) = (property.getter, property.setter);
                return self.call_accessor(setter, getter, &[object, value], name, "setter");
            }
            let arguments = [object, value];
            let done = self.call_special_in_registers(attribute, Special::Set, &arguments)?;
            return done
                .ok_or_else(|| Raised::attribute_error("__set__"))
                .map(|_| ());
        }
        if let Some(class) = class {
            self.check_class_attribute(name)?;
            return self.set_class_attribute(class, name, value);
        }
        if name == self.interpreter.dict_name() && self.has_own_attributes(object) {
            return Err(Raised::not_supported("changing '__dict__'"));
        }
        if self.set_own_attribute(object, name, value)? {
            return Ok(());
        }
        Err(self.no_change(object, name, attribute.is_some()))
    }

    /// Like [`Vm::delete_attr`], but allows collections. The object must be in a register.
    pub fn delete_attr_in_registers(&mut self, object: Value, name: Symbol) -> Result<(), Raised> {
        let class = self.heap.get::<Type>(object).map(|class| class.id);
        if let Some(class) = class {
            self.check_mutable(class, name)?;
            self.check_deletable(class, name)?;
        }
        let owner = self.type_of(object);
        let attribute = self.types.lookup(owner, name);
        if let Some(attribute) = attribute
            && self.is_data_descriptor(attribute)
        {
            if let Some(property) = self.heap.get::<Property>(attribute) {
                let (getter, deleter) = (property.getter, property.deleter);
                return self.call_accessor(deleter, getter, &[object], name, "deleter");
            }
            let done = self.call_special_in_registers(attribute, Special::Delete, &[object])?;
            return done
                .ok_or_else(|| Raised::attribute_error("__delete__"))
                .map(|_| ());
        }
        let is_removed = match class {
            Some(class) => self.remove_class_attribute(class, name).is_some(),
            None => self.remove_own_attribute(object, name)?.is_some(),
        };
        if is_removed {
            return Ok(());
        }
        if class.is_some() || self.has_own_attributes(object) {
            self.check_known(object, name)?;
            return Err(self.no_attribute(object, name));
        }
        Err(self.no_change(object, name, attribute.is_some()))
    }

    fn call_accessor(
        &mut self,
        accessor: Value,
        getter: Value,
        arguments: &[Value],
        name: Symbol,
        kind: &str,
    ) -> Result<(), Raised> {
        if accessor != Value::UNSET {
            return self
                .call_values(accessor, None, arguments, Keywords::None)
                .map(|_| ());
        }
        let object = arguments.first().copied().unwrap_or(Value::NONE);
        // The properties of built-in types are written in Rust.
        if let Some(getter) = self.heap.get::<NativeFunction>(getter)
            && let NativeKind::Method(class) = getter.kind
        {
            let name = self.symbol_name(name);
            if class == TypeId::FUNCTION && kind == "deleter" {
                return Err(Raised::not_supported(&format!(
                    "deleting '{name}' of a function"
                )));
            }
            if name == "__class__" {
                // Only deleting it comes here.
                return Err(Raised::type_error("can't delete __class__ attribute"));
            }
            if matches!(name, "__closure__" | "__self__" | "__func__") {
                return Err(Raised::attribute_error("readonly attribute"));
            }
            let class = &self.type_object(class).name;
            return Err(Raised::attribute_error(format!(
                "attribute '{name}' of '{class}' objects is not writable"
            )));
        }
        Err(self.no_accessor(object, name, kind))
    }

    fn check_mutable(&self, class: TypeId, name: Symbol) -> Result<(), Raised> {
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
        for id in types.flat_map(|id| &self.type_object(id).mro) {
            if is_built_in(*id) && is_missing(*id, text) {
                let id = &self.type_object(*id).name;
                return Err(Raised::not_supported(&format!(
                    "the attribute '{text}' of '{id}'"
                )));
            }
        }
        // Only classes of the program give their objects these attributes.
        if matches!(text, "__dict__" | "__weakref__") && self.has_own_attributes(object) {
            return Err(Raised::not_supported(&format!("the attribute '{text}'")));
        }
        Ok(())
    }

    /// Returns an error for a name that changes how a class works in a way that the
    /// engine does not know yet.
    pub fn check_class_attribute(&self, name: Symbol) -> Result<(), Raised> {
        let name = self.symbol_name(name);
        let is_unknown = matches!(
            name,
            "__slots__"
                | "__getattribute__"
                | "__setattr__"
                | "__delattr__"
                | "__del__"
                | "__dict__"
                | "__abstractmethods__"
        );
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
        let bases = &self.type_object(self.type_of(object)).mro;
        let missing = bases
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

    #[cold]
    fn no_accessor(&self, object: Value, name: Symbol, kind: &str) -> Raised {
        let class = self.type_name(object);
        let name = self.symbol_name(name);
        Raised::attribute_error(format!(
            "property '{name}' of '{class}' object has no {kind}"
        ))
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
