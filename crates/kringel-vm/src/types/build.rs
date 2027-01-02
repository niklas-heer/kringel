//! Creating classes: the `class` statement, `type(name, bases, namespace)` and everything
//! that `CPython` does between the two.
//!
//! A class statement runs its body with a new namespace and then calls the metaclass, which
//! normally leads to `type.__new__`. That one creates the class, tells the attributes their
//! names with `__set_name__`, and tells the bases with `__init_subclass__`.

use crate::error::{ErrorKind, Raised};
use crate::heap::{CellObject, ClassMethod, Dict, Property, StaticMethod, Type, TypeId};
use crate::memory::Memory;
use crate::native::{Args, Keywords};
use crate::types::shape::Symbol;
use crate::types::{
    InstanceParts, NameTable, NewClass, PropertySpec, Special, class, copy_name, dict, proxy, tuple,
};
use crate::value::{MaybeValue, Value};
use crate::vm::Vm;

/// The entry `__dict__` of a class whose instances have attributes.
static DICT: PropertySpec = PropertySpec::new("__dict__", proxy::view, Some(proxy::replace));

/// There are no weak references yet, so no object has one.
static WEAKREF: PropertySpec = PropertySpec::new("__weakref__", |_vm, _args| Ok(Value::NONE), None);

/// The class statement.
impl Vm {
    /// Runs a class statement: `body` fills a namespace, and the metaclass makes the class
    /// from it. `keywords` is a new dictionary or unset.
    ///
    /// **A collection can happen inside.** All values must be roots.
    pub fn build_class(
        &mut self,
        body: Value,
        name: Value,
        bases: Value,
        keywords: Value,
    ) -> Result<Value, Raised> {
        self.can_collect(&[body, name, bases, keywords]);
        let original = bases;
        let bases = self.resolve_bases(bases)?;
        // One register is for the metaclass, one for the namespace, and one for the cell.
        self.with_registers(4, &[bases], |vm, start| {
            let [metaclass_at, namespace_at, cell_at] =
                [1_usize, 2, 3].map(|offset| start.saturating_add(offset));
            let (metaclass, known) = vm.choose_metaclass(bases, keywords)?;
            vm.interpreter.set_register(metaclass_at, metaclass);
            let keywords = if keywords == Value::UNSET {
                Keywords::None
            } else {
                Keywords::Dict(keywords)
            };
            let namespace = vm.prepare(metaclass, known, name, bases, keywords)?;
            vm.interpreter.set_register(namespace_at, namespace);
            let cell = vm.run_class_body(body, namespace, cell_at)?;
            if bases != original {
                let key = vm.heap.alloc_str("__orig_bases__")?;
                vm.set_item(namespace, key, original)?;
            }
            let class = if known == Some(TypeId::TYPE) {
                vm.new_class(TypeId::TYPE, name, bases, namespace, keywords)?
            } else {
                vm.call_values(metaclass, None, &[name, bases, namespace], keywords)?
            };
            vm.check_class_cell(cell, class, name)?;
            Ok(class)
        })
    }

    /// Runs the body of a class and returns the cell for `__class__`, or an unset value if no
    /// function in it uses that name. The register at `cell_at` keeps the cell alive.
    fn run_class_body(
        &mut self,
        body: Value,
        namespace: Value,
        cell_at: usize,
    ) -> Result<Value, Raised> {
        let outer = self.interpreter.replace_class_cell(Value::UNSET);
        // The class around this one can lose its cell while the body runs.
        self.interpreter.set_register(cell_at, outer);
        let result = self.call_values(body, None, &[namespace], Keywords::None);
        let cell = self.interpreter.replace_class_cell(outer);
        self.interpreter.set_register(cell_at, cell);
        result.map(|_| cell)
    }

    /// Replaces each base that is no class with what its `__mro_entries__` returns.
    fn resolve_bases(&mut self, bases: Value) -> Result<Value, Raised> {
        self.charge_items(self.tuple(bases).map_or(0, <[Value]>::len))?;
        let all: Vec<Value> = self.tuple(bases).unwrap_or_default().to_vec();
        if all
            .iter()
            .all(|&base| self.heap.get::<Type>(base).is_some())
        {
            return Ok(bases);
        }
        self.without_collection(|vm| {
            let name = vm.intern("__mro_entries__")?;
            let mut resolved = Vec::with_capacity(all.len());
            let mut is_changed = false;
            for base in all {
                if vm.heap.get::<Type>(base).is_some() {
                    resolved.push(base);
                    continue;
                }
                let Some(entries) = vm.find_attr(base, name)? else {
                    resolved.push(base);
                    continue;
                };
                let entries = vm.call(entries, &[bases])?;
                let Some(entries) = vm.tuple(entries) else {
                    return Err(Raised::type_error("__mro_entries__ must return a tuple"));
                };
                resolved.extend_from_slice(entries);
                is_changed = true;
            }
            if !is_changed {
                return Ok(bases);
            }
            vm.heap.alloc_tuple(&resolved)
        })
    }

    /// Takes the metaclass out of the keywords, or finds the one of the bases. Returns it
    /// together with its id, if it is a class.
    fn choose_metaclass(
        &mut self,
        bases: Value,
        keywords: Value,
    ) -> Result<(Value, Option<TypeId>), Raised> {
        let given = if keywords == Value::UNSET {
            None
        } else {
            let key = self.heap.alloc_str("metaclass")?;
            dict::remove(self, keywords, key)?
        };
        let metaclass = if let Some(given) = given {
            given
        } else {
            let first = self.tuple(bases).and_then(|bases| bases.first().copied());
            self.try_type_value(first.map_or(TypeId::TYPE, |base| self.type_of(base)))?
        };
        let Some(id) = self.heap.get::<Type>(metaclass).map(|class| class.id) else {
            return Ok((metaclass, None));
        };
        let id = self.most_special_metaclass(id, bases)?;
        Ok((self.try_type_value(id)?, Some(id)))
    }

    /// The one of the metaclasses that all others are a base of.
    fn most_special_metaclass(&self, id: TypeId, bases: Value) -> Result<TypeId, Raised> {
        let mut winner = id;
        for &base in self.tuple(bases).unwrap_or_default() {
            let other = self.type_of(base);
            if self.is_subclass(winner, other) {
                continue;
            }
            if !self.is_subclass(other, winner) {
                return Err(Raised::type_error(
                    "metaclass conflict: the metaclass of a derived class must be a \
                     (non-strict) subclass of the metaclasses of all its bases",
                ));
            }
            winner = other;
        }
        Ok(winner)
    }

    /// Asks the metaclass for the namespace.
    fn prepare(
        &mut self,
        metaclass: Value,
        id: Option<TypeId>,
        name: Value,
        bases: Value,
        keywords: Keywords,
    ) -> Result<Value, Raised> {
        if id == Some(TypeId::TYPE) {
            return dict::try_new(self);
        }
        let prepare = Special::Prepare.symbol();
        let Some(prepare) = self
            .find_attr_in_registers(metaclass, prepare)?
            .into_option()
        else {
            return dict::try_new(self);
        };
        let namespace = self.call_values(prepare, None, &[name, bases], keywords)?;
        if !self.has_special(namespace, Special::GetItem) {
            let class = id.map_or("<metaclass>", |id| &self.type_object(id).name);
            let given = self.type_name(namespace);
            return Err(Raised::type_error(format!(
                "{class}.__prepare__() must return a mapping, not {given}"
            )));
        }
        Ok(namespace)
    }

    /// A metaclass can lose the entry `__classcell__`. Methods with `super()` would not work.
    fn check_class_cell(&mut self, cell: Value, class: Value, name: Value) -> Result<(), Raised> {
        if self.heap.get::<Type>(class).is_none() {
            return Ok(());
        }
        let Some(cell) = self.heap.get::<CellObject>(cell) else {
            return Ok(());
        };
        let found = cell.value;
        if found == class {
            return Ok(());
        }
        self.without_collection(|vm| {
            let name = vm.repr_text(name)?;
            let class = vm.repr_text(class)?;
            if found == Value::UNSET {
                return Err(Raised::new(
                    ErrorKind::RuntimeError,
                    format!(
                        "__class__ not set defining {name} as {class}. Was __classcell__ \
                         propagated to type.__new__?"
                    ),
                ));
            }
            let found = vm.repr_text(found)?;
            Err(Raised::type_error(format!(
                "__class__ set to {found} defining {name} as {class}"
            )))
        })
    }

    fn repr_text(&mut self, value: Value) -> Result<String, Raised> {
        let text = self.repr(value)?;
        let text = self.heap.str(text).map_or("", |text| text.as_str());
        Ok(text.to_owned())
    }
}

/// `type.__new__(metaclass, name, bases, namespace, **keywords)`, and `type(object)`.
pub fn new_type(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let metaclass = args.class(vm, TypeId::TYPE)?;
    let count = args.rest_len();
    let keywords = args.extra_keywords(vm);
    if metaclass == TypeId::TYPE && count != 3 {
        let is_empty = keywords.is_none_or(|keywords| Keywords::Dict(keywords).is_empty(vm));
        return match args.rest(vm, 0) {
            Some(object) if count == 1 && is_empty => Ok(vm.try_type_value(vm.type_of(object))?),
            Some(_) if count == 1 => Err(Raised::type_error("type() takes no keyword arguments")),
            _ => Err(Raised::type_error("type() takes 1 or 3 arguments")),
        };
    }
    let argument = |index| args.rest(vm, index);
    let (Some(name), Some(bases), Some(namespace), 3) =
        (argument(0), argument(1), argument(2), count)
    else {
        return Err(Raised::type_error(format!(
            "type.__new__() takes exactly 3 arguments ({count} given)"
        )));
    };
    let checks = [
        (vm.heap.str(name).is_some(), "str", name),
        (vm.tuple(bases).is_some(), "tuple", bases),
        (vm.heap.get::<Dict>(namespace).is_some(), "dict", namespace),
    ];
    for (position, (is_right, expected, given)) in (1..).zip(checks) {
        if !is_right {
            let given = vm.type_name(given);
            return Err(Raised::type_error(format!(
                "type.__new__() argument {position} must be {expected}, not {given}"
            )));
        }
    }
    let keywords = keywords.map_or(Keywords::None, Keywords::Dict);
    vm.new_class(metaclass, name, bases, namespace, keywords)
}

/// What a new class adds to the parts of its base.
struct Additions {
    /// The names in `__slots__`, sorted, as `CPython` puts them into the class.
    slots: Vec<String>,
    has_dict: bool,
    has_weakref: bool,
}

/// Creating the class.
impl Vm {
    /// Creates a class from a namespace, which stays as it is.
    ///
    /// **A collection can happen inside.** All values and `keywords` must be roots.
    fn new_class(
        &mut self,
        metaclass: TypeId,
        name: Value,
        bases: Value,
        namespace: Value,
        keywords: Keywords,
    ) -> Result<Value, Raised> {
        self.can_collect(&[name, bases, namespace]);
        self.can_collect_in_call(Value::UNSET, keywords);
        if let Some(&base) = self
            .tuple(bases)
            .unwrap_or_default()
            .iter()
            .find(|&&base| self.heap.get::<Type>(base).is_none())
        {
            let name = self.intern("__mro_entries__")?;
            if self.find_attr(base, name)?.is_some() {
                return Err(Raised::type_error(
                    "type() doesn't support MRO entry resolution; use types.new_class()",
                ));
            }
        }
        let winner = self.most_special_metaclass(metaclass, bases)?;
        if winner != metaclass {
            let new = self.special_value_of(winner, Special::New)?;
            if new != self.special_value_of(TypeId::TYPE, Special::New)? {
                let class = self.try_type_value(winner)?;
                let new = self.constructor(winner, new)?;
                let arguments = [name, bases, namespace];
                return self.with_roots(&[new], |vm| {
                    vm.call_values(new, Some(class), &arguments, keywords)
                });
            }
        }
        let class = self.without_collection(|vm| vm.class_from(winner, name, bases, namespace))?;
        // The table of types keeps the class, and the class keeps its attributes.
        self.name_attributes(class)?;
        self.tell_bases(class, keywords)?;
        self.try_type_value(class)
    }

    /// The ids of the bases, which are `object` if there are none.
    fn base_ids(&self, bases: Value, pending: &mut Memory) -> Result<Vec<TypeId>, Raised> {
        let bases = self.tuple(bases).unwrap_or_default();
        let mut ids = Vec::new();
        pending.reserve(&mut ids, bases.len().max(1))?;
        if bases.is_empty() {
            ids.push(TypeId::OBJECT);
        }
        for &base in bases {
            let base = self
                .heap
                .get::<Type>(base)
                .ok_or_else(|| Raised::type_error("bases must be types"))?;
            ids.push(base.id);
        }
        Ok(ids)
    }

    fn class_from(
        &mut self,
        metaclass: TypeId,
        name: Value,
        bases: Value,
        namespace: Value,
    ) -> Result<TypeId, Raised> {
        let mut pending = self.types.memory.staging();
        let bases = self.base_ids(bases, &mut pending)?;
        let base = self.best_base(&bases)?;
        self.check_metaclass(metaclass)?;
        let name = self.heap.str(name).map_or("", |name| name.as_str());
        if name.contains('\0') {
            return Err(Raised::value_error(
                "type name must not contain null characters",
            ));
        }
        let name = copy_name(&mut pending, name)?;
        let additions = self.additions(&name, base, &bases, namespace)?;
        let mut entries = self.entries_from(namespace, &mut pending)?;
        for &parent in &bases {
            self.charge_items(self.type_object(parent).mro.len())?;
        }
        let mro = self.resolution_order(&bases, &mut pending)?;
        // Some entries belong to one class, so they need its number before it is there. The
        // iterator of `__slots__` can create classes, so this must come after it.
        let id = self.types.next_id()?;
        let attributes = &mut entries.attributes;
        for slot in &additions.slots {
            let slot = self.intern(slot)?;
            let descriptor = self.slot(id, slot)?;
            attributes.set(slot, descriptor)?;
        }
        for (spec, is_there) in [
            (&DICT, additions.has_dict),
            (&WEAKREF, additions.has_weakref),
        ] {
            let name = self.intern(spec.name)?;
            if is_there && attributes.get(name).is_none() {
                attributes.set(name, self.computed(id, spec)?)?;
            }
        }
        let doc = self.intern("__doc__")?;
        if attributes.get(doc).is_none() {
            attributes.set(doc, Value::NONE)?;
        }
        // Equal objects need equal hashes, so a class must define both.
        let hash = Special::Hash.symbol();
        if attributes.get(Special::Eq.symbol()).is_some() && attributes.get(hash).is_none() {
            attributes.set(hash, Value::NONE)?;
        }
        let known = self.type_object(base).instances;
        if self.types.next_id()? != id {
            return Err(Raised::new(
                ErrorKind::RuntimeError,
                "another class appeared while this one was created",
            ));
        }
        self.publish_class(
            NewClass {
                name,
                bases,
                mro,
                metaclass,
                attributes: entries.attributes,
            },
            entries.qualified_name,
            pending,
        )?;
        let parts = InstanceParts {
            has_dict: known.has_dict || additions.has_dict,
            has_weakref: known.has_weakref || additions.has_weakref,
        };
        self.types.set_parts(id, parts, !additions.slots.is_empty());
        if let Some(cell) = entries.cell {
            let class = self.try_type_value(id)?;
            self.object_mut::<CellObject>(cell)?.value = class;
        }
        Ok(id)
    }

    /// A metaclass can replace the order in which attributes are searched.
    fn check_metaclass(&mut self, metaclass: TypeId) -> Result<(), Raised> {
        if metaclass == TypeId::TYPE {
            return Ok(());
        }
        let name = self.intern("mro")?;
        let own = self.lookup_type(metaclass, name)?.into_option();
        if own != self.lookup_type(TypeId::TYPE, name)?.into_option() {
            return Err(Raised::not_supported("a metaclass with its own 'mro'"));
        }
        Ok(())
    }

    /// Copies the entries of a namespace that become attributes.
    fn entries_from(&mut self, namespace: Value, pending: &mut Memory) -> Result<Entries, Raised> {
        let mut entries = Entries {
            attributes: NameTable::tracked(self.interrupt()),
            qualified_name: None,
            cell: None,
        };
        let module = self.intern("__module__")?;
        let mut index = 0;
        let mut has_module = false;
        while let Some(entry) = dict::next_entry::<Dict>(self, namespace, index)? {
            self.charge_step()?;
            index = entry.next;
            let Some(text) = self.heap.str(entry.key) else {
                return Err(Raised::not_supported(
                    "a key of a class namespace that is no string",
                ));
            };
            let text = text.as_str().to_owned();
            let symbol = self.attribute_name(entry.key)?;
            self.check_class_attribute(symbol)?;
            has_module |= symbol == module;
            let value = match text.as_str() {
                "__qualname__" => {
                    let name = self.checked_name(entry.item, pending)?;
                    if let Some(old) = entries.qualified_name.replace(name) {
                        pending.release(old.capacity());
                    }
                    continue;
                }
                "__classcell__" => {
                    entries.cell = Some(self.checked_cell(entry.item)?);
                    continue;
                }
                "__new__" => self.wrap_function(entry.item, false)?,
                "__init_subclass__" | "__class_getitem__" => {
                    self.wrap_function(entry.item, true)?
                }
                _ => entry.item,
            };
            entries.attributes.set(symbol, value)?;
        }
        if !has_module {
            // A class statement stores the name itself. There is only one module.
            let name = self.heap.alloc_str("__main__")?;
            entries.attributes.set(module, name)?;
        }
        Ok(entries)
    }

    fn checked_name(&self, name: Value, pending: &mut Memory) -> Result<String, Raised> {
        let Some(text) = self.heap.str(name) else {
            let given = self.type_name(name);
            return Err(Raised::type_error(format!(
                "type __qualname__ must be a str, not {given}"
            )));
        };
        copy_name(pending, text.as_str())
    }

    fn checked_cell(&mut self, cell: Value) -> Result<Value, Raised> {
        if self.heap.get::<CellObject>(cell).is_some() {
            return Ok(cell);
        }
        let class = class::repr_type(self, self.try_type_value(self.type_of(cell))?)?;
        let class = self.heap.str(class).map_or("", |class| class.as_str());
        Err(Raised::type_error(format!(
            "__classcell__ must be a nonlocal cell, not {class}"
        )))
    }

    /// A few methods work without an instance, even if the program does not say so.
    fn wrap_function(&self, value: Value, is_class_method: bool) -> Result<Value, Raised> {
        if self.type_of(value) != TypeId::FUNCTION {
            return Ok(value);
        }
        let function = value;
        if is_class_method {
            self.heap.try_alloc(ClassMethod { function })
        } else {
            self.heap.try_alloc(StaticMethod { function })
        }
    }
}

struct Entries {
    attributes: NameTable,
    qualified_name: Option<String>,
    cell: Option<Value>,
}

/// `__slots__`
impl Vm {
    /// Decides what the instances get that those of the base do not have.
    fn additions(
        &mut self,
        class: &str,
        base: TypeId,
        bases: &[TypeId],
        namespace: Value,
    ) -> Result<Additions, Raised> {
        let known = self.type_object(base);
        let (layout, parts) = (known.layout, known.instances);
        // `CPython` keeps the contents of these in the object itself, so nothing can follow.
        let has_items = matches!(
            layout,
            TypeId::INT | TypeId::BYTES | TypeId::TUPLE | TypeId::TYPE
        );
        let may_add_dict = !parts.has_dict;
        let may_add_weakref = !parts.has_weakref && !has_items;
        let key = self.heap.alloc_str("__slots__")?;
        let Some(slots) = dict::get(self, namespace, key)? else {
            return Ok(Additions {
                slots: Vec::new(),
                has_dict: may_add_dict,
                has_weakref: may_add_weakref,
            });
        };
        let slots = if self.heap.str(slots).is_some() {
            vec![slots]
        } else {
            let slots = tuple::from_iterable(self, slots, TypeId::TUPLE)?;
            self.tuple(slots).unwrap_or_default().to_vec()
        };
        if has_items && !slots.is_empty() {
            let name = &self.type_object(base).name;
            return Err(Raised::type_error(format!(
                "nonempty __slots__ not supported for subtype of '{name}'"
            )));
        }
        let mut added = Additions {
            slots: Vec::new(),
            has_dict: false,
            has_weakref: false,
        };
        let mut names = Vec::new();
        for slot in slots {
            self.charge_step()?;
            let name = self.checked_slot(slot)?;
            let (is_added, may_add) = match name.as_str() {
                "__dict__" => (&mut added.has_dict, may_add_dict),
                "__weakref__" => (&mut added.has_weakref, may_add_weakref),
                _ => {
                    names.push(mangled(class, &name));
                    continue;
                }
            };
            if !may_add || *is_added {
                return Err(Raised::type_error(format!(
                    "{name} slot disallowed: we already got one"
                )));
            }
            *is_added = true;
        }
        for name in &names {
            let key = self.heap.alloc_str(name)?;
            let is_there = dict::get(self, namespace, key)?.is_some();
            if is_there && !matches!(name.as_str(), "__qualname__" | "__classcell__") {
                let name = self.repr_text(key)?;
                return Err(Raised::value_error(format!(
                    "{name} in __slots__ conflicts with class variable"
                )));
            }
        }
        // A copy of the standard sort for this place alone would take more than 4 KB.
        let mut sorted: Vec<String> = Vec::with_capacity(names.len());
        for name in names {
            if let Err(position) = sorted.binary_search(&name) {
                sorted.insert(position, name);
            }
        }
        added.slots = sorted;
        // Another base can have what this one does not.
        for &other in bases.iter().filter(|&&other| other != base) {
            let parts = self.type_object(other).instances;
            added.has_dict |= may_add_dict && parts.has_dict;
            added.has_weakref |= may_add_weakref && parts.has_weakref;
        }
        Ok(added)
    }

    fn checked_slot(&self, slot: Value) -> Result<String, Raised> {
        let Some(name) = self.heap.str(slot) else {
            let given = self.type_name(slot);
            return Err(Raised::type_error(format!(
                "__slots__ items must be strings, not '{given}'"
            )));
        };
        let name = name.as_str();
        let mut letters = name.chars();
        let is_first = |letter: char| letter == '_' || letter.is_alphabetic();
        if !letters.next().is_some_and(is_first)
            || !letters.all(|letter| letter == '_' || letter.is_alphanumeric())
        {
            return Err(Raised::type_error("__slots__ must be identifiers"));
        }
        Ok(name.to_owned())
    }
}

/// Puts the name of the class in front of a private name.
fn mangled(class: &str, name: &str) -> String {
    let class = class.trim_start_matches('_');
    if class.is_empty() || !name.starts_with("__") || name.ends_with("__") {
        return name.to_owned();
    }
    format!("_{class}{name}")
}

/// What happens after a class is there.
impl Vm {
    /// Calls `__set_name__` of the attributes.
    ///
    /// **A collection can happen inside.**
    fn name_attributes(&mut self, class: TypeId) -> Result<(), Raised> {
        self.can_collect(&[]);
        let attributes = self.type_object(class).attributes.iter();
        let named: Vec<(Symbol, Value)> = attributes
            .filter(|&(_, value)| self.has_special(value, Special::SetName))
            .collect();
        if named.is_empty() {
            return Ok(());
        }
        let values: Vec<Value> = named.iter().map(|&(_, value)| value).collect();
        // A method can replace the attributes that come after it.
        self.with_roots(&values, |vm| {
            let owner = vm.try_type_value(class)?;
            for (name, value) in named {
                vm.charge_step()?;
                let name = vm.symbol_value(name)?;
                if vm.type_of(value) == TypeId::PROPERTY {
                    vm.object_mut::<Property>(value)?.name = name;
                    continue;
                }
                vm.call_special_in_registers(value, Special::SetName, &[owner, name])?;
            }
            Ok(())
        })
    }

    /// Calls `super(class, class).__init_subclass__(**keywords)`.
    ///
    /// **A collection can happen inside.** `keywords` must be a root.
    fn tell_bases(&mut self, class: TypeId, keywords: Keywords) -> Result<(), Raised> {
        self.can_collect_in_call(Value::UNSET, keywords);
        let name = Special::InitSubclass.symbol();
        let order = self.type_object(class).mro.iter().skip(1);
        let found = order
            .copied()
            .find_map(|base| self.type_object(base).attributes.get(name));
        let Some(method) = found else {
            return Ok(());
        };
        let default = self.lookup_type(TypeId::OBJECT, name)?;
        if MaybeValue::some(method) == default && keywords.is_empty(self) {
            return Ok(());
        }
        let method = self.bind(method, Value::UNSET, class)?;
        self.call_values(method, None, &[], keywords)?;
        Ok(())
    }
}

/// The order of the classes.
impl Vm {
    /// Finds the base whose parts the instances of a new class get. The other bases must not
    /// have parts that this one does not have.
    pub fn best_base(&self, bases: &[TypeId]) -> Result<TypeId, Raised> {
        let mut best: Option<(TypeId, TypeId)> = None;
        for &base in bases {
            let class = self.type_object(base);
            if !class.can_be_base {
                let name = &class.name;
                return Err(if is_later_base(base) {
                    Raised::not_supported(&format!("'{name}' as a base"))
                } else {
                    Raised::type_error(format!("type '{name}' is not an acceptable base type"))
                });
            }
            let candidate = class.solid;
            best = match best {
                None => Some((base, candidate)),
                Some((_, solid)) if self.is_subclass(solid, candidate) => best,
                Some((_, solid)) if self.is_subclass(candidate, solid) => Some((base, candidate)),
                Some(_) => {
                    return Err(Raised::type_error(
                        "multiple bases have instance lay-out conflict",
                    ));
                }
            };
        }
        Ok(best.map_or(TypeId::OBJECT, |(base, _)| base))
    }

    /// Computes the order in which attributes are searched, without the class itself. This
    /// is the C3 algorithm: every class comes before its bases, and the order of the bases
    /// stays in each class.
    fn resolution_order(
        &self,
        bases: &[TypeId],
        pending: &mut Memory,
    ) -> Result<Vec<TypeId>, Raised> {
        let duplicate = bases.iter().enumerate().find(|&(index, base)| {
            let later = bases.iter().skip(index.saturating_add(1));
            later.into_iter().any(|other| other == base)
        });
        if let Some((_, &base)) = duplicate {
            let name = &self.type_object(base).name;
            return Err(Raised::type_error(format!("duplicate base class {name}")));
        }
        // Leave one slot for the new class. Its ID is assigned after running user code.
        let mut order = Vec::new();
        if let &[base] = bases {
            let inherited = &self.type_object(base).mro;
            pending.reserve(&mut order, inherited.len().saturating_add(1))?;
            order.extend_from_slice(inherited);
            return Ok(order);
        }
        let mut lists = Vec::new();
        lists
            .try_reserve_exact(bases.len().saturating_add(1))
            .map_err(|_| Raised::memory_error())?;
        lists.extend(
            bases
                .iter()
                .map(|&base| self.type_object(base).mro.as_ref()),
        );
        lists.push(bases);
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
            pending.reserve(&mut order, 2)?;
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
        TypeId::SUPER
            | TypeId::ENUMERATE
            | TypeId::ZIP
            | TypeId::MAP
            | TypeId::FILTER
            | TypeId::REVERSED
    )
}

#[cfg(test)]
mod class_budget {
    use super::*;
    use crate::Engine;

    #[test]
    fn denied_qualified_name_leaves_the_namespace_and_cell_ready_for_retry() {
        let limit = 1 << 24;
        let mut vm = Vm::try_new(Engine::builder().options, limit).unwrap();
        let name = vm.heap.alloc_str("C").unwrap();
        let bases = vm.heap.alloc_tuple(&[]).unwrap();
        let namespace = dict::try_new(&vm).unwrap();
        let key = vm.heap.alloc_str("__qualname__").unwrap();
        let text = "Outer.".repeat(2048);
        let qualified = vm.heap.alloc_str(&text).unwrap();
        let cell_key = vm.heap.alloc_str("__classcell__").unwrap();
        let cell = vm
            .heap
            .try_alloc(CellObject {
                value: Value::UNSET,
            })
            .unwrap();
        dict::insert(&mut vm, namespace, cell_key, cell).unwrap();
        dict::insert(&mut vm, namespace, key, qualified).unwrap();
        let next = vm.types.next_id().unwrap();
        let held = limit
            .strict_sub(vm.interrupt().retained())
            .strict_sub(text.len());
        vm.interrupt().charge_memory(held).unwrap();
        let create = |vm: &mut Vm| {
            vm.without_collection(|vm| vm.class_from(TypeId::TYPE, name, bases, namespace))
        };
        assert_eq!(create(&mut vm), Err(Raised::Stopped));
        assert!(vm.interrupt().take_memory_denial());
        vm.interrupt().release_memory(held);
        assert_eq!(vm.types.next_id(), Ok(next));
        assert_eq!(dict::get(&mut vm, namespace, key), Ok(Some(qualified)));
        assert_eq!(dict::get(&mut vm, namespace, cell_key), Ok(Some(cell)));
        assert_eq!(vm.heap.get::<CellObject>(cell).unwrap().value, Value::UNSET);
        assert_eq!(create(&mut vm), Ok(next));
        assert_eq!(vm.types.get(next).qualified_name(), text);
        assert_eq!(
            vm.heap.get::<CellObject>(cell).unwrap().value,
            vm.type_value(next)
        );
    }
}
