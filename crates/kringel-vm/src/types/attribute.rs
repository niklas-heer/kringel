//! Attributes: `x.name`, `x.name = value` and `del x.name`.
//!
//! An attribute of a class often needs its object. A function becomes a method, for
//! example. That step is [`Vm::bind`].

use crate::error::{ErrorKind, Raised};
use crate::heap::{
    BoundMethod, ClassMethod, Dict, ExceptionObject, Member, MemberDescriptor, Module,
    NativeFunction, NativeKind, StaticMethod, Str, Super, Type, TypeId,
};
use crate::interpreter::CacheKind;
use crate::native::{Args, Keywords, NativeSpec, Parameters};
use crate::table::Search;
use crate::types::descriptor::known_instance;
use crate::types::function::{is_slot_wrapper, owner_and_name};
use crate::types::shape::{ShapeId, Symbol};
use crate::types::super_type::Inherited;
use crate::types::{Special, TypeFlags, dict, is_built_in, is_missing, proxy};
use crate::value::{MaybeValue, Value};
use crate::vm::Vm;

/// What [`Vm::find_method`] returns.
pub struct FoundMethod {
    pub function: Value,
    /// The first argument, or an unset value if the call only gets its own arguments.
    pub receiver: Value,
    /// What the instruction can remember, or [`CacheKind::Nothing`]. Any attribute of the object
    /// itself is a [`CacheKind::Place`] here.
    pub kind: CacheKind,
    /// The class that the entry names, if its kind needs one.
    pub class: TypeId,
    /// The position of the attribute, for the kinds that need one.
    pub slot: usize,
}

impl FoundMethod {
    const fn new(function: Value, receiver: Value, kind: CacheKind, class: TypeId) -> Self {
        Self {
            function,
            receiver,
            kind,
            class,
            slot: 0,
        }
    }

    /// A value that is called with its own arguments only.
    const fn value(function: Value, kind: CacheKind, class: TypeId, slot: usize) -> Self {
        Self {
            slot,
            ..Self::new(function, Value::UNSET, kind, class)
        }
    }

    /// A result that no instruction can remember.
    const fn once(function: Value, receiver: Value) -> Self {
        Self::new(function, receiver, CacheKind::Nothing, TypeId::UNSET)
    }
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
    #[cfg(test)]
    pub fn delete_attr(&mut self, object: Value, name: Symbol) -> Result<(), Raised> {
        self.without_collection(|vm| vm.delete_attr_in_registers(object, name))
    }
}

/// The attributes that an instance itself has.
impl Vm {
    #[inline]
    fn own_attribute(&self, object: Value, name: Symbol) -> Result<MaybeValue, Raised> {
        if self.type_of(object) == TypeId::FUNCTION {
            return self.function_attribute(object, name);
        }
        Ok(MaybeValue::from_option(self.heap.get_attr(
            object,
            &self.shapes,
            name,
        )))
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
        self.can_collect(&[object]);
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
        let name_value = self.symbol_value(name)?;
        self.ask_class_value(object, name_value, Some(name), owner)
    }

    /// Reads an attribute of an object whose class has `__getattribute__` or `__getattr__`,
    /// passing `name_value` directly without interning unknown names.
    ///
    /// Can collect. The caller keeps `object` alive, and this function `name_value`.
    #[inline(never)]
    fn ask_class_value(
        &mut self,
        object: Value,
        name_value: Value,
        symbol: Option<Symbol>,
        owner: TypeId,
    ) -> Result<MaybeValue, Raised> {
        self.can_collect_with(&[object], &[name_value]);
        // Reading can replace this method, and `CPython` calls the old one then.
        let fallback = self.special_value_of(owner, Special::GetAttr)?;
        self.with_roots(&[fallback, name_value], |vm| {
            let found = if vm.type_object(owner).flags.has_custom_getattribute() {
                vm.call_special_in_registers(object, Special::GetAttribute, &[name_value])
            } else if let Some(symbol) = symbol {
                vm.read_attr(object, symbol)
            } else {
                vm.read_missing_attr_value(object, name_value, owner)
            };
            let is_missing = match &found {
                Ok(value) => !value.is_some(),
                Err(raised) => vm.is_error(raised, ErrorKind::AttributeError),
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
        self.can_collect(&[object]);
        let flags = self.type_object(self.type_of(object)).flags;
        let found = if flags.has_getattr() || flags.has_custom_getattribute() {
            self.get_attr_in_registers(object, name)
                .map(MaybeValue::some)
        } else {
            // This does not create an error for the usual case.
            self.read_attr(object, name)
        };
        match found {
            Err(raised) if self.is_error(&raised, ErrorKind::AttributeError) => {
                Ok(MaybeValue::NONE)
            }
            found => found,
        }
    }

    /// Reads an attribute as the type of the object does it, without asking methods of the
    /// program.
    ///
    /// **A collection can happen inside**, for example in a property. The object must be a root.
    pub fn read_attr(&mut self, object: Value, name: Symbol) -> Result<MaybeValue, Raised> {
        self.can_collect(&[object]);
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
        } else if owner == TypeId::MODULE {
            let namespace = self.object::<Module>(object)?.namespace;
            if let Some(value) = dict::get(self, namespace, self.symbol_value(name)?)? {
                return Ok(MaybeValue::some(value));
            }
        } else if let Some(value) = self.own_attribute(object, name)?.into_option() {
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
            let get = self.heap.try_alloc(NativeFunction {
                function: &GET_CLASS_METHOD,
                kind: NativeKind::Method(owner),
            })?;
            return Ok(MaybeValue::some(self.try_bound_method(get, object)?));
        }
        self.check_known(object, name)?;
        Ok(MaybeValue::NONE)
    }

    /// Whether a class attribute is a plain value that needs no binding when read from an
    /// instance or class, and whose replacement by another plain value keeps the class epoch.
    #[inline]
    pub(crate) fn is_plain_class_value(&self, value: Value) -> bool {
        let kind = self.type_of(value);
        let flags = self.type_object(kind).flags;
        !matches!(kind, TypeId::FUNCTION | TypeId::BUILT_IN_FUNCTION)
            && !flags.has_get_descriptor()
            && !flags.is_data_descriptor()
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
        self.is_plain_class_value(value)
            .then_some((class, position, value))
    }

    /// Finds an attribute that an exact `type` object reads unchanged from its own MRO.
    /// Functions and method descriptors bind only when read through an instance.
    /// A data descriptor on `type` still takes precedence.
    #[cold]
    pub fn find_type_class_value(
        &mut self,
        object: Value,
        name: Symbol,
    ) -> Result<Option<(TypeId, usize, Value)>, Raised> {
        let Some(class) = self.heap.get_exact::<Type>(object).map(|class| class.id) else {
            return Ok(None);
        };
        if self
            .lookup_type(TypeId::TYPE, name)?
            .into_option()
            .is_some_and(|attribute| self.reads_first(attribute))
        {
            return Ok(None);
        }
        if is_built_in(class) && !self.type_object(class).filled {
            self.ensure_mro_filled(class)?;
        }
        let classes = &self.type_object(class).mro;
        let Some((owner, position)) = classes.iter().find_map(|&id| {
            let position = self.type_object(id).attributes.position(name)?;
            Some((id, position))
        }) else {
            return Ok(None);
        };
        let Some(value) = self.class_value(owner, position, name) else {
            return Ok(None);
        };
        Ok(
            (self.takes_object(value) || self.is_plain_class_value(value))
                .then_some((owner, position, value)),
        )
    }

    /// Returns the value at one position in the table of a class, if it still has this name.
    #[inline]
    pub fn class_value(&self, class: TypeId, position: usize, name: Symbol) -> Option<Value> {
        let (found, value) = self.type_object(class).attributes.entry(position)?;
        (found == name).then_some(value)
    }

    /// Whether a class method or a static method gets this attribute from its function.
    fn is_copied_name(&self, name: Symbol) -> bool {
        is_copied_name_text(self.symbol_name(name))
    }

    /// Whether the object is a class method or a static method, and has or can get this
    /// attribute from its function. The shape does not say if there is a function already.
    fn copies_attribute(&self, object: Value, name: Symbol) -> bool {
        self.copies_attribute_text(object, self.symbol_name(name))
    }

    fn copies_attribute_text(&self, object: Value, name: &str) -> bool {
        (self.heap.get::<ClassMethod>(object).is_some()
            || self.heap.get::<StaticMethod>(object).is_some())
            && is_copied_name_text(name)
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
    ///
    /// **A collection can happen inside.** The object must be a root.
    #[cold]
    #[inline(never)]
    pub fn find_method(&mut self, object: Value, name: Symbol) -> Result<FoundMethod, Raised> {
        self.can_collect(&[object]);
        let owner = self.type_of(object);
        if owner != TypeId::MODULE && !self.type_object(owner).flags.has_custom_getattribute() {
            if owner == TypeId::SUPER {
                if let Some(found) = self.find_inherited(object, name)?
                    && found.object != Value::UNSET
                    && self.binds_to(found.attribute, self.type_of(found.object))
                {
                    return Ok(FoundMethod::once(found.attribute, found.object));
                }
            } else if let Some(class) = self.heap.get::<Type>(object).map(|class| class.id) {
                if let Some(found) = self.find_type_method(object, class, owner, name)? {
                    return Ok(found);
                }
            } else if let Some(found) = self.find_instance_method(object, owner, name)? {
                return Ok(found);
            }
        }
        let attribute = self.get_attr_in_registers(object, name)?;
        Ok(FoundMethod::once(attribute, Value::UNSET))
    }

    /// Resolves `LoadMethod` on a class object `object` with `Type::id == class` and metaclass
    /// `owner`. Only exact `TypeId::TYPE` classes produce cacheable entries.
    fn find_type_method(
        &mut self,
        object: Value,
        class: TypeId,
        owner: TypeId,
        name: Symbol,
    ) -> Result<Option<FoundMethod>, Raised> {
        let from_type = self.lookup_type(owner, name)?.into_option();
        if from_type.is_some_and(|attribute| self.reads_first(attribute)) {
            return Ok(None);
        }
        if is_built_in(class) && !self.type_object(class).filled {
            self.ensure_mro_filled(class)?;
        }
        let is_exact_type = owner == TypeId::TYPE;
        let [bound, unbound] = if is_exact_type {
            [CacheKind::TypeMethod, CacheKind::TypeUnboundMethod]
        } else {
            [CacheKind::Nothing; 2]
        };
        let found = self.type_object(class).mro.iter().find_map(|&id| {
            let position = self.type_object(id).attributes.position(name)?;
            let value = self.class_value(id, position, name)?;
            Some((id, position, value))
        });
        let Some((holder, position, attribute)) = found else {
            return Ok(from_type
                .filter(|&attribute| self.binds_to(attribute, owner))
                .map(|function| FoundMethod::new(function, object, bound, class)));
        };
        if !is_exact_type && self.type_of(attribute) != TypeId::CLASS_METHOD {
            return Ok(None);
        }
        if self.takes_object(attribute) {
            return Ok(Some(FoundMethod::value(attribute, unbound, class, 0)));
        }
        if self.is_plain_class_value(attribute) {
            let kind = CacheKind::TypeClassValue;
            return Ok(Some(FoundMethod::value(attribute, kind, holder, position)));
        }
        self.find_descriptor_callable(attribute, class, object, [bound, unbound])
    }

    /// Resolves `LoadMethod` on a non-`Type`, non-`Super` object of class `owner`.
    fn find_instance_method(
        &mut self,
        object: Value,
        owner: TypeId,
        name: Symbol,
    ) -> Result<Option<FoundMethod>, Raised> {
        let from_type = self.lookup_type(owner, name)?.into_option();
        let shape = self.heap.shape(object);
        if let Some(attribute) = from_type
            && self.reads_first(attribute)
        {
            if shape != ShapeId::IN_TABLE
                && let Some(MemberDescriptor {
                    member: Member::Slot { place, .. },
                    ..
                }) = self.heap.get::<MemberDescriptor>(attribute)
                && let Some(slot) = self.shapes.position(shape, *place)
                && let Some(function) = self.heap.get_cached_slot(object, shape, slot)
            {
                let (kind, class) = (CacheKind::Place, TypeId::UNSET);
                return Ok(Some(FoundMethod::value(function, kind, class, slot)));
            }
            // For `object.prop(x)`, `find_method` now runs the getter in a main loop of its own.
            // The result and the errors are the same as with the frame that `GetAttr` pushes,
            // and the getter counts for the recursion limit too. It only takes longer, and
            // programs seldom call what a property returns.
            return Ok(None);
        }
        if let Some(function) = self.own_attribute(object, name)?.into_option() {
            return Ok(Some(match self.shapes.position(shape, name) {
                Some(slot) if shape != ShapeId::IN_TABLE => {
                    FoundMethod::value(function, CacheKind::Place, TypeId::UNSET, slot)
                }
                _ => FoundMethod::once(function, Value::UNSET),
            }));
        }
        if self.copies_attribute(object, name) {
            return Ok(None);
        }
        let Some(attribute) = from_type else {
            return Ok(None);
        };
        // `CPython` checks the object of a method that is written in C only after the
        // arguments, except for classes with `__getattr__`.
        let checks = self.type_object(owner).flags.has_getattr();
        if self.takes_object(attribute) && (!checks || self.binds_to(attribute, owner)) {
            let kind = CacheKind::Method;
            return Ok(Some(FoundMethod::new(attribute, object, kind, owner)));
        }
        if self.is_plain_class_value(attribute) {
            return Ok(self
                .find_class_value(object, name)
                .map(|(class, position, function)| {
                    FoundMethod::value(function, CacheKind::ClassValue, class, position)
                }));
        }
        let class_value = self.try_type_value(owner)?;
        let kinds = [CacheKind::ClassMethod, CacheKind::UnboundMethod];
        self.find_descriptor_callable(attribute, owner, class_value, kinds)
    }

    /// Finds the function in a `@staticmethod`, a `@classmethod` or a built-in function that
    /// `class` has. `bound` is the kind of entry for a function that gets the class as its first
    /// argument, and `unbound` the one for a function that does not.
    fn find_descriptor_callable(
        &self,
        attribute: Value,
        class: TypeId,
        class_value: Value,
        [bound, unbound]: [CacheKind; 2],
    ) -> Result<Option<FoundMethod>, Raised> {
        let (function, takes_class) = match self.type_of(attribute) {
            TypeId::STATIC_METHOD => {
                let function = self.object::<StaticMethod>(attribute)?.function;
                if function == Value::UNSET {
                    return Ok(None);
                }
                (function, false)
            }
            TypeId::CLASS_METHOD => {
                let function = self.object::<ClassMethod>(attribute)?.function;
                if self.type_of(function) != TypeId::FUNCTION {
                    return Ok(None);
                }
                (function, true)
            }
            TypeId::BUILT_IN_FUNCTION => match self.object::<NativeFunction>(attribute)?.kind {
                NativeKind::ClassMethod(declaring) if !self.is_subclass(class, declaring) => {
                    return Ok(None);
                }
                kind => (attribute, matches!(kind, NativeKind::ClassMethod(_))),
            },
            _ => return Ok(None),
        };
        Ok(Some(if takes_class {
            FoundMethod::new(function, class_value, bound, class)
        } else {
            FoundMethod::value(function, unbound, class, 0)
        }))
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
    ///
    /// **A collection can happen inside**, in `__get__`. This function keeps its arguments alive as
    /// long as it needs them, but no others.
    pub fn bind(
        &mut self,
        attribute: Value,
        object: Value,
        owner: TypeId,
    ) -> Result<Value, Raised> {
        self.can_collect_but_keeps(&[attribute, object]);
        match self.type_of(attribute) {
            TypeId::FUNCTION | TypeId::METHOD_DESCRIPTOR if object == Value::UNSET => Ok(attribute),
            TypeId::FUNCTION => Ok(self.try_bound_method(attribute, object)?),
            TypeId::METHOD_DESCRIPTOR => {
                let (class, name) = owner_and_name(self, attribute)?;
                self.check_member_object(class, name, object)?;
                Ok(self.try_bound_method(attribute, object)?)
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
                Ok(self.try_bound_method(attribute, self.try_type_value(owner)?)?)
            }
            TypeId::PROPERTY => self.read_property(attribute, object),
            TypeId::STATIC_METHOD => self.static_function(attribute),
            TypeId::CLASS_METHOD => {
                let function = self.object::<ClassMethod>(attribute)?.function;
                let class = self.try_type_value(owner)?;
                self.bind_class_method(function, class)
            }
            TypeId::SUPER => self.bind_super(attribute, object),
            id if is_built_in(id) => Ok(attribute),
            _ => {
                let class = self.try_type_value(owner)?;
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
    ///
    /// **A collection can happen inside**, with the rule of [`Vm::bind`].
    pub fn bind_values(
        &mut self,
        attribute: Value,
        object: Value,
        class: Value,
    ) -> Result<Value, Raised> {
        self.can_collect_but_keeps(&[attribute, object, class]);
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
    pub fn try_bound_method(&self, function: Value, receiver: Value) -> Result<Value, Raised> {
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
            .try_alloc_with_type(BoundMethod { function, receiver }, id)
    }
}

/// Changing.
impl Vm {
    /// Like [`Vm::set_attr`], but a collection can happen inside. This function keeps the values
    /// alive as long as it needs them.
    pub fn set_attr_in_registers(
        &mut self,
        object: Value,
        name: Symbol,
        value: Value,
    ) -> Result<(), Raised> {
        self.can_collect_but_keeps(&[object, value]);
        let owner = self.type_of(object);
        if self.type_object(owner).flags.has_custom_setattr() {
            let name = self.symbol_value(name)?;
            self.call_special_in_registers(object, Special::SetAttr, &[name, value])?;
            return Ok(());
        }
        self.write_attr(object, name, value)
    }

    /// Changes an attribute as the type of the object does it, without asking a `__setattr__`
    /// of the program.
    ///
    /// **A collection can happen inside**, for example in a property. This function keeps the
    /// values alive as long as it needs them.
    fn write_attr(&mut self, object: Value, name: Symbol, value: Value) -> Result<(), Raised> {
        self.can_collect_but_keeps(&[object, value]);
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
        if owner == TypeId::MODULE {
            let namespace = self.object::<Module>(object)?.namespace;
            return dict::insert(self, namespace, self.symbol_value(name)?, value).map(drop);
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

    /// Like [`Vm::delete_attr`], but a collection can happen inside. This function keeps the
    /// object alive as long as it needs it.
    pub fn delete_attr_in_registers(&mut self, object: Value, name: Symbol) -> Result<(), Raised> {
        self.can_collect_but_keeps(&[object]);
        let owner = self.type_of(object);
        if self.type_object(owner).flags.has_custom_delattr() {
            let name = self.symbol_value(name)?;
            self.call_special_in_registers(object, Special::DelAttr, &[name])?;
            return Ok(());
        }
        self.erase_attr(object, name)
    }

    /// Like [`Vm::write_attr`], for deleting.
    ///
    /// **A collection can happen inside**, for example in a property. This function keeps the
    /// object alive as long as it needs it.
    fn erase_attr(&mut self, object: Value, name: Symbol) -> Result<(), Raised> {
        self.can_collect_but_keeps(&[object]);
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
        if owner == TypeId::MODULE {
            return self.delete_module_attribute(object, self.symbol_value(name)?);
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
    ///
    /// **A collection can happen inside.** This function keeps its arguments alive as long as it
    /// needs them.
    fn write_descriptor(
        &mut self,
        attribute: Value,
        object: Value,
        value: Option<Value>,
    ) -> Result<(), Raised> {
        self.can_collect_but_keeps(&[attribute, object, value.unwrap_or(Value::UNSET)]);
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
        self.check_function_name_text(self.symbol_name(name), value)
    }

    fn check_function_name_text(&self, name: &str, value: Option<Value>) -> Result<(), Raised> {
        Err(match name {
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
        self.check_mutable_text(class, self.symbol_name(name))
    }

    fn check_mutable_text(&self, class: TypeId, name: &str) -> Result<(), Raised> {
        if is_built_in(class) {
            let class = &self.type_object(class).name;
            return Err(Raised::type_error(format!(
                "cannot set '{name}' attribute of immutable type '{class}'"
            )));
        }
        Ok(())
    }

    /// Returns an error for the attributes that every class must have.
    fn check_deletable(&self, class: TypeId, name: Symbol) -> Result<(), Raised> {
        self.check_deletable_text(class, self.symbol_name(name))
    }

    fn check_deletable_text(&self, class: TypeId, name: &str) -> Result<(), Raised> {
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
        self.check_known_text(object, self.symbol_name(name))
    }

    #[cold]
    #[inline(never)]
    fn check_known_text(&self, object: Value, text: &str) -> Result<(), Raised> {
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
        check_class_attribute_text(self.symbol_name(name))
    }
}

fn check_class_attribute_text(name: &str) -> Result<(), Raised> {
    let is_unknown = matches!(name, "__del__" | "__abstractmethods__");
    if is_unknown {
        return Err(Raised::not_supported(&format!("'{name}' in a class")));
    }
    Ok(())
}

/// Errors.
impl Vm {
    /// The error for an attribute that the object does not have.
    #[cold]
    pub fn no_attribute(&self, object: Value, name: Symbol) -> Raised {
        self.no_attribute_text(object, self.symbol_name(name))
    }

    #[cold]
    fn no_attribute_value(&self, object: Value, name: Value) -> Raised {
        let text = self.heap.str(name).map_or("", |text| text.as_str());
        self.no_attribute_text(object, text)
    }

    #[cold]
    #[inline(never)]
    fn no_attribute_text(&self, object: Value, name: &str) -> Raised {
        let message = self.heap.get::<Type>(object).map_or_else(
            || {
                format!(
                    "'{}' object has no attribute '{name}'",
                    self.type_name(object)
                )
            },
            |class| {
                format!(
                    "type object '{}' has no attribute '{name}'",
                    self.type_object(class.id).name
                )
            },
        );
        self.lookup_error(name, Some(object), &message)
    }

    #[cold]
    fn no_change(&self, object: Value, name: Symbol, exists: bool) -> Raised {
        self.no_change_text(object, self.symbol_name(name), exists)
    }

    #[cold]
    #[inline(never)]
    fn no_change_text(&self, object: Value, text: &str, exists: bool) -> Raised {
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
                return self.no_attribute_text(object, text);
            }
            return self.read_only_text(object, text);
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
            _ => self.read_only_text(object, text),
        }
    }

    #[cold]
    fn read_only_text(&self, object: Value, name: &str) -> Raised {
        let class = self.type_name(object);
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
    let (object, name) = (args.receiver(vm), args.required(vm, 1));
    if let Some(symbol) = vm.find_or_fill_attr_name(object, name)? {
        return vm
            .read_attr(object, symbol)?
            .ok_or_else(|| vm.no_attribute(object, symbol));
    }
    let owner = vm.type_of(object);
    vm.read_missing_attr_value(object, name, owner)?
        .ok_or_else(|| vm.no_attribute_value(object, name))
});

pub static GET_ATTRIBUTE_OF_OBJECT: NativeSpec =
    NativeSpec::new("__getattribute__", NAME, |vm, args| {
        let (object, name) = (args.receiver(vm), args.required(vm, 1));
        if let Some(symbol) = vm.find_or_fill_attr_name(object, name)? {
            if !matches!(vm.layout_of(object), TypeId::TYPE | TypeId::SUPER) {
                return vm
                    .read_attr(object, symbol)?
                    .ok_or_else(|| vm.no_attribute(object, symbol));
            }
            return vm.read_as_object(object, symbol)?.ok_or_else(|| {
                let (class, name) = (vm.type_name(object), vm.symbol_name(symbol));
                Raised::attribute_error(format!("'{class}' object has no attribute '{name}'"))
            });
        }
        let owner = vm.type_of(object);
        if !matches!(vm.layout_of(object), TypeId::TYPE | TypeId::SUPER) {
            return vm
                .read_missing_attr_value(object, name, owner)?
                .ok_or_else(|| vm.no_attribute_value(object, name));
        }
        vm.read_missing_attr_value(object, name, owner)?
            .ok_or_else(|| {
                let class = vm.type_name(object);
                let text = vm.heap.str(name).map_or("", |text| text.as_str());
                Raised::attribute_error(format!("'{class}' object has no attribute '{text}'"))
            })
    });

pub static SET_ATTRIBUTE: NativeSpec =
    NativeSpec::new("__setattr__", NAME_AND_VALUE, |vm, args| {
        vm.write_attr_value(
            args.receiver(vm),
            args.required(vm, 1),
            args.required(vm, 2),
        )?;
        Ok(Value::NONE)
    });

pub static SET_ATTRIBUTE_OF_OBJECT: NativeSpec =
    NativeSpec::new("__setattr__", NAME_AND_VALUE, |vm, args| {
        check_layout(vm, args, "__setattr__")?;
        (SET_ATTRIBUTE.code)(vm, args)
    });

pub static DELETE_ATTRIBUTE: NativeSpec = NativeSpec::new("__delattr__", NAME, |vm, args| {
    vm.erase_attr_value(args.receiver(vm), args.required(vm, 1))?;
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

fn is_copied_name_text(name: &str) -> bool {
    matches!(
        name,
        "__name__" | "__qualname__" | "__doc__" | "__module__" | "__annotations__"
    )
}

#[inline]
fn checked_attr_str(vm: &Vm, name: Value) -> Result<&Str, Raised> {
    let Some(text) = vm.heap.str(name) else {
        return Err(not_attribute_name(vm, name));
    };
    let slice = text.as_str();
    if slice.as_bytes().first() == Some(&0) && slice.starts_with(proxy::HIDDEN) {
        return Err(hidden_attribute_name());
    }
    Ok(text)
}

#[cold]
#[inline(never)]
fn not_attribute_name(vm: &Vm, name: Value) -> Raised {
    let given = vm.type_name(name);
    Raised::type_error(format!("attribute name must be string, not '{given}'"))
}

#[cold]
#[inline(never)]
fn hidden_attribute_name() -> Raised {
    Raised::not_supported("an attribute with this name")
}

#[inline]
fn catch_attribute_error(vm: &Vm, found: Result<MaybeValue, Raised>) -> Result<MaybeValue, Raised> {
    match found {
        Err(raised) if vm.is_error(&raised, ErrorKind::AttributeError) => Ok(MaybeValue::NONE),
        found => found,
    }
}

/// Operations on attributes whose name is a computed Python string.
impl Vm {
    /// Returns the symbol for the name of an attribute that a program computes,
    /// interning it without copying the text.
    pub fn attribute_name(&mut self, name: Value) -> Result<Symbol, Raised> {
        let _ = checked_attr_str(self, name)?;
        self.intern_value(name)
    }

    #[inline]
    fn fast_plain_instance_attr(&self, object: Value, symbol: Symbol) -> Option<Value> {
        let owner = self.type_of(object);
        let flags = self.type_object(owner).flags;
        if flags.intersects(
            TypeFlags::HAS_CUSTOM_GETATTRIBUTE
                .union(TypeFlags::HAS_GETATTR)
                .union(TypeFlags::HAS_DATA_DESCRIPTOR_ATTR),
        ) {
            return None;
        }
        self.heap.get_attr(object, &self.shapes, symbol)
    }

    /// `getattr(object, name)` without copying or interning unknown names.
    #[inline]
    pub fn get_attr_value(&mut self, object: Value, name: Value) -> Result<Value, Raised> {
        if let Some(symbol) = self.cached_dynamic_symbol(name) {
            if let Some(value) = self.fast_plain_instance_attr(object, symbol) {
                return Ok(value);
            }
            return self.get_attr_value_slow(object, name);
        }
        self.get_attr_value_uncached(object, name)
    }

    fn get_attr_value_uncached(&mut self, object: Value, name: Value) -> Result<Value, Raised> {
        let slice = checked_attr_str(self, name)?.as_str();
        let owner = self.type_of(object);
        let flags = self.type_object(owner).flags;
        if !flags.intersects(
            TypeFlags::HAS_CUSTOM_GETATTRIBUTE
                .union(TypeFlags::HAS_GETATTR)
                .union(TypeFlags::HAS_DATA_DESCRIPTOR_ATTR),
        ) && !slice.starts_with("__")
            && let Some(symbol) = self.find_dynamic_symbol(slice)
        {
            self.remember_dynamic_symbol(name, symbol);
            if let Some(value) = self.heap.get_attr(object, &self.shapes, symbol) {
                return Ok(value);
            }
        }
        self.get_attr_value_slow(object, name)
    }

    /// `hasattr(object, name)` and 3-argument `getattr` without copying or interning unknown
    /// names.
    #[inline]
    pub fn find_attr_value(&mut self, object: Value, name: Value) -> Result<Option<Value>, Raised> {
        if let Some(symbol) = self.cached_dynamic_symbol(name) {
            if let Some(value) = self.fast_plain_instance_attr(object, symbol) {
                return Ok(Some(value));
            }
            return self.find_attr_value_slow(object, name);
        }
        self.find_attr_value_uncached(object, name)
    }

    fn find_attr_value_uncached(
        &mut self,
        object: Value,
        name: Value,
    ) -> Result<Option<Value>, Raised> {
        let slice = checked_attr_str(self, name)?.as_str();
        let owner = self.type_of(object);
        let flags = self.type_object(owner).flags;
        if !flags.intersects(
            TypeFlags::HAS_CUSTOM_GETATTRIBUTE
                .union(TypeFlags::HAS_GETATTR)
                .union(TypeFlags::HAS_DATA_DESCRIPTOR_ATTR),
        ) && !slice.starts_with("__")
        {
            let Some(symbol) = self.find_dynamic_symbol(slice) else {
                return Ok(None);
            };
            self.remember_dynamic_symbol(name, symbol);
            if let Some(value) = self.heap.get_attr(object, &self.shapes, symbol) {
                return Ok(Some(value));
            }
        }
        self.find_attr_value_slow(object, name)
    }

    /// `setattr(object, name, value)` without copying text or interning names that never
    /// become stored attributes.
    #[inline]
    pub fn set_attr_value(
        &mut self,
        object: Value,
        name: Value,
        value: Value,
    ) -> Result<(), Raised> {
        if let Some(symbol) = self.cached_dynamic_symbol(name) {
            let owner = self.type_of(object);
            let class = self.type_object(owner);
            if !class.flags.intersects(
                TypeFlags::HAS_CUSTOM_SETATTR.union(TypeFlags::HAS_DATA_DESCRIPTOR_ATTR),
            ) && class.instances.has_dict
                && self
                    .heap
                    .set_attr(object, &mut self.shapes, symbol, value)?
            {
                return Ok(());
            }
            return self.set_attr_value_slow(object, name, value);
        }
        self.set_attr_value_uncached(object, name, value)
    }

    fn set_attr_value_uncached(
        &mut self,
        object: Value,
        name: Value,
        value: Value,
    ) -> Result<(), Raised> {
        let slice = checked_attr_str(self, name)?.as_str();
        let owner = self.type_of(object);
        let class = self.type_object(owner);
        if !class
            .flags
            .intersects(TypeFlags::HAS_CUSTOM_SETATTR.union(TypeFlags::HAS_DATA_DESCRIPTOR_ATTR))
            && class.instances.has_dict
            && !slice.starts_with("__")
            && let Some(symbol) = self.find_dynamic_symbol(slice)
        {
            self.remember_dynamic_symbol(name, symbol);
            if self
                .heap
                .set_attr(object, &mut self.shapes, symbol, value)?
            {
                return Ok(());
            }
        }
        self.set_attr_value_slow(object, name, value)
    }

    /// `delattr(object, name)` without copying or interning unknown names.
    pub fn delete_attr_value(&mut self, object: Value, name: Value) -> Result<(), Raised> {
        let _ = checked_attr_str(self, name)?;
        let owner = self.type_of(object);
        if self.type_object(owner).flags.has_custom_delattr() {
            return self.without_collection(|vm| {
                vm.call_special_in_registers(object, Special::DelAttr, &[name])
                    .map(drop)
            });
        }
        self.without_collection(|vm| vm.erase_attr_value(object, name))
    }

    /// Reads an attribute named by a Rust `&str` (such as a `str.format` field) without
    /// interning unknown names.
    pub fn get_attr_str(&mut self, object: Value, text: &str) -> Result<Value, Raised> {
        if text.as_bytes().first() == Some(&0) && text.starts_with(proxy::HIDDEN) {
            return Err(hidden_attribute_name());
        }
        if let Some(symbol) = self.find_symbol(text) {
            return self.get_attr(object, symbol);
        }
        self.without_collection(|vm| {
            if vm.ensure_attr_mros_filled(object)?
                && let Some(symbol) = vm.find_symbol(text)
            {
                return vm.with_roots(&[object], |vm| vm.get_attr_in_registers(object, symbol));
            }
            let owner = vm.type_of(object);
            let flags = vm.type_object(owner).flags;
            if flags.has_getattr()
                || flags.has_custom_getattribute()
                || matches!(owner, TypeId::BOUND_METHOD | TypeId::MODULE)
                || (vm.wrapped_function(object) != Value::UNSET && is_copied_name_text(text))
            {
                let name = vm.heap.alloc_str(text)?;
                return vm.with_roots(&[object, name], |vm| {
                    vm.read_value_in_registers(object, name, None)
                });
            }
            vm.check_known_text(object, text)?;
            Err(vm.no_attribute_text(object, text))
        })
    }

    #[cold]
    #[inline(never)]
    fn get_attr_value_slow(&mut self, object: Value, name: Value) -> Result<Value, Raised> {
        self.without_collection(|vm| {
            let symbol = vm.find_or_fill_attr_name(object, name)?;
            vm.read_value_in_registers(object, name, symbol)
        })
        .map_err(|error| {
            if !self.is_error(&error, ErrorKind::AttributeError) {
                return error;
            }
            match self.materialize(error) {
                Ok(exc) => {
                    if let Some(error) = self.heap.get_mut::<ExceptionObject>(exc) {
                        error.fill_lookup_details(object, name);
                    }
                    self.raise_object(exc)
                }
                Err(failure) => failure,
            }
        })
    }

    #[cold]
    #[inline(never)]
    fn find_attr_value_slow(
        &mut self,
        object: Value,
        name: Value,
    ) -> Result<Option<Value>, Raised> {
        self.without_collection(|vm| {
            let symbol = vm.find_or_fill_attr_name(object, name)?;
            vm.find_value_in_registers(object, name, symbol)
        })
        .map(MaybeValue::into_option)
    }

    #[cold]
    #[inline(never)]
    fn set_attr_value_slow(
        &mut self,
        object: Value,
        name: Value,
        value: Value,
    ) -> Result<(), Raised> {
        let owner = self.type_of(object);
        if self.type_object(owner).flags.has_custom_setattr() {
            return self.without_collection(|vm| {
                vm.call_special_in_registers(object, Special::SetAttr, &[name, value])
                    .map(drop)
            });
        }
        self.without_collection(|vm| vm.write_attr_value(object, name, value))
    }

    /// Can collect. The caller keeps the arguments alive.
    fn read_value_in_registers(
        &mut self,
        object: Value,
        name: Value,
        symbol: Option<Symbol>,
    ) -> Result<Value, Raised> {
        self.can_collect(&[object, name]);
        let owner = self.type_of(object);
        let flags = self.type_object(owner).flags;
        let found = if flags.has_getattr() || flags.has_custom_getattribute() {
            self.ask_class_value(object, name, symbol, owner)?
        } else if let Some(symbol) = symbol {
            self.read_attr(object, symbol)?
        } else {
            self.read_missing_attr_value(object, name, owner)?
        };
        found.ok_or_else(|| {
            symbol.map_or_else(
                || self.no_attribute_value(object, name),
                |symbol| self.no_attribute(object, symbol),
            )
        })
    }

    /// Can collect. The caller keeps the arguments alive.
    fn find_value_in_registers(
        &mut self,
        object: Value,
        name: Value,
        symbol: Option<Symbol>,
    ) -> Result<MaybeValue, Raised> {
        self.can_collect(&[object, name]);
        let owner = self.type_of(object);
        let flags = self.type_object(owner).flags;
        let found = if flags.has_getattr() || flags.has_custom_getattribute() {
            self.ask_class_value(object, name, symbol, owner)
        } else if let Some(symbol) = symbol {
            self.read_attr(object, symbol)
        } else {
            self.read_missing_attr_value(object, name, owner)
        };
        catch_attribute_error(self, found)
    }

    /// Reads an attribute whose name has no symbol. Can collect. The caller keeps the
    /// arguments alive.
    fn read_missing_attr_value(
        &mut self,
        object: Value,
        name: Value,
        owner: TypeId,
    ) -> Result<MaybeValue, Raised> {
        self.can_collect(&[object, name]);
        let text = self.heap.str(name).map_or("", |text| text.as_str());
        if owner == TypeId::MODULE {
            let namespace = self.object::<Module>(object)?.namespace;
            return Ok(dict::get(self, namespace, name)?.map_or(MaybeValue::NONE, MaybeValue::some));
        }
        let wrapped = self.wrapped_function(object);
        if wrapped != Value::UNSET && is_copied_name_text(text) {
            let found = self.with_roots(&[wrapped, name], |vm| {
                vm.with_stack(|vm| {
                    let symbol = vm.find_or_fill_attr_name(wrapped, name)?;
                    vm.find_value_in_registers(wrapped, name, symbol)
                })
            })?;
            if found.is_some() {
                return Ok(found);
            }
            // The hook on `wrapped` can have added this attribute to the class.
            let text = self.heap.str(name).map_or("", |text| text.as_str());
            if let Some(symbol) = self.find_symbol(text)
                && let Some(attribute) = self.lookup_type(owner, symbol)?.into_option()
            {
                return self.bind(attribute, object, owner).map(MaybeValue::some);
            }
        }
        if owner == TypeId::BOUND_METHOD {
            let function = self.innermost_function(object);
            let symbol = self.find_or_fill_attr_name(function, name)?;
            return self
                .read_value_in_registers(function, name, symbol)
                .map(MaybeValue::some);
        }
        let text = self.heap.str(name).map_or("", |text| text.as_str());
        self.check_known_text(object, text)?;
        Ok(MaybeValue::NONE)
    }

    /// Can collect, but does not need its arguments after that.
    fn write_attr_value(&mut self, object: Value, name: Value, value: Value) -> Result<(), Raised> {
        self.can_collect_but_keeps(&[object, name, value]);
        if let Some(symbol) = self.find_or_fill_attr_name(object, name)? {
            return self.write_attr(object, symbol, value);
        }
        let text = self.heap.str(name).map_or("", |text| text.as_str());
        if let Some(class) = self.heap.get::<Type>(object).map(|class| class.id) {
            self.check_mutable_text(class, text)?;
            check_class_attribute_text(text)?;
            let symbol = self.intern_value(name)?;
            return self.set_class_attribute(class, symbol, value);
        }
        let owner = self.type_of(object);
        if owner == TypeId::MODULE {
            let namespace = self.object::<Module>(object)?.namespace;
            return dict::insert(self, namespace, name, value).map(drop);
        }
        if owner == TypeId::FUNCTION {
            self.check_function_name_text(text, Some(value))?;
            let symbol = self.intern_value(name)?;
            return self.set_function_attribute(object, symbol, value);
        }
        if self.type_object(owner).instances.has_dict && self.heap.attributes(object).is_some() {
            let symbol = self.intern_value(name)?;
            if self
                .heap
                .set_attr(object, &mut self.shapes, symbol, value)?
            {
                return Ok(());
            }
            return Err(self.no_change(object, symbol, false));
        }
        Err(self.no_change_text(object, text, false))
    }

    /// Can collect, but does not need its arguments after that.
    fn erase_attr_value(&mut self, object: Value, name: Value) -> Result<(), Raised> {
        self.can_collect_but_keeps(&[object, name]);
        if let Some(symbol) = self.find_or_fill_attr_name(object, name)? {
            return self.erase_attr(object, symbol);
        }
        if self.type_of(object) == TypeId::MODULE {
            return self.delete_module_attribute(object, name);
        }
        self.erase_attr_missing(object, name)
    }

    fn delete_module_attribute(&mut self, object: Value, name: Value) -> Result<(), Raised> {
        let namespace = self.object::<Module>(object)?.namespace;
        dict::remove(self, namespace, name)?
            .map(drop)
            .ok_or_else(|| self.no_attribute_value(object, name))
    }

    #[cold]
    #[inline(never)]
    fn erase_attr_missing(&self, object: Value, name: Value) -> Result<(), Raised> {
        let text = self.heap.str(name).map_or("", |text| text.as_str());
        let class = self.heap.get::<Type>(object).map(|class| class.id);
        if let Some(class) = class {
            self.check_mutable_text(class, text)?;
            self.check_deletable_text(class, text)?;
        }
        let owner = self.type_of(object);
        if owner == TypeId::FUNCTION {
            self.check_function_name_text(text, None)?;
        }
        if self.copies_attribute_text(object, text) {
            let class = &self.type_object(owner).name;
            return Err(Raised::not_supported(&format!(
                "deleting '{text}' of a '{class}' object"
            )));
        }
        if class.is_some() || self.type_object(owner).instances.has_dict {
            self.check_known_text(object, text)?;
            return Err(self.no_attribute_text(object, text));
        }
        Err(self.no_change_text(object, text, false))
    }

    fn find_or_fill_attr_name(
        &mut self,
        object: Value,
        name: Value,
    ) -> Result<Option<Symbol>, Raised> {
        let slice = checked_attr_str(self, name)?.as_str();
        if let Some(symbol) = self.find_symbol(slice) {
            return Ok(Some(symbol));
        }
        self.find_after_fill_value(object, name)
    }

    #[cold]
    #[inline(never)]
    fn find_after_fill_value(
        &mut self,
        object: Value,
        name: Value,
    ) -> Result<Option<Symbol>, Raised> {
        if !self.ensure_attr_mros_filled(object)? {
            return Ok(None);
        }
        let Some(text) = self.heap.str(name) else {
            return Ok(None);
        };
        Ok(self.find_symbol(text.as_str()))
    }

    /// Populates any unfilled built-in types whose attributes could be reached from `object`.
    /// Returns whether at least one built-in type was filled.
    fn ensure_attr_mros_filled(&mut self, object: Value) -> Result<bool, Raised> {
        let mut filled_any = false;
        let owner = self.type_of(object);
        if is_built_in(owner) && !self.type_object(owner).filled {
            self.ensure_mro_filled(owner)?;
            filled_any = true;
        }
        if let Some(class) = self.heap.get::<Type>(object).map(|class| class.id)
            && is_built_in(class)
            && !self.type_object(class).filled
        {
            self.ensure_mro_filled(class)?;
            filled_any = true;
        }
        if owner == TypeId::SUPER
            && let Some(target) = self
                .heap
                .get::<Super>(object)
                .map(|known| known.object_type)
            && target != TypeId::UNSET
            && is_built_in(target)
            && !self.type_object(target).filled
        {
            self.ensure_mro_filled(target)?;
            filled_any = true;
        }
        if owner == TypeId::BOUND_METHOD {
            let func_type = self.type_of(self.innermost_function(object));
            if is_built_in(func_type) && !self.type_object(func_type).filled {
                self.ensure_mro_filled(func_type)?;
                filled_any = true;
            }
        }
        Ok(filled_any)
    }
}
