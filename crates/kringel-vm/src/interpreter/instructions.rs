//! The instructions that the main loop does not handle itself.
//!
//! They read and change registers by their position, with a check. The main loop gets the
//! pointer to its registers again after each of them.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "register positions are far below the limits of usize"
)]

use kringel_bytecode::{Instruction, Op};

use super::items::check_set;
use super::{CodeId, Frame, Interpreter};
use crate::error::{ErrorKind, Raised};
use crate::heap::{
    BoundMethod, CellObject, Dict, Function, List, Module, NativeFunction, Set, Slice, Type, TypeId,
};
use crate::table::Table;
use crate::types::shape::Symbol;
use crate::types::{Special, dict, function, is_built_in, list, set, tuple};
use crate::value::Value;
use crate::vm::Vm;

/// Registers of the running function, by their number.
impl Interpreter {
    pub(super) fn base(&self) -> usize {
        self.frames.last().map_or(0, |frame| frame.base)
    }

    pub(super) fn local(&self, register: u16) -> Value {
        self.register(self.base() + usize::from(register))
    }

    pub(super) fn set_local(&mut self, register: u16, value: Value) {
        self.set_register(self.base() + usize::from(register), value);
    }

    /// The `count` registers from `first` on.
    fn row(&self, first: u16, count: usize) -> &[Value] {
        let start = self.base() + usize::from(first);
        self.stack.get(start..start + count).unwrap_or_default()
    }
}

/// Values that only a damaged file leads to.
impl Vm {
    /// Returns the value of a register, or an error if it has none.
    fn set_value(&self, register: u16) -> Result<Value, Raised> {
        let value = self.interpreter.local(register);
        if value == Value::UNSET {
            return Err(Raised::unset());
        }
        Ok(value)
    }

    /// Returns the values of a row of registers, or an error if one has none.
    fn set_values(&self, first: u16, count: usize) -> Result<&[Value], Raised> {
        let values = self.interpreter.row(first, count);
        if values.len() != count || values.contains(&Value::UNSET) {
            return Err(Raised::unset());
        }
        Ok(values)
    }

    /// The error for an object of another type than the instruction needs.
    #[cold]
    fn unexpected(&self, value: Value, expected: &str) -> Raised {
        if value == Value::UNSET {
            return Raised::unset();
        }
        let name = self.type_name(value);
        Raised::type_error(format!("the program needs a {expected} here, not '{name}'"))
    }
}

/// The instructions that the main loop does not know.
impl Vm {
    /// Runs one instruction completely, also storing its result.
    #[inline(never)]
    pub(super) fn execute_other(&mut self, instruction: Instruction) -> Result<(), Raised> {
        let Instruction { op, a, b, .. } = instruction;
        // The names in the instructions are symbols since loading.
        let name = Symbol(u32::try_from(instruction.value()).unwrap_or(u32::MAX));
        let result = match op {
            Op::DeleteLocal => {
                if self.interpreter.local(a) == Value::UNSET {
                    return Err(self.unbound_local(a));
                }
                Value::UNSET
            }
            Op::DeleteGlobal => return self.delete_global(instruction),
            Op::MakeFunction => self.make_function(CodeId(name.0))?,
            Op::MakeCell => {
                let value = match b {
                    0 => Value::UNSET,
                    _ => self.interpreter.local(a),
                };
                self.heap.try_alloc(CellObject { value })?
            }
            Op::DeleteCell => return self.delete_cell(a),
            Op::DeleteItem => {
                let (object, key) = (self.set_value(a)?, self.set_value(b)?);
                return self.delete_item_in_registers(object, key);
            }
            Op::DeleteAttr => {
                let object = self.set_value(a)?;
                return self.delete_attr_in_registers(object, name);
            }
            Op::GetLen => {
                let length = self.len_in_registers(self.set_value(b)?)?;
                self.try_int(length)?
            }
            Op::MatchSequence | Op::MatchMapping => self.matches_kind(op, self.set_value(b)?),
            Op::MatchKeys => self.match_keys(self.set_value(b)?, self.set_value(instruction.c)?)?,
            Op::MatchClass => {
                let &[subject, class, names] = self.set_values(b, 3)? else {
                    return Err(Raised::unset());
                };
                self.match_class(subject, class, names, usize::from(instruction.c))?
            }
            Op::UnpackRest => return self.unpack_rest(instruction),
            Op::SetAdd | Op::DictSet => return self.add_item(instruction),
            Op::ListExtend | Op::SetUpdate | Op::DictUpdate | Op::KeywordsUpdate => {
                return self.add_all(instruction);
            }
            Op::ListToTuple => self.list_to_tuple(b)?,
            Op::FormatValue => self.format_value(instruction)?,
            Op::SetDefaults | Op::SetKeywordDefaults | Op::SetAnnotations | Op::SetClosure => {
                return self.complete_function(instruction);
            }
            Op::MakeClass => self.make_class(instruction)?,
            Op::Import => self.import_symbol(name)?,
            Op::ImportFrom => {
                self.import_from(self.set_value(b)?, self.set_value(instruction.c)?)?
            }
            Op::LoadNamespace | Op::StoreNamespace | Op::DeleteNamespace
                if instruction.value() < 0 =>
            {
                return self.module_global(instruction);
            }
            Op::LoadNamespace => self.load_namespace(name)?,
            Op::StoreNamespace => return self.store_namespace(name, a),
            Op::DeleteNamespace => return self.delete_namespace(name),
            Op::RaiseAssertion => return Err(self.assertion(instruction)),
            Op::BuildList
            | Op::BuildTuple
            | Op::BuildSet
            | Op::BuildString
            | Op::BuildDict
            | Op::BuildSlice => self.build(instruction)?,
            _ => return Err(unknown_instruction()),
        };
        self.interpreter.set_local(a, result);
        Ok(())
    }
}

/// The error for an instruction that the main loop gives to a function that does not know
/// it. Only a mistake in this crate leads to it. Running it as another one would be worse.
#[cold]
#[inline(never)]
pub(super) fn unknown_instruction() -> Raised {
    Raised::not_supported("this instruction")
}

/// Creates a table for a display, reserving room up front when it does not fit inline.
fn table_for<V: Copy>(vm: &Vm, count: usize) -> Result<Table<V>, Raised> {
    if count > 8 {
        Table::for_heap(vm.interrupt(), count)
    } else {
        Ok(Table::new())
    }
}

/// Collections.
impl Vm {
    /// `BuildList` and the other instructions that create a collection.
    #[inline(never)]
    pub(super) fn build(&mut self, instruction: Instruction) -> Result<Value, Raised> {
        let Instruction { op, b, c, .. } = instruction;
        let count = usize::from(c);
        if matches!(op, Op::BuildList | Op::BuildTuple | Op::BuildString) {
            self.charge_items(count)?;
        }
        match op {
            Op::BuildList => {
                let items = self.set_values(b, count)?.to_vec();
                Ok(list::try_new(self, items)?)
            }
            Op::BuildTuple => self.heap.alloc_tuple(self.set_values(b, count)?),
            Op::BuildSet => {
                let set = self.heap.try_alloc(Set {
                    table: table_for(self, count)?,
                })?;
                self.without_collection(|vm| {
                    for index in 0..c {
                        vm.charge_step()?;
                        let item = vm.set_value(b + index)?;
                        set::add(vm, set, item)?;
                    }
                    Ok(set)
                })
            }
            Op::BuildDict => {
                let dict = self.heap.try_alloc(Dict {
                    table: table_for(self, count)?,
                })?;
                self.without_collection(|vm| {
                    for index in 0..c {
                        vm.charge_step()?;
                        let key = vm.set_value(b + 2 * index)?;
                        let value = vm.set_value(b + 2 * index + 1)?;
                        vm.insert(dict, key, value)?;
                    }
                    Ok(dict)
                })
            }
            Op::BuildSlice => {
                let &[start, stop, stride] = self.set_values(b, 3)? else {
                    return Err(Raised::unset());
                };
                Ok(self.heap.try_alloc(Slice {
                    start,
                    stop,
                    step: stride,
                })?)
            }
            Op::BuildString => {
                let mut parts = Vec::with_capacity(count);
                for &part in self.set_values(b, count)? {
                    let text = self.heap.str(part);
                    parts.push(
                        text.ok_or_else(|| self.unexpected(part, "string"))?
                            .as_str(),
                    );
                }
                self.heap.alloc_str_joined(&parts)
            }
            _ => Err(unknown_instruction()),
        }
    }

    /// `ListAppend`
    #[inline(never)]
    pub(super) fn append_to_list(&mut self, list: Value, item: Value) -> Result<(), Raised> {
        check_set(item)?;
        self.expect::<List>(list, "list")?;
        list::append(self, list, item)
    }

    /// `SetAdd` and `DictSet`
    fn add_item(&mut self, instruction: Instruction) -> Result<(), Raised> {
        let Instruction { op, a, b, c } = instruction;
        let collection = self.interpreter.local(a);
        let item = self.set_value(b)?;
        // No `without_collection` wrapper is needed here: the operands live in frame registers,
        // and `set::add` and `dict::insert` forbid collections inside `Vm::hash` and `Vm::equal`.
        if op == Op::SetAdd {
            self.expect::<Set>(collection, "set")?;
            return set::add(self, collection, item);
        }
        let value = self.set_value(c)?;
        self.expect::<Dict>(collection, "dictionary")?;
        self.insert(collection, item, value)
    }

    fn expect<T: crate::heap::HeapType>(&self, value: Value, name: &str) -> Result<(), Raised> {
        if self.heap.get::<T>(value).is_none() {
            return Err(self.unexpected(value, name));
        }
        Ok(())
    }

    /// `dict[key] = value`, without asking a subclass.
    fn insert(&mut self, dict: Value, key: Value, value: Value) -> Result<(), Raised> {
        dict::insert(self, dict, key, value).map(drop)
    }

    /// `ListExtend`, `SetUpdate`, `DictUpdate` and `KeywordsUpdate`: adds all items of
    /// another collection.
    fn add_all(&mut self, instruction: Instruction) -> Result<(), Raised> {
        let Instruction { op, a, b, .. } = instruction;
        let collection = self.interpreter.local(a);
        let other = self.set_value(b)?;
        match op {
            Op::ListExtend => {
                self.expect::<List>(collection, "list")?;
                list::extend_display(self, collection, other)
            }
            Op::SetUpdate => {
                self.expect::<Set>(collection, "set")?;
                set::update(self, collection, other)
            }
            Op::DictUpdate => {
                self.expect::<Dict>(collection, "dictionary")?;
                dict::merge_display(self, collection, other)
            }
            Op::KeywordsUpdate => {
                self.expect::<Dict>(collection, "dictionary")?;
                self.add_keywords(collection, other, a)
            }
            _ => Err(unknown_instruction()),
        }
    }

    /// Adds the entries of a mapping to the keywords of a call.
    fn add_keywords(
        &mut self,
        keywords: Value,
        mapping: Value,
        register: u16,
    ) -> Result<(), Raised> {
        // The called function, or the name of a class. See `Op::KeywordsUpdate`.
        let callee = register
            .checked_sub(2)
            .map_or(Value::UNSET, |callee| self.interpreter.local(callee));
        match dict::merge_unique(self, keywords, mapping) {
            Ok(None) => Ok(()),
            Ok(Some(key)) => self.with_roots(&[key], |vm| {
                let function = vm.callee_name(callee)?;
                let key = vm.str(key)?;
                let key = vm.heap.str(key).map_or("", |key| key.as_str());
                Err(Raised::type_error(format!(
                    "{function} got multiple values for keyword argument '{key}'"
                )))
            }),
            Err(raised) if self.is_error(&raised, ErrorKind::AttributeError) => {
                let function = self.callee_name(callee)?;
                let name = self.type_name(mapping);
                Err(Raised::type_error(format!(
                    "{function} argument after ** must be a mapping, not {name}"
                )))
            }
            Err(raised) => Err(raised),
        }
    }

    /// Replaces the error of `iter` for an object that has no way to iterate. `CPython`
    /// keeps an error that comes from the object itself.
    fn describe_not_iterable(
        &self,
        raised: Raised,
        value: Value,
        message: impl FnOnce() -> String,
    ) -> Raised {
        if self.is_not_iterable(&raised, value) {
            return Raised::type_error(message());
        }
        raised
    }

    /// Whether `iter` raised this error because the object has no way to iterate.
    fn is_not_iterable(&self, raised: &Raised, value: Value) -> bool {
        self.is_error(raised, ErrorKind::TypeError)
            && !self.has_special(value, Special::Iter)
            && !self.has_special(value, Special::GetItem)
    }

    /// Returns a new tuple with the items of the iterable in a register.
    fn list_to_tuple(&self, register: u16) -> Result<Value, Raised> {
        let list = self.interpreter.local(register);
        let Some(object) = self.heap.get::<List>(list) else {
            return Err(self.unexpected(list, "list"));
        };
        self.heap.alloc_tuple(&object.items)
    }

    /// The called object in the messages about `*` and `**`.
    fn callee_name(&mut self, callee: Value) -> Result<String, Raised> {
        if self.heap.str(callee).is_some() {
            // The name of a class, in a class statement.
            return Ok("__build_class__()".to_owned());
        }
        if callee == Value::UNSET {
            return Err(Raised::unset());
        }
        if self.heap.get::<NativeFunction>(callee).is_some() {
            return Ok(format!("{}()", function::native_name(self, callee)?));
        }
        let name = self.name_attribute(callee, "__qualname__")?;
        let Some(name) = name else {
            let text = self.str(callee)?;
            let text = self.heap.str(text);
            return Ok(text.map_or("", |text| text.as_str()).to_owned());
        };
        let is_built_in_type = self.heap.get::<Type>(callee);
        if is_built_in_type.is_some_and(|class| is_built_in(class.id)) {
            return Ok(format!("{name}()"));
        }
        Ok(
            match self.name_attribute(callee, "__module__")?.as_deref() {
                None | Some("None" | "builtins") => format!("{name}()"),
                Some(module) => format!("{module}.{name}()"),
            },
        )
    }

    fn name_attribute(&mut self, value: Value, name: &str) -> Result<Option<String>, Raised> {
        let name = self.intern(name)?;
        let Some(value) = self.find_attr(value, name)? else {
            return Ok(None);
        };
        let text = self.str(value)?;
        let text = self.heap.str(text).map_or("", |text| text.as_str());
        Ok(Some(text.to_owned()))
    }
}

/// Unpacking.
impl Vm {
    /// `Unpack` for everything but an exact list or tuple of the right length.
    #[inline(never)]
    pub(super) fn unpack(&mut self, instruction: Instruction) -> Result<(), Raised> {
        let Instruction { a, b, c, .. } = instruction;
        let value = self.set_value(b)?;
        let expected = usize::from(c);
        if self.unpack_known(value, a, expected)? {
            return Ok(());
        }
        let iterator = self.iter_to_unpack(value)?;
        // The source can overlap any destination. Keep the iterator and all
        // earlier items until the length has been checked.
        self.with_registers(expected + 1, &[iterator], |vm, start| {
            for given in 0..expected {
                let Some(item) = vm.next_in_registers(iterator)?.into_option() else {
                    return Err(Raised::value_error(format!(
                        "not enough values to unpack (expected {expected}, got {given})"
                    )));
                };
                vm.interpreter.set_register(start + 1 + given, item);
            }
            if vm.next_in_registers(iterator)?.is_some() {
                return Err(Raised::value_error(format!(
                    "too many values to unpack (expected {expected})"
                )));
            }
            for (index, register) in (a..=u16::MAX).take(expected).enumerate() {
                let item = vm.interpreter.register(start + 1 + index);
                vm.interpreter.set_local(register, item);
            }
            Ok(())
        })
    }

    /// Unpacks an exact list or tuple. Returns `false` if it is neither, or if it does not
    /// have as many items as there are targets.
    fn unpack_known(&mut self, value: Value, first: u16, expected: usize) -> Result<bool, Raised> {
        let start = self.interpreter.base() + usize::from(first);
        if self.step_limit.is_some() {
            if list::exact_items(self, value).is_none_or(|items| items.len() != expected) {
                return Ok(false);
            }
            self.charge_items(expected)?;
        }
        let items = match self.heap.get_exact::<List>(value) {
            Some(list) => Some(list.items.as_slice()),
            None => self.heap.tuple_exact(value),
        };
        let targets = self.interpreter.stack.get_mut(start..start + expected);
        match (items, targets) {
            (Some(items), Some(targets)) if items.len() == expected => {
                targets.copy_from_slice(items);
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    fn iter_to_unpack(&mut self, value: Value) -> Result<Value, Raised> {
        self.iter_in_registers(value).map_err(|raised| {
            let name = self.type_name(value);
            self.describe_not_iterable(raised, value, || {
                format!("cannot unpack non-iterable {name} object")
            })
        })
    }

    /// `UnpackRest`
    fn unpack_rest(&mut self, instruction: Instruction) -> Result<(), Raised> {
        let Instruction { a, b, c, .. } = instruction;
        let value = self.set_value(b)?;
        let [after, before] = c.to_le_bytes().map(usize::from);
        let list = list::try_new(self, Vec::new())?;
        // This keeps the list while the items come.
        self.with_roots(&[list], |vm| {
            if list::exact_items(vm, value).is_some() {
                return list::extend(vm, list, value);
            }
            let iterator = vm.iter_to_unpack(value)?;
            vm.with_roots(&[iterator], |vm| {
                // Like CPython, this first gets the items before the star. Only the list asks
                // for a length, and only the iterator for its own.
                for given in 0..before {
                    vm.check_stop()?;
                    let item = vm.next_in_registers(iterator)?.into_option();
                    let item = item.ok_or_else(|| too_few_to_unpack(before + after, given))?;
                    list::append(vm, list, item)?;
                }
                list::extend(vm, list, iterator)
            })
        })?;
        let items = &self.heap.get::<List>(list).ok_or_else(Raised::unset)?.items;
        let given = items.len();
        let expected = before + after;
        if given < expected {
            return Err(too_few_to_unpack(expected, given));
        }
        // Copy the outer items into their destination registers before
        // closing the gap. The starred list keeps its original allocation.
        let values = items
            .iter()
            .take(before)
            .copied()
            .chain([list])
            .chain(items.iter().skip(given - after).copied());
        for (register, value) in (a..=u16::MAX).zip(values) {
            self.interpreter.set_local(register, value);
        }
        let items = &mut self.object_mut::<List>(list)?.items;
        items.truncate(given - after);
        items.drain(..before);
        Ok(())
    }
}

/// The error for a list of targets with a star.
fn too_few_to_unpack(expected: usize, given: usize) -> Raised {
    Raised::value_error(format!(
        "not enough values to unpack (expected at least {expected}, got {given})"
    ))
}

/// Text.
impl Vm {
    /// `FormatValue`
    fn format_value(&mut self, instruction: Instruction) -> Result<Value, Raised> {
        let Instruction { b, c, .. } = instruction;
        let value = self.set_value(b)?;
        self.without_collection(|vm| {
            let value = match c & 3 {
                0 => value,
                1 => vm.str(value)?,
                2 => vm.repr(value)?,
                _ => vm.ascii(value)?,
            };
            if c & 4 != 0 {
                let spec = vm.set_value(b + 1)?;
                return vm.format(value, spec);
            }
            if is_built_in(vm.type_of(value)) {
                // The same as with an empty specification.
                return vm.str(value);
            }
            let spec = vm.heap.alloc_str("")?;
            vm.format(value, spec)
        })
    }

    /// `RaiseAssertion`
    fn assertion(&self, instruction: Instruction) -> Raised {
        let argument = if instruction.b == 1 {
            match self.set_value(instruction.a) {
                Ok(value) => Some(value),
                Err(error) => return error,
            }
        } else {
            None
        };
        self.structured_error(ErrorKind::AssertionError, argument.as_slice(), |_| {})
    }
}

/// Variables.
impl Vm {
    fn name_error(&self, name: Symbol) -> Raised {
        let name = self.symbol_name(name);
        self.lookup_error(name, None, &format!("name '{name}' is not defined"))
    }

    /// The linker complements the symbol for a module global. Keep the
    /// defining module on the code so a resumed frame needs no special setup.
    fn module_global(&mut self, instruction: Instruction) -> Result<(), Raised> {
        let frame = self.interpreter.frames.last().ok_or_else(Raised::unset)?;
        let module = frame.code().module;
        let namespace = self.globals_mapping(module);
        let name = Symbol(u32::try_from(!instruction.value()).map_err(|_| Raised::unset())?);
        let key = self.symbol_value(name)?;
        match instruction.op {
            Op::LoadNamespace => {
                let value = match dict::get(self, namespace, key)? {
                    Some(value) => value,
                    None if self.heap.get::<Dict>(module).is_some() => {
                        let builtins = self.frame_builtins().ok_or_else(Raised::unset)?;
                        self.find_name(builtins, key)
                            .map(|(_, value)| value)
                            .ok_or_else(|| self.missing_name(self.symbol_name(name)))?
                    }
                    None => match self.interpreter.built_ins.get(name) {
                        Some(value) if value != Value::UNSET => value,
                        _ if self.symbol_name(name) == "__name__" => {
                            self.heap.alloc_str_ascii("builtins")?
                        }
                        _ => return Err(self.missing_name(self.symbol_name(name))),
                    },
                };
                self.interpreter.set_local(instruction.a, value);
                Ok(())
            }
            Op::StoreNamespace => {
                let value = self.set_value(instruction.a)?;
                dict::insert(self, namespace, key, value).map(drop)
            }
            Op::DeleteNamespace => dict::remove(self, namespace, key)?
                .map(drop)
                .ok_or_else(|| self.name_error(name)),
            _ => Err(unknown_instruction()),
        }
    }

    /// `DeleteGlobal`. A built-in value of the same name comes back.
    fn delete_global(&mut self, instruction: Instruction) -> Result<(), Raised> {
        let slot = usize::try_from(instruction.value()).unwrap_or(usize::MAX);
        self.delete_slot(slot)
    }

    fn delete_slot(&mut self, slot: usize) -> Result<(), Raised> {
        let interpreter = &mut self.interpreter;
        let Some((name, built_in)) = interpreter.built_ins.entry(slot) else {
            return Err(Raised::unset());
        };
        match interpreter.is_own.get_mut(slot) {
            Some(is_own) if *is_own => *is_own = false,
            _ => return Err(self.name_error(name)),
        }
        if let Some(value) = interpreter.globals.get_mut(slot) {
            *value = built_in;
        }
        if built_in == Value::UNSET && self.symbol_name(name) == "__name__" {
            // This is the name of the module with the built-in functions. Hardly any
            // program looks at it, so it exists only from here on.
            let value = self.heap.alloc_str_ascii("builtins")?;
            self.interpreter.set_built_in(name, value)?;
        }
        Ok(())
    }

    /// Unsets the variable in a cell.
    fn delete_cell(&mut self, register: u16) -> Result<(), Raised> {
        let cell = self.interpreter.local(register);
        match self.heap.get_mut::<CellObject>(cell) {
            Some(cell) if cell.value != Value::UNSET => {
                cell.value = Value::UNSET;
                Ok(())
            }
            _ => Err(self.no_cell_value(register)),
        }
    }

    /// The error for a register that is no cell or a cell without a value.
    #[cold]
    #[inline(never)]
    pub(super) fn no_cell_value(&self, register: u16) -> Raised {
        let cell = self.interpreter.local(register);
        if self.heap.get::<CellObject>(cell).is_none() {
            return self.unexpected(cell, "cell");
        }
        let Some(code) = self.interpreter.frames.last().map(Frame::code) else {
            return Raised::unset();
        };
        if let Some(index) = register.checked_sub(code.first_free) {
            let name = code.free.get(usize::from(index));
            let name = name.map_or("", String::as_str);
            return self.lookup_error(
                name,
                None,
                &format!(
                    "cannot access free variable '{name}' where it is not associated with a \
                     value in enclosing scope"
                ),
            );
        }
        self.unbound_local(register)
    }

    /// A defining scope can be the main module, a registered module or
    /// the globals dictionary supplied to eval or exec.
    pub(super) fn globals_mapping(&self, module: Value) -> Value {
        self.heap
            .get::<Module>(module)
            .map_or(module, |object| object.namespace)
    }

    /// A class uses its first register. A dynamic module uses the caller's
    /// mapping. UNSET denotes the main module's indexed globals.
    fn namespace(&self) -> Result<(Value, bool), Raised> {
        let frame = self.interpreter.frames.last().ok_or_else(Raised::unset)?;
        if frame.code().scope == super::Scope::Module {
            let namespace = self
                .interpreter
                .local_mapping()
                .unwrap_or_else(|| self.globals_mapping(frame.code().module));
            return Ok((
                namespace,
                namespace == Value::UNSET || self.type_of(namespace) == TypeId::DICT,
            ));
        }
        let namespace = self.interpreter.local(0);
        if namespace == Value::UNSET {
            return Err(self.unexpected(namespace, "namespace"));
        }
        Ok((namespace, self.type_of(namespace) == TypeId::DICT))
    }

    /// `LoadNamespace`. Returns an unset value if the name is missing.
    fn load_namespace(&mut self, name: Symbol) -> Result<Value, Raised> {
        let (namespace, is_dict) = self.namespace()?;
        if namespace == Value::UNSET {
            return Ok(self.interpreter.global(name));
        }
        let key = self.symbol_value(name)?;
        if is_dict {
            let found = self.find_name(namespace, key);
            return Ok(found.map_or(Value::UNSET, |(_, value)| value));
        }
        match self.without_collection(|vm| vm.get_item(namespace, key)) {
            Err(raised) if self.is_error(&raised, ErrorKind::KeyError) => Ok(Value::UNSET),
            result => result,
        }
    }

    /// `StoreNamespace`
    fn store_namespace(&mut self, name: Symbol, register: u16) -> Result<(), Raised> {
        let (namespace, is_dict) = self.namespace()?;
        let value = self.set_value(register)?;
        if namespace == Value::UNSET {
            return self.interpreter.set_global(name, value);
        }
        let key = self.symbol_value(name)?;
        if self.symbol_name(name) == "__classcell__"
            && self.interpreter.running_namespace().is_some()
        {
            // `CPython` returns the cell from the class body. A mapping can lose it.
            self.interpreter.replace_class_cell(value);
        }
        self.without_collection(|vm| {
            if is_dict {
                return vm.insert(namespace, key, value).map(drop);
            }
            vm.set_item(namespace, key, value)
        })
    }

    /// `DeleteNamespace`
    fn delete_namespace(&mut self, name: Symbol) -> Result<(), Raised> {
        let (namespace, is_dict) = self.namespace()?;
        if namespace == Value::UNSET {
            let slot = self
                .interpreter
                .built_ins
                .position(name)
                .ok_or_else(|| self.name_error(name))?;
            return self.delete_slot(slot);
        }
        let key = self.symbol_value(name)?;
        if !is_dict {
            let deleted = self.without_collection(|vm| vm.delete_item(namespace, key));
            return deleted.map_err(|raised| {
                if self.is_error(&raised, ErrorKind::KeyError) {
                    return self.name_error(name);
                }
                raised
            });
        }
        let Some((index, _)) = self.find_name(namespace, key) else {
            return Err(self.name_error(name));
        };
        dict::remove_index::<Dict>(self, namespace, index)?;
        Ok(())
    }
}

/// Functions and classes.
impl Vm {
    fn make_function(&mut self, code: CodeId) -> Result<Value, Raised> {
        let module = self.interpreter.defining_module(code);
        let default_name = self
            .heap
            .get::<Module>(module)
            .map_or(self.interpreter.main_name, |owner| owner.name);
        let module_name = if module == Value::UNSET {
            let slot = self.interpreter.main_name_slot;
            if self.interpreter.is_own.get(slot) == Some(&true) {
                self.interpreter
                    .globals
                    .get(slot)
                    .copied()
                    .ok_or_else(Raised::unset)?
            } else {
                Value::NONE
            }
        } else {
            let name = self.intern("__name__")?;
            self.find_name(self.globals_mapping(module), self.symbol_value(name)?)
                .map_or(Value::NONE, |(_, value)| value)
        };
        let builtins = self.builtins_for(module)?;
        let function = self.heap.try_alloc(Function {
            code,
            defaults: Value::UNSET,
            keyword_defaults: Value::UNSET,
            closure: Box::default(),
            details: None,
        })?;
        if builtins != Value::UNSET || module_name != default_name {
            self.change_details(function, |details| {
                details.module_name = module_name;
                details.builtins = builtins;
            })?;
        }
        Ok(function)
    }

    /// Adds default values, annotations or cells to a function.
    fn complete_function(&mut self, instruction: Instruction) -> Result<(), Raised> {
        let Instruction { op, a, b, c } = instruction;
        let function = self.interpreter.local(a);
        self.expect::<Function>(function, "function")?;
        let part = self.interpreter.local(b);
        match op {
            Op::SetDefaults => {
                if self.heap.tuple(part).is_none() {
                    return Err(self.unexpected(part, "tuple"));
                }
                self.object_mut::<Function>(function)?.defaults = part;
                Ok(())
            }
            Op::SetKeywordDefaults => {
                self.expect::<Dict>(part, "dictionary")?;
                self.object_mut::<Function>(function)?.keyword_defaults = part;
                Ok(())
            }
            Op::SetAnnotations => {
                self.expect::<Dict>(part, "dictionary")?;
                self.change_details(function, |details| details.annotations = part)
            }
            Op::SetClosure => self.set_closure(function, b, c),
            _ => Err(unknown_instruction()),
        }
    }

    fn set_closure(&mut self, function: Value, first: u16, count: u16) -> Result<(), Raised> {
        let code = self.object::<Function>(function)?.code;
        let needed = self
            .interpreter
            .code(code)
            .map_or(0, |code| code.free.len());
        let cells = self.interpreter.row(first, count.into());
        let wrong = cells
            .iter()
            .find(|&&cell| self.heap.get::<CellObject>(cell).is_none());
        if let Some(&wrong) = wrong {
            return Err(self.unexpected(wrong, "cell"));
        }
        if cells.len() != needed {
            return Err(Raised::type_error(format!(
                "the program gives {count} cells to a function that needs {needed}"
            )));
        }
        let old = size_of_val(self.object::<Function>(function)?.closure.as_ref());
        self.interrupt().charge_memory(size_of_val(cells))?;
        let closure: Box<[Value]> = cells.into();
        self.heap.grew(size_of_val(closure.as_ref()));
        self.object_mut::<Function>(function)?.closure = closure;
        self.interrupt().release_memory(old);
        Ok(())
    }

    /// `MakeClass`
    fn make_class(&mut self, instruction: Instruction) -> Result<Value, Raised> {
        let Instruction { b, c, .. } = instruction;
        let &[body, name, bases] = self.set_values(b, 3)? else {
            return Err(Raised::unset());
        };
        if self.heap.str(name).is_none() {
            return Err(self.unexpected(name, "string"));
        }
        if self.tuple(bases).is_none() {
            return Err(self.unexpected(bases, "tuple"));
        }
        let keywords = if c == 0 {
            Value::UNSET
        } else {
            let keywords = self.interpreter.local(b + 3);
            self.expect::<Dict>(keywords, "dictionary")?;
            keywords
        };
        self.build_class(body, name, bases, keywords)
    }

    /// `CallSpread`. See [`Vm::begin_call`] about the result.
    #[inline(never)]
    pub(super) fn begin_spread(&mut self, instruction: Instruction) -> Result<Value, Raised> {
        let Instruction { a, b, c, .. } = instruction;
        let callee = self.set_value(b)?;
        let iterable = self.set_value(b + 1)?;
        if c == 0 {
            let arguments = self.spread_arguments(callee, iterable)?;
            return self.begin_spread_call(callee, arguments, Value::UNSET, a);
        }
        let raw_keywords = self.set_value(b + 2)?;
        if self.heap.get_exact::<Dict>(raw_keywords).is_some()
            && list::exact_items(self, iterable).is_some()
        {
            return self.finish_spread_with_dict(callee, iterable, raw_keywords, false, a);
        }
        self.begin_spread_slow(callee, iterable, raw_keywords, b, a)
    }

    /// Handles `CallSpread` when the mapping is not an exact dictionary or the positional
    /// iterable is not an exact list or tuple.
    #[cold]
    #[inline(never)]
    fn begin_spread_slow(
        &mut self,
        callee: Value,
        iterable: Value,
        raw_keywords: Value,
        b: u16,
        result: u16,
    ) -> Result<Value, Raised> {
        let is_exact_dict = self.heap.get_exact::<Dict>(raw_keywords).is_some();
        // When `raw_keywords` is an exact dict and `iterable` is custom, snapshot it before
        // converting `*` so `__iter__` cannot mutate the caller's dict seen by the call.
        // Non-dict mappings are validated and merged before `*` to match CPython's error order.
        let copy = if is_exact_dict {
            self.clone_exact_dict(raw_keywords)?
        } else {
            dict::try_new(self)?
        };
        self.with_roots(&[copy], |vm| {
            if !is_exact_dict {
                vm.add_keywords(copy, raw_keywords, b + 2)?;
            }
            let arguments = vm.spread_arguments(callee, iterable)?;
            vm.finish_spread_with_dict(callee, arguments, copy, true, result)
        })
    }

    fn spread_arguments(&mut self, callee: Value, iterable: Value) -> Result<Value, Raised> {
        if list::exact_items(self, iterable).is_some() {
            // The registers get the items before anything can change a list.
            return Ok(iterable);
        }
        match tuple::from_iterable(self, iterable, TypeId::TUPLE) {
            Ok(arguments) => Ok(arguments),
            // Finding the name can run code of the callee, so it must not happen for an error
            // that stays.
            Err(raised) if self.is_not_iterable(&raised, iterable) => {
                let function = self.callee_name(callee)?;
                let name = self.type_name(iterable);
                Err(Raised::type_error(format!(
                    "{function} argument after * must be an iterable, not {name}"
                )))
            }
            Err(raised) => Err(raised),
        }
    }

    fn finish_spread_with_dict(
        &mut self,
        callee: Value,
        arguments: Value,
        keywords: Value,
        is_owned: bool,
        result: u16,
    ) -> Result<Value, Raised> {
        let table = &self.object::<Dict>(keywords)?.table;
        if table.len() == 0 {
            return self.begin_spread_call(callee, arguments, Value::UNSET, result);
        }
        let mut all_exact_str = true;
        let mut all_str = true;
        table.for_each_live(|key, _| {
            if self.heap.str_exact(key).is_none() {
                all_exact_str = false;
                if self.heap.str(key).is_none() {
                    all_str = false;
                }
            }
        });
        if !all_str {
            return Err(self.wrong_keywords(callee)?);
        }
        if !is_owned && (!all_exact_str || !self.reads_keywords_immediately(callee)) {
            let snapshot = self.clone_exact_dict(keywords)?;
            return self.with_roots(&[snapshot], |vm| {
                vm.begin_spread_call(callee, arguments, snapshot, result)
            });
        }
        self.begin_spread_call(callee, arguments, keywords, result)
    }

    fn clone_exact_dict(&self, dict: Value) -> Result<Value, Raised> {
        let table = self
            .object::<Dict>(dict)?
            .table
            .copy_for_heap(self.interrupt())?;
        self.heap.try_alloc(Dict { table })
    }

    /// Whether calling `callee` reads exact-string keyword arguments before any Python code
    /// can run and mutate the caller's dictionary.
    fn reads_keywords_immediately(&self, callee: Value) -> bool {
        if self.heap.get_exact::<Function>(callee).is_some()
            || self.heap.get::<NativeFunction>(callee).is_some()
        {
            return true;
        }
        if let Some(method) = self.heap.get::<BoundMethod>(callee) {
            return self.heap.get_exact::<Function>(method.function).is_some()
                || self.heap.get::<NativeFunction>(method.function).is_some();
        }
        if let Some(class) = self.heap.get_exact::<Type>(callee) {
            let info = self.type_object(class.id);
            if info.flags.has_default_new() {
                return info.flags.has_default_init()
                    || self
                        .heap
                        .get_exact::<Function>(info.special(Special::Init))
                        .is_some();
            }
            return is_built_in(class.id)
                && (info.flags.has_default_init() || class.id == TypeId::TYPE);
        }
        false
    }

    /// The error for a call with a keyword that is no string. `CPython` finds it when it
    /// prepares the arguments of a function, and some calls fail before that.
    #[cold]
    #[inline(never)]
    fn wrong_keywords(&mut self, callee: Value) -> Result<Raised, Raised> {
        self.without_collection(|vm| vm.wrong_keywords_of(callee))
    }

    fn wrong_keywords_of(&mut self, callee: Value) -> Result<Raised, Raised> {
        let mut callee = callee;
        for _ in 0..self.recursion_limit() {
            let id = self.type_of(callee);
            if matches!(
                id,
                TypeId::TYPE
                    | TypeId::FUNCTION
                    | TypeId::HOST_FUNCTION
                    | TypeId::BUILT_IN_FUNCTION
                    | TypeId::METHOD_DESCRIPTOR
                    | TypeId::BOUND_METHOD
                    | TypeId::BUILT_IN_METHOD
                    | TypeId::METHOD_WRAPPER
                    | TypeId::STATIC_METHOD
            ) {
                break;
            }
            self.charge_step()?;
            let call = self.special_value_of(id, Special::Call)?;
            if call == Value::UNSET {
                return Ok(self.not_callable(callee));
            }
            if self.heap.get::<Type>(callee).is_some()
                && call == self.special_value_of(TypeId::TYPE, Special::Call)?
            {
                break;
            }
            callee = if self.takes_object(call) {
                call
            } else {
                self.bind(call, callee, id)?
            };
        }
        if let Some(class) = self.heap.get::<Type>(callee) {
            let id = class.id;
            let class = self.type_object(id);
            if class.flags.has_default_new() && class.flags.has_default_init() {
                return Ok(self.no_arguments(id));
            }
        }
        Ok(Raised::type_error("keywords must be strings"))
    }
}
