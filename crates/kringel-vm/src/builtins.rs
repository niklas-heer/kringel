//! The built-in functions.

use std::{io, mem};

use crate::error::{ErrorKind, Raised};
use crate::heap::{Bytes, Dict, IteratorState, List, Set, Str, Type, TypeId};
use crate::native::{Args, NativeSpec, Parameters};
use crate::types::{Special, list};
use crate::value::Value;
use crate::vm::Vm;

/// `heap/objects.rs` knows a [`NativeSpec`] by this name.
pub use crate::native::NativeSpec as BuiltInFunction;

pub static BUILT_INS: [NativeSpec; 9] = [
    NativeSpec::new("print", Parameters::NONE.rest(), print),
    NativeSpec::new("len", OBJECT, len),
    NativeSpec::new(
        "iter",
        Parameters::positional(&["object", "sentinel"]).optional(1),
        iter,
    ),
    NativeSpec::new(
        "next",
        Parameters::positional(&["iterator", "default"]).optional(1),
        next,
    ),
    NativeSpec::new("repr", OBJECT, |vm, args| vm.repr(args.required(vm, 0))),
    NativeSpec::new("hash", OBJECT, |vm, args| {
        let hash = vm.hash(args.required(vm, 0))?;
        Ok(vm.int(hash))
    }),
    NativeSpec::new(
        "sorted",
        Parameters::positional(&["iterable"]).keyword_only(&["key", "reverse"]),
        |vm, args| {
            let items = vm.list_from(args.required(vm, 0))?;
            let key = args.get(vm, 1).filter(|&key| key != Value::NONE);
            // `CPython` reads the iterable first.
            let reverse = match args.get(vm, 2) {
                Some(reverse) => vm.truth(reverse)?,
                None => false,
            };
            let items = mem::take(list::items_mut(vm, items)?);
            let items = vm.sort(items, key, reverse)?;
            Ok(list::new(vm, items))
        },
    ),
    NativeSpec::new(
        "isinstance",
        Parameters::positional(&["object", "class_or_tuple"]),
        |vm, args| {
            let (object, class) = (args.required(vm, 0), args.required(vm, 1));
            is_instance(vm, object, class).map(Value::bool)
        },
    ),
    NativeSpec::new("callable", OBJECT, |vm, args| {
        Ok(Value::bool(is_callable(vm, args.required(vm, 0))))
    }),
];

const OBJECT: Parameters = Parameters::positional(&["object"]);

impl Vm {
    /// Gives programs the built-in functions and constants. `types/mod.rs` does the same
    /// for the types.
    pub fn set_up_built_ins(&mut self) -> Result<(), Raised> {
        for spec in &BUILT_INS {
            self.add_function(spec)?;
        }
        for (name, value) in [
            ("NotImplemented", Value::NOT_IMPLEMENTED),
            ("Ellipsis", Value::ELLIPSIS),
        ] {
            let name = self.intern(name);
            self.interpreter.set_built_in(name, value)?;
        }
        Ok(())
    }
}

/// `len(object)`. Exact built-in containers skip `without_collection` and `sret`.
fn len(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let value = args.required(vm, 0);
    let fast = match vm.type_of(value) {
        TypeId::LIST => vm
            .heap
            .get_exact::<List>(value)
            .map(|list| list.items.len()),
        TypeId::STR => vm.heap.str_exact(value).map(Str::char_len),
        TypeId::TUPLE => vm.heap.tuple_exact(value).map(<[Value]>::len),
        TypeId::DICT => vm
            .heap
            .get_exact::<Dict>(value)
            .map(|dict| dict.table.len()),
        TypeId::SET | TypeId::FROZEN_SET => vm.heap.get::<Set>(value).map(|set| set.table.len()),
        TypeId::BYTES => vm
            .heap
            .get_exact::<Bytes>(value)
            .map(|bytes| bytes.data.len()),
        _ => None,
    };
    if let Some(length) = fast {
        return Ok(vm.int(length));
    }
    len_slow(vm, value)
}

#[inline(never)]
fn len_slow(vm: &mut Vm, value: Value) -> Result<Value, Raised> {
    let length = vm.len(value)?;
    Ok(vm.int(length))
}

fn print(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let mut line = String::new();
    for index in 0..args.rest_len() {
        if index > 0 {
            line.push(' ');
        }
        let value = args.rest(vm, index).unwrap_or(Value::NONE);
        if !is_simple(vm.type_of(value)) {
            // Its `__str__` can print too.
            write(vm, &line)?;
            line.clear();
        }
        match vm.str(value) {
            Ok(text) => line.push_str(vm.heap.str(text).map_or("", |text| text.as_str())),
            Err(raised) => {
                // CPython has already written the arguments before this one.
                write(vm, &line)?;
                return Err(raised);
            }
        }
    }
    line.push('\n');
    write(vm, &line)?;
    Ok(Value::NONE)
}

/// Whether `str` runs no other code for an object with exactly this type.
const fn is_simple(id: TypeId) -> bool {
    matches!(
        id,
        TypeId::NONE | TypeId::BOOL | TypeId::INT | TypeId::FLOAT | TypeId::STR
    )
}

fn write(vm: &mut Vm, text: &str) -> Result<(), Raised> {
    if text.is_empty() {
        return Ok(());
    }
    let result = vm.output().write_all(text.as_bytes());
    result.map_err(|error| write_error(&error))
}

/// Describes a failed write like `CPython`.
#[cold]
fn write_error(error: &io::Error) -> Raised {
    let kind = if error.kind() == io::ErrorKind::BrokenPipe {
        ErrorKind::BrokenPipeError
    } else {
        ErrorKind::OSError
    };
    let mut message = error.to_string();
    if let Some(code) = error.raw_os_error() {
        // Rust puts the number at the end, and under Miri it does so twice.
        let suffix = format!(" (os error {code})");
        let text = message.trim_end_matches(&suffix);
        message = format!("[Errno {code}] {text}");
    }
    Raised::new(kind, message)
}

/// `iter(object)`, or `iter(function, sentinel)`, which calls the function until it
/// returns the sentinel.
fn iter(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let object = args.required(vm, 0);
    let Some(sentinel) = args.get(vm, 1) else {
        return vm.iter(object);
    };
    if !is_callable(vm, object) {
        return Err(Raised::type_error("iter(v, w): v must be callable"));
    }
    let function = object;
    let state = IteratorState::Callable { function, sentinel };
    Ok(vm.heap.alloc_iterator(state))
}

fn next(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let item = vm.next(args.required(vm, 0))?;
    let item = item.or_else(|| args.get(vm, 1));
    item.ok_or_else(|| Raised::new(ErrorKind::StopIteration, ""))
}

/// Searches nested tuples from left to right, so a wrong entry after a match does not
/// matter.
fn is_instance(vm: &mut Vm, object: Value, class: Value) -> Result<bool, Raised> {
    if let Some(class) = vm.heap.get::<Type>(class) {
        return Ok(vm.is_instance(object, class.id));
    }
    if vm.tuple(class).is_none() {
        return Err(Raised::type_error(
            "isinstance() arg 2 must be a type, a tuple of types, or a union",
        ));
    }
    vm.with_stack(|vm| {
        let mut index = 0_usize;
        while let Some(&entry) = vm.tuple(class).and_then(|classes| classes.get(index)) {
            if is_instance(vm, object, entry)? {
                return Ok(true);
            }
            index = index.saturating_add(1);
        }
        Ok(false)
    })
}

fn is_callable(vm: &Vm, value: Value) -> bool {
    match vm.type_of(value) {
        TypeId::FUNCTION
        | TypeId::BUILT_IN_FUNCTION
        | TypeId::METHOD_DESCRIPTOR
        | TypeId::BOUND_METHOD
        | TypeId::STATIC_METHOD => true,
        _ => vm.special(value, Special::Call) != Value::UNSET,
    }
}
