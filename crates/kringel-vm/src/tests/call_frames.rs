//! What the main loop leaves behind after calls, errors and requests to stop.

use std::sync::atomic::{AtomicU32, Ordering};

use kringel_bytecode::{Constant, Instruction};

use super::*;
use crate::native::Keywords;

/// Runs a module body with the globals `callee` and `print`, and returns its output and its
/// error. Everything must be over afterwards.
fn run(
    vm: &mut Vm,
    output: &Output,
    callee: Value,
    main: Function,
    constants: Vec<Constant>,
) -> String {
    let name = vm.intern("callee").unwrap();
    vm.interpreter.set_global(name, callee).unwrap();
    let program = program(&["callee", "print"], constants, vec![main]);
    let result = vm.run(&program);
    assert_at_rest(vm);
    let error = match result {
        Ok(()) => String::new(),
        Err(error) => format!("{error:?}"),
    };
    format!("{}{error}", output.take())
}

fn name(text: &str) -> Constant {
    Constant::Str(text.to_owned())
}

/// The names of the arguments come after the call, and the result goes to the last register.
#[test]
fn the_result_of_a_keyword_call_can_go_to_any_register() {
    let (mut vm, output) = new_vm(true);
    let subtract = vec![abc(Op::Sub, 0, 0, 1), abc(Op::Return, 0, 0, 0)];
    let subtract = crate::interpreter::programs::function("f", 2, &["a", "b"], 2, subtract);
    let subtract = python(&mut vm, vec![subtract]).remove(0);
    for target in 0..6 {
        let main = vec![
            wide(Op::LoadGlobal, 2, 0),
            wide(Op::LoadInt, 3, 1),
            wide(Op::LoadInt, 4, 10),
            abc(Op::CallKeywords, target, 2, 2),
            wide(Op::KeywordNames, 0, 2),
            abc(Op::Move, 1, target, 0),
            wide(Op::LoadGlobal, 0, 1),
            abc(Op::Call, 0, 0, 1),
            abc(Op::Return, 0, 0, 0),
        ];
        let constants = vec![name("b"), name("a"), Constant::Tuple(vec![0, 1])];
        let printed = run(&mut vm, &output, subtract, module(6, main), constants);
        assert_eq!(printed, "9\n", "register {target}");
    }
}

/// `__init__` creates another object, and so on. The recursion limit or a request to stop
/// ends all of them at once.
#[test]
fn an_end_in_nested_constructors_leaves_nothing() {
    static CALLS: AtomicU32 = AtomicU32::new(0);
    let nothing = native!("nothing", ANY, |_, _| Ok(Value::NONE));
    let stop = native!("stop", ANY, |vm, _| {
        if CALLS.fetch_add(1, Ordering::Relaxed) == 5 {
            vm.interrupt().request_stop();
        }
        Ok(Value::NONE)
    });
    let limit = "RecursionError: maximum recursion depth exceeded";
    for (before, expected) in [(nothing, limit), (stop, "stopped")] {
        let (mut vm, _) = new_vm(false);
        // def __init__(self): f1(); f0()
        let init = vec![
            wide(Op::LoadGlobal, 1, 1),
            abc(Op::Call, 1, 1, 0),
            wide(Op::LoadGlobal, 1, 0),
            abc(Op::Call, 1, 1, 0),
            wide(Op::LoadSpecial, 1, 0),
            abc(Op::Return, 1, 0, 0),
        ];
        let init = crate::interpreter::programs::function("__init__", 1, &["self"], 2, init);
        let init = python(&mut vm, vec![init.clone(), init]).remove(0);
        let class = class(&mut vm, "C", TypeId::OBJECT, &[("__init__", init)]);
        let class = vm.type_value(class);
        for (name, value) in [("f0", class), ("f1", function(&vm, before))] {
            let name = vm.intern(name).unwrap();
            vm.interpreter.set_global(name, value).unwrap();
        }
        let result = vm.call(class, &[]);
        assert_eq!(show(&mut vm, result), expected);
        assert_at_rest(&vm);
    }
}

/// A keyword of a subclass of `str` has its own `__eq__` and `__hash__`. They run while the
/// parameters are in registers of a frame that does not exist yet.
#[test]
fn a_keyword_with_methods_does_not_overwrite_the_parameters() {
    let (mut vm, _) = new_vm(true);
    // They fill many registers, and create an object so that a collection could happen.
    let work = |name: &str, locals: &[&str], result: Instruction| {
        let count = u16::try_from(locals.len()).unwrap();
        let mut code: Vec<_> = (0..12)
            .map(|index| wide(Op::LoadInt, count.strict_add(index), 99))
            .collect();
        code.push(abc(Op::BuildList, 9, 2, 5));
        code.extend([result, abc(Op::Return, 0, 0, 0)]);
        let last = count.strict_add(12);
        crate::interpreter::programs::function(name, count, locals, last, code)
    };
    let hash = work("__hash__", &["self"], wide(Op::LoadInt, 0, 7));
    let equal = work("__eq__", &["self", "other"], abc(Op::Is, 0, 0, 1));
    // def f(a, b, *rest, c, **others): return a, b, rest, c, others
    let locals = ["a", "b", "c", "rest", "others"];
    let code = vec![
        abc(Op::Move, 5, 2, 0),
        abc(Op::Move, 2, 3, 0),
        abc(Op::Move, 3, 5, 0),
        abc(Op::BuildTuple, 0, 0, 5),
        abc(Op::Return, 0, 0, 0),
    ];
    let mut target = crate::interpreter::programs::function("f", 2, &locals, 6, code);
    target.keyword_only = 1;
    target.has_rest = true;
    target.has_keywords = true;
    let functions = python(&mut vm, vec![hash, equal, target]);
    let &[hash, equal, target] = functions.as_slice() else {
        panic!("there are three functions");
    };
    let methods = [("__hash__", hash), ("__eq__", equal)];
    let class = class(&mut vm, "S", TypeId::STR, &methods);
    let class = vm.type_value(class);
    let dict = crate::types::dict::new(&vm);
    for (name, value) in [("x", 5), ("y", 6)] {
        let name = text(&vm, name);
        let name = vm.call(class, &[name]).unwrap();
        crate::types::dict::insert(&mut vm, dict, name, int(value)).unwrap();
    }
    let name = text(&vm, "c");
    crate::types::dict::insert(&mut vm, dict, name, int(4)).unwrap();
    let arguments = [1, 2, 3].map(int);
    let result = vm.with_registers(1, &[dict], |vm, _| {
        vm.call_values(target, None, &arguments, Keywords::Dict(dict))
    });
    assert_eq!(show(&mut vm, result), "(1, 2, (3,), 4, {'x': 5, 'y': 6})");
    assert_at_rest(&vm);
}

/// Each call creates a list and leaves it behind. The main loop collects them, although
/// every call goes through `__call__`.
#[test]
fn garbage_from_a_called_object_is_collected() {
    let count = if cfg!(miri) { 300 } else { 200_000 };
    let (mut vm, _) = new_vm(false);
    let body = vec![abc(Op::BuildList, 0, 0, 1), abc(Op::Return, 0, 0, 0)];
    let call = crate::interpreter::programs::function("__call__", 1, &["self"], 1, body);
    let call = python(&mut vm, vec![call]).remove(0);
    let object = object(&mut vm, &[("__call__", call)]);
    let before = vm.heap.live_objects();
    // for r1 in range(count): callee()
    let main = vec![
        wide(Op::LoadGlobal, 0, 2),
        wide(Op::LoadInt, 1, count),
        abc(Op::Call, 0, 0, 1),
        abc(Op::GetIter, 0, 0, 0),
        abc(Op::ForIter, 1, 0, 0),
        wide(Op::Jump, 0, 3),
        wide(Op::LoadGlobal, 2, 0),
        abc(Op::Call, 2, 2, 0),
        wide(Op::Jump, 0, -5),
        abc(Op::Return, 0, 0, 0),
    ];
    let symbol = vm.intern("callee").unwrap();
    vm.interpreter.set_global(symbol, object).unwrap();
    let program = program(&["callee", "print", "range"], vec![], vec![module(3, main)]);
    assert_eq!(vm.run(&program), Ok(()));
    assert_at_rest(&vm);
    let left = vm.heap.live_objects().strict_sub(before);
    // A list with one item takes about 100 bytes, so this is less than 10 MB.
    assert!(left < 100_000, "{left} objects are left");
    vm.collect();
    assert!(vm.heap.live_objects() <= before.strict_add(2));
}

#[test]
fn storage_denial_before_init_leaves_no_constructor_frame() {
    for slow in [false, true] {
        let (mut vm, _) = new_vm(false);
        let mut init = crate::interpreter::programs::function(
            "__init__",
            1,
            &["self"],
            2,
            vec![wide(Op::LoadSpecial, 1, 0), abc(Op::Return, 1, 0, 0)],
        );
        init.has_rest = slow;
        if slow {
            init.locals.push("args".to_owned());
        }
        let init = python(&mut vm, vec![init]).remove(0);
        let id = class(&mut vm, "C", TypeId::OBJECT, &[("__init__", init)]);
        let name = vm.intern("C").unwrap();
        vm.interpreter
            .set_global(name, vm.type_value(TypeId::OBJECT))
            .unwrap();
        let code = program(
            &["C", "result"],
            vec![],
            vec![module(
                1,
                vec![
                    wide(Op::LoadGlobal, 0, 0),
                    abc(Op::Call, 0, 0, 0),
                    wide(Op::StoreGlobal, 0, 1),
                    abc(Op::Return, 0, 0, 0),
                ],
            )],
        );
        vm.run(&code).unwrap();
        vm.interpreter.set_global(name, vm.type_value(id)).unwrap();
        let memory = &mut vm.interpreter.memory;
        memory.set_limit(memory.used());
        assert!(vm.run(&code).is_err());
        assert_at_rest(&vm);
        vm.interpreter.memory.set_limit(usize::MAX);
        vm.run(&code).unwrap();
        let result = vm.intern("result").unwrap();
        let value = vm.interpreter.global(result);
        assert_eq!(vm.type_of(value), id);
        assert_at_rest(&vm);
    }
}
