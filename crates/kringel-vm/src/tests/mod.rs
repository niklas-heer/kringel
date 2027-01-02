//! Tests of built-in code: functions, types and operations that work together.
//!
//! They use functions and classes that exist only here, because the compiler and the
//! main loop cannot create classes yet.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::panic_in_result_fn,
    reason = "clippy.toml allows this in test functions, but not in their helpers"
)]
#![allow(
    clippy::unnecessary_wraps,
    reason = "every built-in function has the same signature"
)]

mod attributes;
mod builtins;
mod caches;
mod call_frames;
mod calls;
mod class_attributes;
mod classes;
mod code;
mod exceptions;
mod memory;
mod modules;
mod native_steps;
mod protocols;
mod types_collections;
mod types_encodings;
mod types_numbers;
mod types_sequences;
mod types_tables;
mod types_text;
mod types_values;

use std::ops::ControlFlow;

use kringel_bytecode::{Function, Op};

use crate::error::Raised;
use crate::heap::{Instance, List, NativeFunction, NativeKind, TypeId};
use crate::interpreter::programs::{Output, abc, module, program, wide};
use crate::native::{Args, NativeSpec, Parameters};
use crate::types::{NameTable, NewClass};
use crate::value::Value;
use crate::vm::{Options, Vm};

/// Creates a function in Rust that lives forever, as built-in functions must.
macro_rules! native {
    ($name:expr, $parameters:expr, $code:expr) => {{
        static SPEC: crate::native::NativeSpec =
            crate::native::NativeSpec::new($name, $parameters, $code);
        &SPEC
    }};
}
use native;

const ANY: Parameters = Parameters::NONE.rest();

fn new_vm(collect_always: bool) -> (Vm, Output) {
    let output = Output::default();
    let vm = Vm::new(Options {
        output: Box::new(output.clone()),
        recursion_limit: 1000,
        collect_always,
    });
    (vm, output)
}

fn function(vm: &Vm, function: &'static NativeSpec) -> Value {
    let kind = NativeKind::Function;
    vm.heap.alloc(NativeFunction { function, kind })
}

/// A function that gets its object, like one that `def` creates in a class.
fn method(vm: &Vm, function: &'static NativeSpec) -> Value {
    let kind = NativeKind::Method(TypeId::OBJECT);
    let function = NativeFunction { function, kind };
    vm.heap.alloc_with_type(function, TypeId::METHOD_DESCRIPTOR)
}

/// Creates a class with one base.
fn class(vm: &mut Vm, name: &str, base: TypeId, attributes: &[(&str, Value)]) -> TypeId {
    let mut table = NameTable::new();
    for &(name, value) in attributes {
        table.set(vm.intern(name).unwrap(), value).unwrap();
    }
    let new = NewClass {
        name: name.to_owned(),
        bases: vec![base],
        mro: vm.type_object(base).mro.to_vec(),
        metaclass: TypeId::TYPE,
        attributes: table,
    };
    vm.add_class(new).unwrap()
}

fn instance(vm: &Vm, class: TypeId) -> Value {
    vm.alloc_as(Instance {}, class)
}

/// Creates a class with these methods, and one instance of it.
fn object(vm: &mut Vm, methods: &[(&str, Value)]) -> Value {
    let class = class(vm, "C", TypeId::OBJECT, methods);
    instance(vm, class)
}

fn int(number: i64) -> Value {
    Value::small_int(number).unwrap()
}

fn text(vm: &Vm, text: &str) -> Value {
    vm.heap.alloc_str(text).unwrap()
}

fn list(vm: &Vm, items: Vec<Value>) -> Value {
    let is_sorting = false;
    vm.heap.alloc(List { items, is_sorting })
}

/// Loads Python functions, and returns them in the same order.
fn python(vm: &mut Vm, functions: Vec<Function>) -> Vec<Value> {
    let names: Vec<String> = (0..functions.len())
        .map(|index| format!("f{index}"))
        .collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut main = Vec::new();
    for index in 0..i32::try_from(functions.len()).unwrap() {
        main.push(wide(Op::MakeFunction, 0, index.strict_add(1)));
        main.push(wide(Op::StoreGlobal, 0, index));
    }
    main.push(abc(Op::Return, 0, 0, 0));
    let mut all = vec![module(1, main)];
    all.extend(functions);
    vm.run(&program(&names, vec![], all)).unwrap();
    names
        .iter()
        .map(|name| {
            let name = vm.intern(name).unwrap();
            vm.interpreter.global(name)
        })
        .collect()
}

/// Shows a result like Python shows it at the prompt, or an error as `Type: message`.
fn show(vm: &mut Vm, result: Result<Value, Raised>) -> String {
    let text = result.and_then(|value| {
        if let Some(text) = vm.heap.str(value) {
            return Ok(format!("'{}'", text.as_str()));
        }
        let text = vm.str(value)?;
        Ok(vm.heap.str(text).unwrap().as_str().to_owned())
    });
    match text {
        Ok(text) => text,
        // Like vm.str above, show must leave the caller's other fixtures alive.
        Err(raised) => match vm.without_collection(|vm| vm.run_error(raised)) {
            error @ crate::error::RunError::Limit(_) => error.to_string(),
            crate::error::RunError::Stopped => "stopped".to_owned(),
            crate::error::RunError::Python(error) if error.message.is_empty() => error.type_name,
            crate::error::RunError::Python(error) => {
                format!("{}: {}", error.type_name, error.message)
            }
        },
    }
}

/// Checks that a call has cleaned up behind itself.
fn assert_at_rest(vm: &Vm) {
    assert!(vm.is_at_rest(), "something is left over");
}

/// A step for `fold` that counts the items.
#[allow(clippy::unnecessary_wraps, reason = "steps have this signature")]
fn count(_: &mut Vm, state: Value, _: Value) -> Result<ControlFlow<Value, Value>, Raised> {
    Ok(ControlFlow::Continue(int(state
        .as_small_int()
        .unwrap()
        .strict_add(1))))
}

/// Prints its arguments without anything in between.
fn log(vm: &mut Vm, text: &str) {
    vm.output().write_all(text.as_bytes()).unwrap();
}

/// Returns the first argument after `self`.
fn argument(vm: &Vm, args: Args) -> Value {
    args.rest(vm, 1).unwrap_or(Value::NONE)
}

// Test fixtures use an unlimited engine and expect these small allocations
// to succeed. Budget tests call the fallible methods directly.
impl Vm {
    pub fn alloc_as<T: crate::heap::HeapType>(&self, object: T, id: TypeId) -> Value {
        self.try_alloc_as(object, id).unwrap()
    }
    pub fn int(&self, n: impl TryInto<i64> + Into<num_bigint::BigInt> + Copy) -> Value {
        self.try_int(n).unwrap()
    }
    pub fn big_int(&self, n: num_bigint::BigInt) -> Value {
        self.try_big_int(n).unwrap()
    }
    pub fn type_value(&self, id: TypeId) -> Value {
        self.try_type_value(id).unwrap()
    }
    pub fn bound_method(&self, f: Value, receiver: Value) -> Value {
        self.try_bound_method(f, receiver).unwrap()
    }
}
impl crate::heap::Heap {
    pub fn alloc<T: crate::heap::HeapType>(&self, object: T) -> Value {
        self.try_alloc(object).unwrap()
    }
    pub fn alloc_with_type<T: crate::heap::HeapType>(&self, object: T, id: TypeId) -> Value {
        self.try_alloc_with_type(object, id).unwrap()
    }
    pub fn alloc_subclass<T: crate::heap::HeapType>(
        &self,
        object: T,
        id: TypeId,
        shape: crate::types::shape::ShapeId,
    ) -> Value {
        self.try_alloc_subclass(object, id, shape).unwrap()
    }
    pub fn alloc_iterator(&self, state: crate::heap::IteratorState) -> Value {
        self.try_alloc_iterator(state).unwrap()
    }
}

pub fn new_dict(vm: &Vm) -> Value {
    crate::types::dict::try_new(vm).unwrap()
}

pub fn new_list(vm: &Vm, items: Vec<Value>) -> Value {
    crate::types::list::try_new(vm, items).unwrap()
}

pub fn new_slice(vm: &Vm, start: Value, end: Value, stride: Value) -> Value {
    crate::types::slice::try_new(vm, start, end, stride).unwrap()
}

pub fn new_set(vm: &Vm) -> Value {
    crate::types::set::try_new(vm).unwrap()
}
