//! Operations that a pattern cannot express through ordinary Python lookups.

use kringel_bytecode::Op;

use crate::builtins;
use crate::error::Raised;
use crate::heap::{Instance, Type, TypeId};
use crate::types::{Special, TypeFlags, dict};
use crate::value::Value;
use crate::vm::Vm;

impl Vm {
    pub(super) fn matches_kind(&self, op: Op, subject: Value) -> Value {
        let flag = if op == Op::MatchSequence {
            TypeFlags::MATCH_SEQUENCE
        } else {
            TypeFlags::MATCH_MAPPING
        };
        Value::bool(self.type_object(self.type_of(subject)).flags.contains(flag))
    }

    pub(super) fn match_keys(&mut self, subject: Value, keys: Value) -> Result<Value, Raised> {
        let keys = self
            .heap
            .tuple_exact(keys)
            .ok_or_else(|| Raised::type_error("mapping pattern keys must be a tuple"))?;
        if keys.is_empty() {
            return self.heap.alloc_tuple(&[]);
        }
        let keys = keys.to_vec();
        // Keep the bound method, marker and earlier results alive across callbacks.
        self.without_collection(|vm| {
            let get = vm.get_attr_str(subject, "get")?;
            let missing = vm.heap.try_alloc(Instance {})?;
            let seen = dict::try_new(vm)?;
            let mut values = Vec::with_capacity(keys.len());
            for key in keys {
                vm.check_stop()?;
                vm.charge_step()?;
                if dict::get(vm, seen, key)?.is_some() {
                    let repr = vm.repr(key)?;
                    let text = vm.heap.str(repr).map_or("", |s| s.as_str());
                    return Err(Raised::value_error(format!(
                        "mapping pattern checks duplicate key ({text})"
                    )));
                }
                dict::insert(vm, seen, key, Value::NONE)?;
                let value = vm.call(get, &[key, missing])?;
                if value == missing {
                    return Ok(Value::NONE);
                }
                values.push(value);
            }
            vm.heap.alloc_tuple(&values)
        })
    }

    pub(super) fn match_class(
        &mut self,
        subject: Value,
        class: Value,
        names: Value,
        count: usize,
    ) -> Result<Value, Raised> {
        let id = self
            .heap
            .get::<Type>(class)
            .ok_or_else(|| Raised::type_error("called match pattern must be a class"))?
            .id;
        let keywords = self
            .heap
            .tuple_exact(names)
            .ok_or_else(|| Raised::type_error("class pattern keywords must be a tuple"))?;
        if keywords
            .iter()
            .any(|&name| self.heap.str_exact(name).is_none())
        {
            return Err(Raised::type_error("class pattern keywords must be strings"));
        }
        let keywords = keywords.to_vec();
        if !builtins::belongs_to(self, subject, class, Special::InstanceCheck)? {
            return Ok(Value::NONE);
        }

        // Neither the descriptor results nor a computed __match_args__ need be
        // reachable from the subject after the next attribute lookup.
        self.without_collection(|vm| {
            let mut values = Vec::with_capacity(count.saturating_add(keywords.len()));
            let mut attributes = Vec::new();
            if count > 0 {
                let name = vm.intern("__match_args__")?;
                let args = vm.find_attr(class, name)?;
                let positional = match args {
                    Some(tuple) => vm.heap.tuple_exact(tuple).ok_or_else(|| {
                        let class = vm.class_name(id);
                        let actual = vm.type_name(tuple);
                        Raised::type_error(format!(
                            "{class}.__match_args__ must be a tuple (got {actual})"
                        ))
                    })?,
                    None => &[],
                };
                let match_self = args.is_none()
                    && matches!(
                        vm.type_object(id).layout,
                        TypeId::BOOL
                            | TypeId::BYTES
                            | TypeId::DICT
                            | TypeId::FLOAT
                            | TypeId::FROZEN_SET
                            | TypeId::INT
                            | TypeId::LIST
                            | TypeId::SET
                            | TypeId::STR
                            | TypeId::TUPLE
                    );
                let limit = if match_self { 1 } else { positional.len() };
                if count > limit {
                    let class = vm.class_name(id);
                    let plural = if limit == 1 { "" } else { "s" };
                    return Err(Raised::type_error(format!(
                        "{class}() accepts {limit} positional sub-pattern{plural} ({count} given)"
                    )));
                }
                if match_self {
                    values.push(subject);
                } else {
                    attributes.extend(positional.iter().take(count).copied());
                }
            }
            let seen = dict::try_new(vm)?;
            for name in attributes.into_iter().chain(keywords) {
                vm.check_stop()?;
                vm.charge_step()?;
                if vm.heap.str_exact(name).is_none() {
                    let actual = vm.type_name(name);
                    return Err(Raised::type_error(format!(
                        "__match_args__ elements must be strings (got {actual})"
                    )));
                }
                if dict::insert(vm, seen, name, Value::NONE)?.is_some() {
                    let repr = vm.repr(name)?;
                    let class = vm.class_name(id);
                    let text = vm.heap.str(repr).map_or("", |s| s.as_str());
                    return Err(Raised::type_error(format!(
                        "{class}() got multiple sub-patterns for attribute {text}"
                    )));
                }
                let Some(value) = vm.find_attr_value(subject, name)? else {
                    return Ok(Value::NONE);
                };
                values.push(value);
            }
            vm.heap.alloc_tuple(&values)
        })
    }
}
