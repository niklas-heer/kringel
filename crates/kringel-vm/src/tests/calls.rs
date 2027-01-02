//! Calls: arguments, errors, recursion and requests to stop.

use std::thread;

use super::*;
use crate::error::ErrorKind;
use crate::heap::{BoundMethod, Dict, StaticMethod};
use crate::native::Keywords;
use crate::table::Table;

/// Describes all arguments, with `-` for a missing one.
fn describe(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    let mut parts = Vec::new();
    let mut push = |vm: &mut Vm, value: Option<Value>| {
        let part = value.map_or_else(|| "-".to_owned(), |value| show(vm, Ok(value)));
        parts.push(part);
    };
    for index in 0..4 {
        let value = args.get(vm, index);
        push(vm, value);
    }
    parts.push("|".to_owned());
    for index in 0..args.rest_len() {
        parts.push(show(vm, Ok(args.rest(vm, index).unwrap())));
    }
    assert_eq!(args.rest(vm, args.rest_len()), None);
    if let Some(dict) = args.extra_keywords(vm) {
        let table = &vm.heap.get::<Dict>(dict).unwrap().table;
        let entries: Vec<_> = (0..table.len()).filter_map(|at| table.entry(at)).collect();
        for (_, key, value) in entries {
            let (key, value) = (show(vm, Ok(key)), show(vm, Ok(value)));
            parts.push(format!("{key}={value}"));
        }
    }
    vm.heap.alloc_str(&parts.join(" "))
}

fn keywords(vm: &mut Vm, entries: &[(&str, Value)]) -> Value {
    let dict = vm.heap.alloc(Dict {
        table: Table::new(),
    });
    for &(name, value) in entries {
        let name = text(vm, name);
        vm.add_keyword(dict, name, value).unwrap();
    }
    dict
}

/// Calls with the numbers 1, 2 and so on, and with keywords of the numbers 10, 11 and so on.
fn call(vm: &mut Vm, function: Value, count: i64, names: &[&str]) -> String {
    let arguments: Vec<Value> = (1..=count).map(int).collect();
    let entries: Vec<_> = names.iter().copied().zip((10..).map(int)).collect();
    let dict = keywords(vm, &entries);
    let by_dict = vm.call_keywords(function, &arguments, dict);
    let by_dict = show(vm, by_dict);
    assert_at_rest(vm);

    // The main loop will pass a tuple of names and has the values in registers.
    let names: Vec<Value> = names.iter().map(|name| text(vm, name)).collect();
    let names = vm.heap.alloc_tuple(&names).unwrap();
    let values: Vec<Value> = std::iter::once(function)
        .chain(arguments.iter().copied())
        .chain(entries.iter().map(|&(_, value)| value))
        .collect();
    let by_tuple = vm.with_roots(&[function, names], |vm| {
        vm.with_registers(values.len(), &values, |vm, position| {
            let first = position.strict_add(arguments.len()).strict_add(1);
            vm.call_registers(position, arguments.len(), Keywords::Named { names, first })
        })
    });
    assert_eq!(show(vm, by_tuple), by_dict);
    if entries.is_empty() {
        let plain = vm.call(function, &arguments);
        assert_eq!(show(vm, plain), by_dict);
    }
    assert_at_rest(vm);
    by_dict
}

#[test]
fn every_kind_of_parameter_gets_its_argument() {
    let (mut vm, _) = new_vm(true);
    let none = native!("f", Parameters::NONE, describe);
    let two = native!(
        "f",
        Parameters::positional(&["a", "b"]).optional(1),
        describe
    );
    let named = native!(
        "f",
        Parameters::positional(&["a", "b", "c"])
            .optional(2)
            .positional_only(1),
        describe
    );
    let rest = native!("f", Parameters::positional(&["a"]).rest(), describe);
    let only = native!(
        "f",
        Parameters::positional(&["a"]).keyword_only(&["key", "reverse"]),
        describe
    );
    let extra = native!(
        "f",
        Parameters::positional(&["a"]).extra_keywords(),
        describe
    );
    let all = native!(
        "f",
        Parameters::positional(&["a", "b"])
            .optional(1)
            .positional_only(1)
            .rest()
            .keyword_only(&["key"])
            .extra_keywords(),
        describe
    );
    let cases: &[(&'static NativeSpec, i64, &[&str], &str)] = &[
        (none, 0, &[], "- - - - |"),
        (two, 1, &[], "1 - - - |"),
        (two, 2, &[], "1 2 - - |"),
        (named, 1, &["c"], "1 - 10 - |"),
        (named, 1, &["c", "b"], "1 11 10 - |"),
        (named, 2, &["c"], "1 2 10 - |"),
        (rest, 1, &[], "1 - - - |"),
        (rest, 4, &[], "1 - - - | 2 3 4"),
        (only, 1, &[], "1 - - - |"),
        (only, 1, &["reverse"], "1 - 10 - |"),
        (only, 1, &["reverse", "key"], "1 11 10 - |"),
        (extra, 1, &[], "1 - - - |"),
        (extra, 1, &["x", "y"], "1 - - - | 'x'=10 'y'=11"),
        // The name of a positional-only parameter is free for other keywords.
        (extra, 1, &["a"], "1 - - - | 'a'=10"),
        (all, 1, &["a", "b", "key"], "1 11 12 - | 'a'=10"),
        (all, 4, &["key", "z"], "1 2 10 - | 3 4 'z'=11"),
        (all, 1, &[], "1 - - - |"),
    ];
    for &(spec, count, names, expected) in cases {
        let function = function(&vm, spec);
        assert_eq!(
            call(&mut vm, function, count, names),
            format!("'{expected}'"),
            "{:?} with {count} and {names:?}",
            spec.parameters
        );
    }
}

/// The messages come from `CPython` 3.12, for the functions with these names.
#[test]
fn wrong_calls_raise_the_errors_of_cpython() {
    const ONE: Parameters = Parameters::positional(&["object"]);
    let (mut vm, _) = new_vm(true);
    let len = native!("len", ONE, describe);
    let isinstance = native!("isinstance", Parameters::positional(&["a", "b"]), describe);
    let iter = native!(
        "iter",
        Parameters::positional(&["a", "b"]).optional(1),
        describe
    );
    let round = native!(
        "round",
        Parameters::positional(&["number", "ndigits"])
            .optional(1)
            .positional_only(0),
        describe
    );
    let sum = native!(
        "sum",
        Parameters::positional(&["iterable", "start"])
            .optional(1)
            .positional_only(1),
        describe
    );
    let print = native!(
        "print",
        Parameters::NONE.rest().keyword_only(&["sep"]),
        describe
    );
    let min = native!("min", Parameters::positional(&["a"]).rest(), describe);
    let cases: &[(&'static NativeSpec, i64, &[&str], &str)] = &[
        (len, 0, &[], "len() takes exactly one argument (0 given)"),
        (len, 2, &[], "len() takes exactly one argument (2 given)"),
        (len, 0, &["x"], "len() takes no keyword arguments"),
        (isinstance, 1, &[], "isinstance expected 2 arguments, got 1"),
        (isinstance, 3, &[], "isinstance expected 2 arguments, got 3"),
        (iter, 0, &[], "iter expected at least 1 argument, got 0"),
        (iter, 3, &[], "iter expected at most 2 arguments, got 3"),
        (
            round,
            0,
            &[],
            "round() missing required argument 'number' (pos 1)",
        ),
        (
            round,
            0,
            &["foo"],
            "round() missing required argument 'number' (pos 1)",
        ),
        (round, 3, &[], "round() takes at most 2 arguments (3 given)"),
        (
            round,
            1,
            &["foo"],
            "'foo' is an invalid keyword argument for round()",
        ),
        (
            round,
            1,
            &["number"],
            "argument for round() given by name ('number') and position (1)",
        ),
        (
            round,
            0,
            &["a", "b", "c"],
            "round() takes at most 2 keyword arguments (3 given)",
        ),
        (
            sum,
            0,
            &[],
            "sum() takes at least 1 positional argument (0 given)",
        ),
        (
            sum,
            1,
            &["foo"],
            "'foo' is an invalid keyword argument for sum()",
        ),
        (
            print,
            1,
            &["foo"],
            "'foo' is an invalid keyword argument for print()",
        ),
        (min, 0, &[], "min expected at least 1 argument, got 0"),
    ];
    for &(spec, count, names, expected) in cases {
        let function = function(&vm, spec);
        let actual = call(&mut vm, function, count, names);
        assert_eq!(actual, format!("TypeError: {expected}"));
    }
}

#[test]
fn fixed_positional_only_with_keywords_matches_cpython() {
    let (mut vm, _) = new_vm(true);
    let sorted = native!(
        "sorted",
        Parameters::positional(&["iterable"]).keyword_only(&["key", "reverse"]),
        describe
    );
    let function = function(&vm, sorted);
    for (count, names, expected) in [
        (0, &[][..], "sorted expected 1 argument, got 0"),
        (0, &["key"], "sorted expected 1 argument, got 0"),
        (2, &[], "sorted expected 1 argument, got 2"),
        (4, &[], "sorted expected 1 argument, got 4"),
        (
            1,
            &["foo"],
            "'foo' is an invalid keyword argument for sorted()",
        ),
    ] {
        let actual = call(&mut vm, function, count, names);
        assert_eq!(actual, format!("TypeError: {expected}"));
    }
}

#[test]
fn methods_do_not_count_their_object() {
    let (mut vm, _) = new_vm(true);
    let kind = NativeKind::Method(TypeId::LIST);
    let add = |vm: &Vm, function: &'static NativeSpec| {
        let function = NativeFunction { function, kind };
        vm.heap.alloc_with_type(function, TypeId::METHOD_DESCRIPTOR)
    };
    let append = native!(
        "append",
        Parameters::positional(&["self", "item"]),
        describe
    );
    let clear = native!("clear", Parameters::SELF, describe);
    let insert = native!(
        "insert",
        Parameters::positional(&["self", "a", "b"]),
        describe
    );
    let sort = native!("sort", Parameters::SELF.keyword_only(&["key"]), describe);
    let plus = native!(
        "__add__",
        Parameters::positional(&["self", "other"]),
        describe
    );
    let init = native!(
        "__init__",
        Parameters::positional(&["self", "a"]).optional(1),
        describe
    );
    let cases: &[(&'static NativeSpec, i64, &[&str], &str)] = &[
        (
            append,
            0,
            &[],
            "list.append() takes exactly one argument (0 given)",
        ),
        (
            append,
            2,
            &[],
            "list.append() takes exactly one argument (2 given)",
        ),
        (
            append,
            0,
            &["x"],
            "list.append() takes no keyword arguments",
        ),
        (clear, 1, &[], "list.clear() takes no arguments (1 given)"),
        (insert, 1, &[], "insert expected 2 arguments, got 1"),
        (sort, 1, &[], "sort() takes no positional arguments"),
        (
            sort,
            0,
            &["foo"],
            "'foo' is an invalid keyword argument for sort()",
        ),
        (plus, 0, &[], "expected 1 argument, got 0"),
        (plus, 2, &[], "expected 1 argument, got 2"),
        (
            plus,
            0,
            &["x"],
            "wrapper __add__() takes no keyword arguments",
        ),
        (init, 2, &[], "list expected at most 1 argument, got 2"),
        (init, 0, &["x"], "list() takes no keyword arguments"),
    ];
    for &(spec, count, names, expected) in cases {
        let function = add(&vm, spec);
        let receiver = list(&vm, vec![]);
        let bound = vm.heap.alloc(BoundMethod { function, receiver });
        let actual = call(&mut vm, bound, count, names);
        assert_eq!(actual, format!("TypeError: {expected}"));
    }
    for (spec, count, expected) in [
        (append, 0, "unbound method list.append() needs an argument"),
        (
            append,
            1,
            "descriptor 'append' for 'list' objects doesn't apply to a 'int' object",
        ),
        (
            plus,
            0,
            "descriptor '__add__' of 'list' object needs an argument",
        ),
        (
            plus,
            1,
            "descriptor '__add__' requires a 'list' object but received a 'int'",
        ),
    ] {
        let function = add(&vm, spec);
        let actual = call(&mut vm, function, count, &[]);
        assert_eq!(actual, format!("TypeError: {expected}"));
    }
}

#[test]
fn keywords_must_be_strings() {
    let (mut vm, _) = new_vm(true);
    let named = native!(
        "f",
        Parameters::positional(&["a"]).positional_only(0),
        describe
    );
    let function = function(&vm, named);
    let dict = vm.heap.alloc(Dict {
        table: Table::new(),
    });
    let hash = 1;
    let table = &mut vm.heap.get_mut::<Dict>(dict).unwrap().table;
    table.insert_new(hash, int(1), int(2)).unwrap();
    let result = vm.call_keywords(function, &[], dict);
    assert_eq!(show(&mut vm, result), "TypeError: keywords must be strings");
}

#[test]
fn everything_that_can_be_called_is_called() {
    let (mut vm, _) = new_vm(true);
    let show_all = native!("f", ANY, describe);
    let show_all = function(&vm, show_all);
    let one = vm.bound_method(show_all, int(1));
    let two = vm.bound_method(one, int(2));
    let result = vm.call(two, &[int(3)]);
    assert_eq!(show(&mut vm, result), "'- - - - | 1 2 3'");

    let function = show_all;
    let static_method = vm.heap.alloc(StaticMethod { function });
    let result = vm.call(static_method, &[int(3)]);
    assert_eq!(show(&mut vm, result), "'- - - - | 3'");

    // A function gets the object, and other callables do not.
    for (entry, expected) in [(show_all, "'- - - - | 3'"), (one, "'- - - - | 1 3'")] {
        let callable = object(&mut vm, &[("__call__", entry)]);
        let result = vm.call(callable, &[int(3)]);
        assert_eq!(show(&mut vm, result), expected);
    }
    let count = native!("__call__", ANY, |_, args| Ok(int(i64::try_from(
        args.rest_len()
    )
    .unwrap())));
    let entry = method(&vm, count);
    let callable = object(&mut vm, &[("__call__", entry)]);
    let result = vm.call(callable, &[int(3)]);
    assert_eq!(show(&mut vm, result), "2");

    for (callee, expected) in [
        (int(5), "'int' object is not callable"),
        (Value::NONE, "'NoneType' object is not callable"),
    ] {
        let result = vm.call(callee, &[]);
        assert_eq!(show(&mut vm, result), format!("TypeError: {expected}"));
        let disabled = object(&mut vm, &[("__call__", callee)]);
        let result = vm.call(disabled, &[]);
        assert_eq!(show(&mut vm, result), format!("TypeError: {expected}"));
    }
    assert_at_rest(&vm);
}

/// `def f(a, b): return a - b`
fn subtract() -> Function {
    let body = vec![abc(Op::Sub, 0, 0, 1), abc(Op::Return, 0, 0, 0)];
    crate::interpreter::programs::function("f", 2, &["a", "b"], 2, body)
}

#[test]
fn rust_code_calls_python_functions() {
    let (mut vm, _) = new_vm(true);
    let subtract = python(&mut vm, vec![subtract()]).remove(0);
    let result = vm.call(subtract, &[int(5), int(3)]);
    assert_eq!(result, Ok(int(2)));
    let bound = vm.bound_method(subtract, int(5));
    assert_eq!(vm.call(bound, &[int(3)]), Ok(int(2)));

    let result = vm.call(subtract, &[int(5)]);
    assert_eq!(
        show(&mut vm, result),
        "TypeError: f() missing 1 required positional argument: 'b'"
    );
    let result = vm.call(subtract, &[int(5), Value::NONE]);
    let crate::error::RunError::Python(error) = vm.run_error(result.clone().unwrap_err()) else {
        panic!("unexpected {result:?}");
    };
    assert_eq!(error.traceback.len(), 1);
    assert_eq!(error.traceback[0].function, "f");
    assert_at_rest(&vm);
}

/// `def f(g): return g(f)`, where `g` is written in Rust and calls `f` again.
#[test]
#[cfg_attr(miri, ignore = "Miri counts instead, see the next test")]
fn endless_recursion_through_rust_raises_an_error_in_a_small_thread() {
    let run = || {
        let output = Output::default();
        let mut vm = Vm::new(Options {
            output: Box::new(output),
            // Without the check of the Rust stack, this would crash.
            recursion_limit: 1_000_000,
            collect_always: false,
        });
        vm.reset();
        let result = recurse(&mut vm);
        assert!(vm.is_error(&result.unwrap_err(), ErrorKind::RecursionError));
        assert_at_rest(&vm);
        // Everything still works afterwards.
        assert_eq!(vm.repr(int(5)).map(|_| ()), Ok(()));
    };
    let small = thread::Builder::new().stack_size(2 << 20);
    small.spawn(run).unwrap().join().unwrap();
}

fn recurse(vm: &mut Vm) -> Result<Value, Raised> {
    let body = vec![
        abc(Op::Move, 1, 0, 0),
        wide(Op::LoadGlobal, 2, 0),
        abc(Op::Call, 1, 1, 1),
        abc(Op::Return, 1, 0, 0),
    ];
    let body = crate::interpreter::programs::function("f", 1, &["g"], 3, body);
    let python = python(vm, vec![body]).remove(0);
    let back = native!("g", Parameters::positional(&["f"]), |vm, args| {
        let itself = args.required(vm, 0);
        let name = vm.intern("g").unwrap();
        let back = vm.interpreter.global(name);
        vm.call(itself, &[back])
    });
    let back = function(vm, back);
    let name = vm.intern("g").unwrap();
    vm.interpreter.set_global(name, back)?;
    vm.call(python, &[back])
}

#[test]
fn endless_recursion_through_rust_raises_an_error() {
    let (mut vm, _) = new_vm(false);
    let result = recurse(&mut vm);
    assert!(vm.is_error(&result.unwrap_err(), ErrorKind::RecursionError));
    assert_at_rest(&vm);
}

/// Nothing here has a frame, so only the size of the Rust stack ends it.
#[test]
fn an_object_that_calls_itself_raises_an_error() {
    let (mut vm, _) = new_vm(false);
    let callable = object(&mut vm, &[]);
    let class = vm.type_of(callable);
    let name = vm.intern("__call__").unwrap();
    vm.set_class_attribute(class, name, callable).unwrap();
    let result = vm.call(callable, &[]);
    assert_eq!(
        show(&mut vm, result),
        "RecursionError: maximum recursion depth exceeded while calling a Python object"
    );
    assert_at_rest(&vm);
}

fn request_stop(vm: &Vm) {
    vm.interrupt().request_stop();
}

/// Requests a stop like another thread would, and returns its first argument.
fn stop_later(vm: &mut Vm, args: Args) -> Result<Value, Raised> {
    request_stop(vm);
    Ok(args.rest(vm, 0).unwrap_or(Value::NONE))
}

#[test]
fn a_request_to_stop_ends_a_call() {
    let (mut vm, _) = new_vm(false);
    let forever = vec![wide(Op::Jump, 0, -1)];
    let forever = crate::interpreter::programs::function("f", 0, &[], 1, forever);
    let forever = python(&mut vm, vec![forever]).remove(0);
    request_stop(&vm);
    assert_eq!(vm.call(forever, &[]), Err(Raised::Stopped));
    assert_at_rest(&vm);
}

#[test]
fn a_request_to_stop_ends_a_fold() {
    let (mut vm, _) = new_vm(false);
    // The items never end, and the request comes with the third one.
    let get_item = native!("__getitem__", ANY, |vm, args| {
        let index = argument(vm, args);
        if index == int(2) {
            request_stop(vm);
        }
        Ok(index)
    });
    let get_item = method(&vm, get_item);
    let endless = object(&mut vm, &[("__getitem__", get_item)]);
    assert_eq!(vm.fold(endless, int(0), count), Err(Raised::Stopped));
    assert_at_rest(&vm);
    assert!(vm.take_stop_request());

    let items = list(&vm, vec![int(1), int(2)]);
    let result = vm.fold(items, int(0), |vm, state, _| {
        request_stop(vm);
        Ok(ControlFlow::Continue(state))
    });
    assert_eq!(result, Err(Raised::Stopped));
    assert_at_rest(&vm);
}

/// Every operation that handles some exceptions must let the request pass.
#[test]
fn a_request_to_stop_passes_through_every_operation() {
    let (mut vm, _) = new_vm(false);
    let stop = native!("stop", ANY, |_, _| Err(Raised::Stopped));
    let stop = method(&vm, stop);
    let itself = native!("__iter__", ANY, |vm, args| Ok(args.rest(vm, 0).unwrap()));
    let itself = method(&vm, itself);
    let sequence = object(&mut vm, &[("__getitem__", stop)]);
    let iterator = object(&mut vm, &[("__iter__", itself), ("__next__", stop)]);
    let every = [
        "__bool__",
        "__len__",
        "__iter__",
        "__contains__",
        "__hash__",
        "__repr__",
        "__format__",
        "__index__",
        "__eq__",
        "__add__",
        "__iadd__",
        "__neg__",
        "__setitem__",
        "__delitem__",
        "__getitem__",
        "__call__",
    ];
    let every = object(&mut vm, &every.map(|name| (name, stop)));
    let empty = text(&vm, "");

    let stopped = |result: Result<(), Raised>| assert_eq!(result, Err(Raised::Stopped));
    let sequence_iterator = vm.iter(sequence).unwrap();
    stopped(vm.next(sequence_iterator).map(drop));
    stopped(vm.contains(sequence, int(1)).map(drop));
    stopped(vm.next(iterator).map(drop));
    stopped(vm.contains(iterator, int(1)).map(drop));
    stopped(vm.fold(iterator, int(0), count).map(drop));
    stopped(vm.truth(every).map(drop));
    stopped(vm.len(every).map(drop));
    stopped(vm.iter(every).map(drop));
    stopped(vm.contains(every, int(1)).map(drop));
    stopped(vm.hash(every).map(drop));
    stopped(vm.repr(every).map(drop));
    stopped(vm.str(every).map(drop));
    stopped(vm.ascii(every).map(drop));
    stopped(vm.format(every, empty).map(drop));
    stopped(vm.index(every).map(drop));
    stopped(vm.index_clamped(every).map(drop));
    stopped(vm.index_or(every, ErrorKind::IndexError).map(drop));
    stopped(vm.equal(every, int(1)).map(drop));
    stopped(
        vm.compare(crate::types::Comparison::Ne, every, int(1))
            .map(drop),
    );
    stopped(
        vm.binary(crate::types::Operator::Add, every, int(1))
            .map(drop),
    );
    stopped(
        vm.in_place(crate::types::Operator::Add, every, int(1))
            .map(drop),
    );
    stopped(vm.unary(crate::types::UnaryOperator::Neg, every).map(drop));
    stopped(vm.get_item(every, int(1)).map(drop));
    stopped(vm.set_item(every, int(1), int(1)));
    stopped(vm.delete_item(every, int(1)));
    stopped(vm.call(every, &[]).map(drop));
    assert_at_rest(&vm);
}

#[test]
fn a_stopped_program_does_not_stop_the_next_one() {
    let (mut vm, output) = new_vm(false);
    vm.add_function(native!("stop_later", ANY, stop_later))
        .unwrap();
    let main = |name: &str| {
        let main = vec![
            wide(Op::LoadGlobal, 0, 0),
            wide(Op::LoadInt, 1, 7),
            abc(Op::Call, 0, 0, 1),
            abc(Op::Return, 0, 0, 0),
        ];
        program(&[name], vec![], vec![module(2, main)])
    };
    let result = vm.run(&main("stop_later"));
    assert_eq!(result, Err(crate::error::RunError::Stopped));
    assert_eq!(vm.run(&main("print")), Ok(()));
    assert_eq!(output.take(), "7\n");
}
