//! Nested Python execution uses the current host entry, stack and budgets.

use super::{Scope, load::StartError};
use crate::error::{ErrorKind, Raised};
use crate::heap::{CellObject, CodeObject, Dict, Function, Generator};
use crate::types::{Special, dict};
use crate::value::Value;
use crate::vm::Vm;

impl Vm {
    pub(crate) fn dynamic_builtin(&mut self, name: &str) -> Result<Option<Value>, Raised> {
        let Some(spec) = crate::builtins::DYNAMIC
            .iter()
            .find(|spec| spec.name == name)
        else {
            return Ok(None);
        };
        let symbol = self.intern(name)?;
        if let Some(value) = self.interpreter.built_ins.get(symbol)
            && value != Value::UNSET
        {
            return Ok(Some(value));
        }
        self.add_function(spec)?;
        Ok(self.interpreter.built_ins.get(symbol))
    }

    pub(crate) fn execute_dynamic(
        &mut self,
        owner: Value,
        globals: Value,
        locals: Value,
    ) -> Result<Value, Raised> {
        self.with_stack(|vm| {
            let depth = vm.interpreter.depth();
            if depth >= vm.recursion_limit() {
                return Err(Raised::recursion_error());
            }
            let program = vm.object::<CodeObject>(owner)?.program.clone();
            let body = vm
                .load_into(globals, &program, true)
                .map_err(|error| match error {
                    StartError::Limit(limit) => vm.exhaust(limit),
                    StartError::Raised(error) => error,
                })?;
            vm.heap
                .get_mut::<CodeObject>(owner)
                .ok_or_else(Raised::unset)?
                .transfer_identity_charge(&mut vm.interpreter.memory);
            drop(program);
            let builtins = vm.builtins_for(globals)?;
            let stack = &mut vm.interpreter;
            stack.memory.reserve(&mut stack.mappings, 1)?;
            stack.push_module(body)?;
            stack.push_mappings(locals, builtins);
            let result = vm.execute();
            vm.abandon_to(depth);
            result
        })
    }

    pub(crate) fn dynamic_scope(
        &mut self,
        globals: Option<Value>,
        locals: Option<Value>,
    ) -> Result<(Value, Value), Raised> {
        let explicit = globals.filter(|&value| value != Value::NONE);
        let module = if let Some(dict) = explicit {
            if self.heap.get::<Dict>(dict).is_none() {
                return Err(Raised::type_error("globals must be a dict"));
            }
            dict
        } else {
            self.interpreter
                .frames
                .last()
                .map_or(Value::UNSET, |frame| frame.code().module)
        };
        let namespace = match locals.filter(|&value| value != Value::NONE) {
            Some(mapping) if self.has_special(mapping, Special::GetItem) => mapping,
            Some(_) => return Err(Raised::type_error("locals must be a mapping")),
            None if explicit.is_some() => module,
            None => self.caller_locals(module)?,
        };
        if explicit.is_some() {
            self.provide_builtins(module)?;
        }
        Ok((module, namespace))
    }

    fn caller_locals(&mut self, module: Value) -> Result<Value, Raised> {
        if let Some(namespace) = self.interpreter.running_namespace() {
            return Ok(namespace);
        }
        let existing = self.interpreter.local_mapping();
        let Some(frame) = self.interpreter.frames.last() else {
            return Ok(self.globals_mapping(module));
        };
        if frame.code().scope == Scope::Module {
            return Ok(existing.unwrap_or_else(|| self.globals_mapping(module)));
        }
        let namespace = if let Some(existing) = existing {
            existing
        } else {
            let table = dict::try_new(self)?;
            self.interpreter.set_local_mapping(table)?;
            table
        };
        // CPython 3.12 refreshes fast locals before each implicit lookup.
        // Names created solely by exec stay in the mapping between calls.
        let frame = self.interpreter.frames.last().ok_or_else(Raised::unset)?;
        let count = frame
            .code()
            .locals
            .len()
            .saturating_add(frame.code().free.len());
        self.charge_items(count)?;
        for index in 0..count {
            let frame = self.interpreter.frames.last().ok_or_else(Raised::unset)?;
            let code = frame.code();
            let (name, slot) = if let Some(name) = code.locals.get(index) {
                (name, index)
            } else {
                let free = index.saturating_sub(code.locals.len());
                let name = code.free.get(free).ok_or_else(Raised::unset)?;
                (name, usize::from(code.first_free).saturating_add(free))
            };
            if name.starts_with('.') {
                continue;
            }
            let key = self.heap.alloc_str(name)?;
            let raw = self.interpreter.register(frame.base.saturating_add(slot));
            let value = self
                .heap
                .get::<CellObject>(raw)
                .map_or(raw, |cell| cell.value);
            if value == Value::UNSET {
                dict::remove(self, namespace, key)?;
            } else {
                dict::insert(self, namespace, key, value)?;
            }
        }
        Ok(namespace)
    }

    /// A generator already keeps its function alive across yields.
    pub(super) fn frame_builtins(&self) -> Option<Value> {
        let stack = &self.interpreter;
        let builtins = if stack.frames.last()?.kind.is_generator() {
            let generator = self.heap.get::<Generator>(*stack.running.last()?)?;
            self.heap.get::<Function>(generator.function)?.builtins()
        } else {
            stack.frame_mappings()?.builtins
        };
        (builtins != Value::UNSET).then_some(builtins)
    }

    /// Capture the mapping itself. Later changes to its entries remain visible.
    pub(super) fn builtins_for(&mut self, globals: Value) -> Result<Value, Raised> {
        if self.heap.get::<Dict>(globals).is_none() {
            return Ok(Value::UNSET);
        }
        let name = self.intern("__builtins__")?;
        let key = self.symbol_value(name)?;
        if let Some((_, value)) = self.find_name(globals, key) {
            return Ok(self.globals_mapping(value));
        }
        // Code can delete `__builtins__` before defining a nested function.
        Ok(self.frame_builtins().unwrap_or(Value::UNSET))
    }

    fn provide_builtins(&mut self, globals: Value) -> Result<(), Raised> {
        let name = self.intern("__builtins__")?;
        let key = self.symbol_value(name)?;
        if self.find_name(globals, key).is_some() {
            return Ok(());
        }
        if let Some(builtins) = self.frame_builtins() {
            return dict::insert(self, globals, key, builtins).map(drop);
        }
        if self.interpreter.builtins_dict == Value::UNSET {
            for spec in crate::builtins::DYNAMIC {
                self.dynamic_builtin(spec.name)?;
            }
            let table = dict::try_new(self)?;
            let count = self.interpreter.globals.len();
            self.charge_items(count)?;
            for slot in 0..count {
                if let Some((symbol, value)) = self.interpreter.built_ins.entry(slot)
                    && value != Value::UNSET
                {
                    dict::insert(self, table, self.symbol_value(symbol)?, value)?;
                }
            }
            self.charge_items(ErrorKind::ALL.len())?;
            for &kind in ErrorKind::ALL {
                let name = self.heap.alloc_str(kind.class_name())?;
                let value = self.try_type_value(kind.type_id())?;
                dict::insert(self, table, name, value)?;
            }
            let name = self.intern("__name__")?;
            let value = self.heap.alloc_str_ascii("builtins")?;
            dict::insert(self, table, self.symbol_value(name)?, value)?;
            self.interpreter.builtins_dict = table;
        }
        dict::insert(self, globals, key, self.interpreter.builtins_dict)?;
        Ok(())
    }
}
