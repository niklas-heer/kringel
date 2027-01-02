//! What programs cannot show about the built-in functions: requests to stop, writing, and
//! collections in the middle of a call.

use std::io::{self, Write};
use std::sync::{Arc, Mutex};

use super::*;
use crate::error::ErrorKind;
use crate::native::Keywords;
use crate::types::dict;

/// Calls a built-in function by its name.
fn call(vm: &mut Vm, name: &str, arguments: &[Value]) -> Result<Value, Raised> {
    let function = built_in(vm, name);
    vm.call(function, arguments)
}

fn built_in(vm: &mut Vm, name: &str) -> Value {
    let name = vm.intern(name).unwrap();
    let function = vm.interpreter.global(name);
    assert_ne!(function, Value::UNSET);
    function
}

fn set_global(vm: &mut Vm, name: &str, value: Value) {
    let name = vm.intern(name).unwrap();
    vm.interpreter.set_global(name, value).unwrap();
}

/// An iterator that returns `item` forever. The request to stop comes with the third one.
fn endless(vm: &mut Vm, item: Value) -> Value {
    set_global(vm, "item", item);
    set_global(vm, "calls", int(0));
    let step = native!("step", ANY, |vm, _| {
        let name = vm.intern("calls").unwrap();
        let calls = vm.interpreter.global(name).as_small_int().unwrap();
        assert!(calls < 1000, "nothing looks at the request");
        if calls == 2 {
            vm.interrupt().request_stop();
        }
        vm.interpreter
            .set_global(name, int(calls.strict_add(1)))
            .unwrap();
        let item = vm.intern("item").unwrap();
        Ok(vm.interpreter.global(item))
    });
    let step = function(vm, step);
    // No item is equal to this one.
    let sentinel = list(vm, vec![]);
    call(vm, "iter", &[step, sentinel]).unwrap()
}

#[test]
fn a_request_to_stop_ends_functions_that_read_endless_items() {
    let (mut vm, _) = new_vm(false);
    for (name, item) in [
        ("sum", 1),
        ("max", 1),
        ("min", 1),
        ("all", 1),
        ("any", 0),
        ("sorted", 1),
    ] {
        let items = endless(&mut vm, int(item));
        let result = call(&mut vm, name, &[items]);
        assert_eq!(result, Err(Raised::Stopped), "{name}");
        assert_at_rest(&vm);
        assert!(vm.take_stop_request());
    }
}

/// No item passes the filter, so one call of `next` would run forever.
#[test]
fn a_request_to_stop_ends_a_filter() {
    let (mut vm, _) = new_vm(false);
    let is_true = built_in(&mut vm, "bool");
    let length = built_in(&mut vm, "len");
    let empty = text(&vm, "");
    for test in [Value::NONE, is_true, length] {
        let items = endless(&mut vm, empty);
        let filter = call(&mut vm, "filter", &[test, items]).unwrap();
        assert_eq!(call(&mut vm, "next", &[filter]), Err(Raised::Stopped));
        assert_at_rest(&vm);
        assert!(vm.take_stop_request());
    }
}

/// An object that is its own base is a class without an end.
#[test]
fn a_request_to_stop_ends_the_search_in_bases() {
    let (mut vm, _) = new_vm(false);
    let read = native!("read", ANY, |vm, args| {
        vm.interrupt().request_stop();
        let itself = args.rest(vm, 0).unwrap();
        vm.heap.alloc_tuple(&[itself])
    });
    let read = function(&vm, read);
    let bases = call(&mut vm, "property", &[read]).unwrap();
    let endless = object(&mut vm, &[("__bases__", bases)]);
    let other = object(&mut vm, &[("__bases__", bases)]);
    let result = call(&mut vm, "issubclass", &[endless, other]);
    assert_eq!(result, Err(Raised::Stopped));
    assert_at_rest(&vm);
}

#[test]
fn deep_tuples_of_classes_raise_an_error() {
    // Miri is slow, and there the engine allows only a few nested calls.
    const DEPTH: usize = if cfg!(miri) { 100 } else { 100_000 };
    let (mut vm, _) = new_vm(false);
    let mut classes = vm.heap.alloc_tuple(&[]).unwrap();
    for _ in 0..DEPTH {
        classes = vm.heap.alloc_tuple(&[classes]).unwrap();
    }
    let number = vm.type_value(TypeId::INT);
    for (name, value, place) in [
        ("isinstance", int(1), "__instancecheck__"),
        ("issubclass", number, "__subclasscheck__"),
    ] {
        let result = call(&mut vm, name, &[value, classes]);
        let expected = format!("RecursionError: maximum recursion depth exceeded in {place}");
        assert_eq!(show(&mut vm, result), expected);
        assert_at_rest(&vm);
    }
}

/// Remembers each call.
#[derive(Clone, Default)]
struct Calls(Arc<Mutex<Vec<String>>>);

impl Calls {
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.0.lock().unwrap())
    }
}

impl Write for Calls {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let text = match bytes.len() {
            0..100 => String::from_utf8_lossy(bytes).into_owned(),
            length => format!("{length} bytes"),
        };
        self.0.lock().unwrap().push(text);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.lock().unwrap().push("flush".to_owned());
        Ok(())
    }
}

/// Fails to write or to flush.
struct Broken {
    can_write: bool,
}

impl Write for Broken {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.can_write {
            return Ok(bytes.len());
        }
        Err(io::ErrorKind::BrokenPipe.into())
    }

    fn flush(&mut self) -> io::Result<()> {
        Err(io::Error::other("no space"))
    }
}

fn vm_with_output(output: impl Write + Send + 'static) -> Vm {
    Vm::new(Options {
        output: Box::new(output),
        recursion_limit: 1000,
        collect_always: false,
    })
}

fn print(vm: &mut Vm, arguments: &[Value], options: &[(&str, Value)]) -> Result<Value, Raised> {
    let keywords = dict::new(vm);
    for &(name, value) in options {
        let name = text(vm, name);
        vm.add_keyword(keywords, name, value).unwrap();
    }
    let function = built_in(vm, "print");
    vm.call_keywords(function, arguments, keywords)
}

#[test]
fn print_writes_a_line_at_once_and_flushes_on_request() {
    let calls = Calls::default();
    let mut vm = vm_with_output(calls.clone());
    let word = text(&vm, "a");
    print(&mut vm, &[int(1), word], &[]).unwrap();
    assert_eq!(calls.take(), ["1 a\n"]);
    print(&mut vm, &[int(1), word], &[("flush", Value::TRUE)]).unwrap();
    assert_eq!(calls.take(), ["1 a\n", "flush"]);
    let empty = text(&vm, "");
    print(&mut vm, &[], &[("end", empty)]).unwrap();
    assert_eq!(calls.take(), [""; 0]);
    print(&mut vm, &[], &[("end", empty), ("flush", int(1))]).unwrap();
    assert_eq!(calls.take(), ["flush"]);
}

/// Otherwise a line would need as much memory as all its values together.
#[test]
fn print_writes_long_lines_in_parts() {
    let calls = Calls::default();
    let mut vm = vm_with_output(calls.clone());
    let long = text(&vm, &"x".repeat(70_000));
    print(&mut vm, &[long, long, int(1)], &[]).unwrap();
    assert_eq!(calls.take(), ["70001 bytes", "70001 bytes", "1\n"]);
}

#[test]
fn print_reports_a_failed_write_and_a_failed_flush() {
    let mut vm = vm_with_output(Broken { can_write: false });
    let error = print(&mut vm, &[int(1)], &[]).unwrap_err();
    assert!(vm.is_error(&error, ErrorKind::BrokenPipeError));
    let mut vm = vm_with_output(Broken { can_write: true });
    print(&mut vm, &[int(1)], &[]).unwrap();
    let result = print(&mut vm, &[int(1)], &[("flush", Value::TRUE)]);
    assert_eq!(show(&mut vm, result), "OSError: no space");
    assert_at_rest(&vm);
}

/// The functions here return new objects that only the engine knows.
#[test]
fn new_objects_survive_a_collection_at_every_place() {
    let (mut vm, _) = new_vm(true);
    let double = native!("double", ANY, |vm, args| {
        let value = args.rest(vm, 0).unwrap();
        let name = vm.intern("__add__").unwrap();
        let add = vm.get_attr(value, name)?;
        vm.call(add, &[value])
    });
    let double = function(&vm, double);
    set_global(&mut vm, "double", double);
    let words = ["a", "b", ""].map(|word| text(&vm, word));
    let words = list(&vm, words.to_vec());
    set_global(&mut vm, "words", words);
    let results = [
        ("map", vec![double, words], "['aa', 'bb', '']"),
        ("filter", vec![double, words], "['a', 'b']"),
        ("enumerate", vec![words], "[(0, 'a'), (1, 'b'), (2, '')]"),
        (
            "zip",
            vec![words, words],
            "[('a', 'a'), ('b', 'b'), ('', '')]",
        ),
        ("reversed", vec![words], "['', 'b', 'a']"),
    ];
    for (name, arguments, expected) in results {
        let iterator = call(&mut vm, name, &arguments).unwrap();
        let items = vm.with_roots(&[iterator], |vm| vm.list_from(iterator));
        assert_eq!(show(&mut vm, items), expected, "{name}");
        // `max` keeps an item and its key while the function runs for the next one.
        let iterator = call(&mut vm, name, &arguments).unwrap();
        let function = built_in(&mut vm, "max");
        let key = dict::new(&vm);
        let word = text(&vm, "key");
        vm.add_keyword(key, word, double).unwrap();
        let best = vm.with_roots(&[iterator, key], |vm| {
            vm.call_keywords(function, &[iterator], key)
        });
        let expected = match name {
            "map" => "'bb'",
            "enumerate" => "(2, '')",
            "zip" => "('b', 'b')",
            _ => "'b'",
        };
        assert_eq!(show(&mut vm, best), expected, "{name}");
        assert_at_rest(&vm);
    }
}

/// A `filter` that rejects item after item runs inside one step of the loop around it. The
/// objects of its function must not pile up until this step ends.
#[test]
fn a_long_step_of_an_iterator_does_not_collect_garbage() {
    // Miri is slow, and there this only looks for invalid memory use in each kind of loop.
    const COUNT: i64 = if cfg!(miri) { 3 } else { 100 };
    const LAST: i64 = COUNT - 1;
    let (mut vm, _) = new_vm(true);
    let is_last = native!("is_last", ANY, |vm, args| {
        list(vm, vec![]);
        list(vm, vec![]);
        let name = vm.intern("most").unwrap();
        let most = vm.interpreter.global(name).as_small_int().unwrap();
        let now = i64::try_from(vm.heap.live_objects()).unwrap();
        vm.interpreter.set_global(name, int(most.max(now))).unwrap();
        Ok(Value::bool(args.rest(vm, 0) == Some(int(LAST))))
    });
    let is_last = function(&vm, is_last);
    let no_set = call(&mut vm, "set", &[]).unwrap();
    let no_dict = dict::new(&vm);
    let no_list = list(&vm, vec![]);
    let nothing = text(&vm, "");
    let kept = [is_last, no_set, no_dict, no_list, nothing];
    for (receiver, name, expected) in [
        (None, "next", "99"),
        (None, "list", "[99]"),
        (None, "tuple", "(99,)"),
        (None, "sorted", "[99]"),
        (None, "set", "{99}"),
        (None, "frozenset", "frozenset({99})"),
        (None, "sum", "99"),
        (None, "max", "99"),
        (None, "min", "99"),
        (None, "any", "True"),
        (None, "all", "True"),
        (None, "bytes", "b'c'"),
        (
            None,
            "dict",
            "TypeError: cannot convert dictionary update sequence element #0 to a sequence",
        ),
        (Some(no_dict), "fromkeys", "{99: None}"),
        (Some(no_list), "extend", "None"),
        (Some(no_set), "union", "{99}"),
        (Some(no_set), "difference", "set()"),
        (Some(no_set), "intersection", "set()"),
        (Some(no_set), "symmetric_difference", "{99}"),
        (Some(no_set), "issubset", "True"),
        (Some(no_set), "issuperset", "False"),
        (Some(no_set), "isdisjoint", "True"),
        (
            Some(nothing),
            "join",
            "TypeError: sequence item 0: expected str instance, int found",
        ),
    ] {
        if cfg!(miri) && !["next", "list", "set"].contains(&name) {
            continue;
        }
        let wrappers = [None, Some("zip"), Some("map"), Some("enumerate")];
        for wrapper in wrappers.into_iter().take(if cfg!(miri) { 2 } else { 4 }) {
            let result = vm.with_roots(&kept, |vm| {
                let numbers = call(vm, "range", &[int(COUNT)])?;
                let mut items = call(vm, "filter", &[is_last, numbers])?;
                if let Some(wrapper) = wrapper {
                    let arguments = match wrapper {
                        "map" => vec![built_in(vm, "abs"), items],
                        _ => vec![items],
                    };
                    items = call(vm, wrapper, &arguments)?;
                }
                let function = match receiver {
                    Some(receiver) => {
                        let name = vm.intern(name).unwrap();
                        vm.get_attr(receiver, name)?
                    }
                    None => built_in(vm, name),
                };
                let before = i64::try_from(vm.heap.live_objects()).unwrap();
                // The first use of a type creates about 35 objects.
                let limit = before.strict_add(60);
                set_global(vm, "most", int(before));
                // Unlike `Vm::call`, this allows collections, like a call in a program.
                let result = vm.with_registers(2, &[function, items], |vm, position| {
                    vm.call_registers(position, 1, Keywords::None)
                });
                let most = vm.intern("most").unwrap();
                let most = vm.interpreter.global(most).as_small_int().unwrap();
                assert!(most < limit, "{name} {wrapper:?}: {before} to {most}");
                result
            });
            if wrapper.is_none() || wrapper == Some("map") {
                let expected = expected.replace("99", &LAST.to_string());
                assert_eq!(show(&mut vm, result), expected, "{name}");
            }
            assert_at_rest(&vm);
        }
    }
}

#[test]
fn custom_class_flag_tracks_overrides_and_instance_dict() {
    let (mut vm, _) = new_vm(false);
    let target_id = class(&mut vm, "Target", TypeId::OBJECT, &[]);
    let target = vm.type_value(target_id);
    let base_id = class(&mut vm, "Base", TypeId::OBJECT, &[]);
    let sub_id = class(&mut vm, "Sub", base_id, &[]);
    let inst = instance(&vm, sub_id);

    assert!(!vm.type_object(base_id).flags.has_custom_class());
    assert!(!vm.type_object(sub_id).flags.has_custom_class());
    assert_eq!(
        call(&mut vm, "isinstance", &[inst, target]),
        Ok(Value::FALSE)
    );

    // Even if `"__class__"` is stored directly in an instance's own attributes, `object.__class__`
    // is a data descriptor so `isinstance` ignores it and stays false.
    let class_sym = crate::types::Special::Class.symbol();
    vm.heap
        .set_attr(inst, &mut vm.shapes, class_sym, target)
        .unwrap();
    assert_eq!(
        call(&mut vm, "isinstance", &[inst, target]),
        Ok(Value::FALSE)
    );

    // Replacing `__class__` on a base updates subclasses and lets the instance attribute win.
    vm.set_class_attribute(base_id, class_sym, int(0)).unwrap();
    assert!(vm.type_object(base_id).flags.has_custom_class());
    assert!(vm.type_object(sub_id).flags.has_custom_class());
    assert_eq!(
        call(&mut vm, "isinstance", &[inst, target]),
        Ok(Value::TRUE)
    );

    // Removing `__class__` from the base restores the fast path for both base and subclass.
    vm.remove_class_attribute(base_id, class_sym).unwrap();
    assert!(!vm.type_object(base_id).flags.has_custom_class());
    assert!(!vm.type_object(sub_id).flags.has_custom_class());
    assert_eq!(
        call(&mut vm, "isinstance", &[inst, target]),
        Ok(Value::FALSE)
    );

    // Adding and removing `__getattribute__` on the base also toggles `HAS_CUSTOM_CLASS`.
    let getattr_sym = crate::types::Special::GetAttribute.symbol();
    let hook = method(
        &vm,
        native!("__getattribute__", ANY, |vm, _| {
            let target = vm.intern("Target").unwrap();
            Ok(vm.interpreter.global(target))
        }),
    );
    set_global(&mut vm, "Target", target);
    vm.set_class_attribute(base_id, getattr_sym, hook).unwrap();
    assert!(vm.type_object(base_id).flags.has_custom_class());
    assert!(vm.type_object(sub_id).flags.has_custom_class());
    assert_eq!(
        call(&mut vm, "isinstance", &[inst, target]),
        Ok(Value::TRUE)
    );

    vm.remove_class_attribute(base_id, getattr_sym).unwrap();
    assert!(!vm.type_object(base_id).flags.has_custom_class());
    assert!(!vm.type_object(sub_id).flags.has_custom_class());
    assert_eq!(
        call(&mut vm, "isinstance", &[inst, target]),
        Ok(Value::FALSE)
    );
    assert_at_rest(&vm);
}
