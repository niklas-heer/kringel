//! Runs programs through the public API.
//!
//! The expected messages come from `CPython` 3.12.

#![allow(
    clippy::arithmetic_side_effects,
    clippy::panic,
    clippy::unwrap_used,
    reason = "clippy.toml allows these in test functions, but not in their helpers"
)]

mod programs;

use std::cell::RefCell;
use std::io::{self, Write};
use std::panic::{self, AssertUnwindSafe};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use kringel_bytecode::{Constant, Function, Instruction, LineEntry, Op, Program, VerifiedProgram};
use kringel_vm::{Engine, ErrorKind, PythonError, RunError, StopHandle, TraceEntry};
use programs::{Output, abc, fib, function, module, program, wide};

const NONE: i32 = 0;
const FALSE: i32 = 1;
const TRUE: i32 = 2;

/// Miri runs programs about a thousand times slower.
const FIB: (i32, &str) = if cfg!(miri) { (5, "5\n") } else { (10, "55\n") };

fn engine() -> (Engine, Output) {
    let output = Output::default();
    let engine = Engine::builder().output(output.clone()).build();
    (engine, output)
}

/// Runs a program in a new engine and returns its output.
///
/// Under Miri, creating an engine takes seconds. So there, all programs of one test share
/// one.
fn run(program: &VerifiedProgram) -> (Result<(), RunError>, String) {
    thread_local! {
        static SHARED: RefCell<Option<(Engine, Output)>> = const { RefCell::new(None) };
    }
    let run = |engine: &mut Engine, output: &Output| {
        let result = engine.run(program);
        (result, output.take())
    };
    if cfg!(miri) {
        return SHARED.with_borrow_mut(|shared| {
            let (engine, output) = shared.get_or_insert_with(engine);
            run(engine, output)
        });
    }
    let (mut engine, output) = engine();
    run(&mut engine, &output)
}

fn python_error(result: Result<(), RunError>) -> PythonError {
    match result {
        Err(RunError::Python(error)) => error,
        other => panic!("expected a Python error, not {other:?}"),
    }
}

fn assert_raises(program: &VerifiedProgram, kind: ErrorKind, message: &str) {
    let error = python_error(run(program).0);
    assert_eq!((error.kind, error.message.as_str()), (Some(kind), message));
}

fn text(text: &str) -> Constant {
    Constant::Str(text.to_owned())
}

/// Prints `r[1]` up to `r[count]` after `load` has filled them.
fn print_after(load: Vec<Instruction>, count: u16, constants: Vec<Constant>) -> VerifiedProgram {
    let mut instructions = load;
    instructions.extend([
        wide(Op::LoadGlobal, 0, 0),
        abc(Op::Call, 0, 0, count),
        abc(Op::Return, 0, 0, 0),
    ]);
    program(&["print"], constants, vec![module(count + 1, instructions)])
}

fn assert_prints(program: &VerifiedProgram, expected: &str) {
    assert_eq!(run(program), (Ok(()), expected.to_owned()));
}

/// Calls global 0, which is function 1, with integers from 1 on.
fn call_function(function: Function, arguments: u16) -> VerifiedProgram {
    let mut instructions = vec![
        wide(Op::MakeFunction, 0, 1),
        wide(Op::StoreGlobal, 0, 0),
        wide(Op::LoadGlobal, 0, 0),
    ];
    for argument in 1..=arguments {
        instructions.push(wide(Op::LoadInt, argument, argument.into()));
    }
    instructions.push(abc(Op::Call, 0, 0, arguments));
    instructions.push(abc(Op::Return, 0, 0, 0));
    let name = function.name.clone();
    program(
        &[&name],
        vec![],
        vec![module(arguments + 1, instructions), function],
    )
}

/// `def f(): return f()`
fn recurse_forever() -> VerifiedProgram {
    let body = vec![
        wide(Op::LoadGlobal, 0, 0),
        abc(Op::Call, 0, 0, 0),
        abc(Op::Return, 0, 0, 0),
    ];
    call_function(function("f", 0, &[], 1, body), 0)
}

fn endless_loop() -> VerifiedProgram {
    program(&[], vec![], vec![module(0, vec![wide(Op::Jump, 0, -1)])])
}

#[test]
fn prints_a_string() {
    let hi = print_after(vec![wide(Op::LoadConst, 1, 0)], 1, vec![text("hi")]);
    assert_prints(&hi, "hi\n");
}

#[test]
fn print_joins_with_spaces() {
    let load = vec![
        wide(Op::LoadInt, 1, 1),
        wide(Op::LoadSpecial, 2, TRUE),
        wide(Op::LoadSpecial, 3, NONE),
        wide(Op::LoadConst, 4, 0),
        wide(Op::LoadSpecial, 5, FALSE),
        wide(Op::LoadConst, 6, 1),
    ];
    let constants = vec![
        text("x"),
        Constant::Int("-10000000000000000000000000".to_owned()),
    ];
    assert_prints(
        &print_after(load, 6, constants),
        "1 True None x False -1267650600228229401496703205376\n",
    );
    assert_prints(&print_after(vec![], 0, vec![]), "\n");
}

#[test]
fn print_shows_functions() {
    let load = vec![wide(Op::MakeFunction, 1, 0), wide(Op::LoadGlobal, 2, 0)];
    let (result, output) = run(&print_after(load, 2, vec![]));
    assert_eq!(result, Ok(()));
    let address = output
        .strip_prefix("<function <module> at 0x")
        .and_then(|rest| rest.strip_suffix("> <built-in function print>\n"));
    let address = address.unwrap_or_else(|| panic!("unexpected output {output:?}"));
    assert!(u64::from_str_radix(address, 16).unwrap() > 0);
}

/// `CPython` writes each argument separately, so it prints the ones before the error.
#[test]
fn print_writes_the_arguments_before_an_error() {
    // This number has more than 4300 decimal digits.
    let digits = Constant::Int("f".repeat(3600));
    let load = vec![wide(Op::LoadInt, 1, 1), wide(Op::LoadConst, 2, 0)];
    let (result, output) = run(&print_after(load, 2, vec![digits]));
    let error = python_error(result);
    assert_eq!(error.kind, Some(ErrorKind::ValueError));
    assert!(error.message.starts_with("Exceeds the limit (4300 digits)"));
    assert_eq!(output, "1 ");
}

#[test]
fn name_is_main() {
    let main = program(
        &["print", "__name__"],
        vec![],
        vec![module(
            2,
            vec![
                wide(Op::LoadGlobal, 0, 0),
                wide(Op::LoadGlobal, 1, 1),
                abc(Op::Call, 0, 0, 1),
                abc(Op::Return, 0, 0, 0),
            ],
        )],
    );
    assert_prints(&main, "__main__\n");
}

#[test]
fn fib_of_10_is_55() {
    assert_prints(&fib(FIB.0), FIB.1);
}

#[test]
fn operators_give_python_results() {
    let cases = [
        (Op::Add, 7, -2, "5"),
        (Op::Sub, 7, -2, "9"),
        (Op::Mul, 7, -2, "-14"),
        (Op::FloorDiv, 7, -2, "-4"),
        (Op::FloorDiv, -7, 2, "-4"),
        (Op::FloorDiv, 6, -2, "-3"),
        (Op::Mod, 7, -2, "-1"),
        (Op::Mod, -7, 2, "1"),
        (Op::Mod, 6, -2, "0"),
        (Op::Pow, -2, 5, "-32"),
        (Op::Pow, 0, 0, "1"),
        (Op::Pow, 2, 100, "1267650600228229401496703205376"),
        (Op::Eq, 7, 7, "True"),
        (Op::Ne, 7, 7, "False"),
        (Op::Lt, -2, 7, "True"),
        (Op::Le, 7, 7, "True"),
        (Op::Gt, -2, 7, "False"),
        (Op::Ge, 7, 7, "True"),
    ];
    for (op, left, right, expected) in cases {
        let load = vec![
            wide(Op::LoadInt, 1, left),
            wide(Op::LoadInt, 2, right),
            abc(op, 1, 1, 2),
        ];
        // The right operand stays in `r[2]` and is printed too.
        let expected = format!("{expected} {right}\n");
        assert_prints(&print_after(load, 2, vec![]), &expected);
    }
    let load = vec![
        wide(Op::LoadInt, 1, 5),
        abc(Op::Not, 2, 1, 0),
        abc(Op::Not, 3, 2, 0),
        abc(Op::Neg, 1, 1, 0),
    ];
    assert_prints(&print_after(load, 3, vec![]), "-5 False True\n");
}

#[test]
fn division_by_zero() {
    for (op, message) in [
        (Op::FloorDiv, "integer division or modulo by zero"),
        (Op::Mod, "integer modulo by zero"),
    ] {
        let load = vec![
            wide(Op::LoadInt, 1, 1),
            wide(Op::LoadInt, 2, 0),
            abc(op, 1, 1, 2),
        ];
        let divide = print_after(load, 2, vec![]);
        assert_raises(&divide, ErrorKind::ZeroDivisionError, message);
    }
}

#[test]
fn conditions_use_python_truth() {
    let constants = || {
        vec![
            text(""),
            text("a"),
            Constant::Int("10000000000000000000000000".to_owned()),
        ]
    };
    for (load, truth) in [
        (wide(Op::LoadSpecial, 1, NONE), false),
        (wide(Op::LoadSpecial, 1, FALSE), false),
        (wide(Op::LoadSpecial, 1, TRUE), true),
        (wide(Op::LoadInt, 1, 0), false),
        (wide(Op::LoadInt, 1, -1), true),
        (wide(Op::LoadConst, 1, 0), false),
        (wide(Op::LoadConst, 1, 1), true),
        (wide(Op::LoadConst, 1, 2), true),
        (wide(Op::LoadGlobal, 1, 0), true),
        (wide(Op::MakeFunction, 1, 0), true),
    ] {
        for (op, jumps) in [(Op::JumpIfTrue, truth), (Op::JumpIfFalse, !truth)] {
            let load = vec![
                load,
                wide(op, 1, 2),
                wide(Op::LoadInt, 1, 0),
                wide(Op::Jump, 0, 1),
                wide(Op::LoadInt, 1, 1),
            ];
            let expected = if jumps { "1\n" } else { "0\n" };
            assert_prints(&print_after(load, 1, constants()), expected);
        }
    }
}

#[test]
fn globals_can_change() {
    let print_int = |value| {
        [
            wide(Op::LoadGlobal, 0, 0),
            wide(Op::LoadInt, 1, value),
            abc(Op::Call, 0, 0, 1),
        ]
    };
    let mut instructions = print_int(1).to_vec();
    instructions.extend([wide(Op::LoadInt, 0, 3), wide(Op::StoreGlobal, 0, 0)]);
    instructions.extend(print_int(2));
    instructions.push(abc(Op::Return, 0, 0, 0));
    let (result, output) = run(&program(&["print"], vec![], vec![module(2, instructions)]));
    assert_eq!(output, "1\n");
    let error = python_error(result);
    assert_eq!(error.kind, Some(ErrorKind::TypeError));
    assert_eq!(error.message, "'int' object is not callable");
}

#[test]
fn missing_name() {
    let body = vec![wide(Op::LoadGlobal, 0, 0), abc(Op::Return, 0, 0, 0)];
    assert_raises(
        &program(&["nope"], vec![], vec![module(1, body)]),
        ErrorKind::NameError,
        "name 'nope' is not defined",
    );
}

#[test]
fn missing_built_in() {
    let body = vec![wide(Op::LoadGlobal, 0, 0), abc(Op::Return, 0, 0, 0)];
    assert_raises(
        &program(&["eval"], vec![], vec![module(1, body)]),
        ErrorKind::NotImplementedError,
        "the built-in name 'eval' is not supported yet",
    );
}

#[test]
fn unset_local() {
    let body = vec![abc(Op::CheckLocal, 0, 0, 0), abc(Op::Return, 0, 0, 0)];
    assert_raises(
        &call_function(function("f", 0, &["x"], 1, body), 0),
        ErrorKind::UnboundLocalError,
        "cannot access local variable 'x' where it is not associated with a value",
    );
    let body = vec![abc(Op::CheckLocal, 0, 0, 0), abc(Op::Return, 0, 0, 0)];
    let set = call_function(function("f", 1, &["x"], 1, body), 1);
    assert_eq!(run(&set).0, Ok(()));
}

fn function_with(names: &[&str]) -> Function {
    let parameters = u16::try_from(names.len()).unwrap();
    let body = vec![wide(Op::LoadSpecial, 0, NONE), abc(Op::Return, 0, 0, 0)];
    function("f", parameters, names, parameters.max(1), body)
}

#[test]
fn too_few_arguments() {
    for (names, arguments, message) in [
        (
            &["a", "b"][..],
            1,
            "f() missing 1 required positional argument: 'b'",
        ),
        (
            &["a", "b"],
            0,
            "f() missing 2 required positional arguments: 'a' and 'b'",
        ),
        (
            &["a", "b", "c", "d"],
            1,
            "f() missing 3 required positional arguments: 'b', 'c', and 'd'",
        ),
    ] {
        let call = call_function(function_with(names), arguments);
        assert_raises(&call, ErrorKind::TypeError, message);
    }
}

#[test]
fn too_many_arguments() {
    for (names, arguments, message) in [
        (
            &[][..],
            2,
            "f() takes 0 positional arguments but 2 were given",
        ),
        (&[], 1, "f() takes 0 positional arguments but 1 was given"),
        (
            &["a"],
            2,
            "f() takes 1 positional argument but 2 were given",
        ),
    ] {
        let call = call_function(function_with(names), arguments);
        assert_raises(&call, ErrorKind::TypeError, message);
    }
}

/// Valid programs never do this, but the load checks do not exclude it.
#[test]
fn patterns_check_operands_before_overwriting_them() {
    for (instruction, names, message) in [
        (
            abc(Op::MatchClass, 1, 0, 0),
            wide(Op::LoadInt, 2, 1),
            "class pattern keywords must be a tuple",
        ),
        (
            abc(Op::MatchClass, 0, 0, 1),
            abc(Op::BuildTuple, 2, 0, 1),
            "class pattern keywords must be strings",
        ),
        (
            abc(Op::MatchClass, 2, 0, 0),
            wide(Op::LoadInt, 0, 1),
            "a value of type 'unset' cannot be used",
        ),
        (
            abc(Op::MatchKeys, 2, 0, 2),
            wide(Op::LoadInt, 2, 3),
            "mapping pattern keys must be a tuple",
        ),
    ] {
        let main = module(
            3,
            vec![
                wide(Op::LoadInt, 0, 1),
                wide(Op::LoadGlobal, 1, 0),
                names,
                instruction,
                abc(Op::Return, 0, 0, 0),
            ],
        );
        assert_raises(
            &program(&["int"], vec![], vec![main]),
            ErrorKind::TypeError,
            message,
        );
    }
}

#[test]
fn unset_registers_raise_errors() {
    let unset = "a value of type 'unset' cannot be used";
    let take_one = || function_with(&["a"]);
    let body = |op, a, b, c| vec![abc(op, a, b, c), abc(Op::Return, 0, 0, 0)];
    let mut cases = vec![
        (vec![abc(Op::Return, 0, 0, 0)], unset),
        (body(Op::Move, 0, 1, 0), unset),
        (body(Op::Raise, 0, 1, 0), unset),
        (body(Op::Raise, 0, 2, 0), unset),
        (body(Op::CheckExc, 0, 0, 1), unset),
        (body(Op::BindSpecial, 0, 0, 0), unset),
        (body(Op::ExcInfo, 0, 2, 0), unset),
        (
            vec![
                wide(Op::LoadInt, 1, 0),
                abc(Op::ExcInfo, 0, 1, 0),
                abc(Op::Return, 0, 0, 0),
            ],
            "expected an exception",
        ),
        (body(Op::GetLen, 0, 1, 0), unset),
        (body(Op::MatchSequence, 0, 1, 0), unset),
        (body(Op::MatchMapping, 0, 1, 0), unset),
        (body(Op::MatchKeys, 0, 0, 1), unset),
        (body(Op::Not, 0, 1, 0), unset),
        (
            vec![wide(Op::JumpIfTrue, 0, 0), abc(Op::Return, 0, 0, 0)],
            unset,
        ),
        (
            vec![wide(Op::JumpIfFalse, 0, 0), abc(Op::Return, 0, 0, 0)],
            unset,
        ),
        (
            vec![wide(Op::StoreGlobal, 0, 1), abc(Op::Return, 0, 0, 0)],
            unset,
        ),
        (
            body(Op::Neg, 0, 1, 0),
            "bad operand type for unary -: 'unset'",
        ),
        (body(Op::Call, 0, 1, 0), "'unset' object is not callable"),
        (
            vec![
                wide(Op::LoadGlobal, 0, 0),
                abc(Op::Call, 0, 0, 1),
                abc(Op::Return, 0, 0, 0),
            ],
            unset,
        ),
        (
            vec![
                wide(Op::MakeFunction, 0, 1),
                abc(Op::Call, 0, 0, 1),
                abc(Op::Return, 0, 0, 0),
            ],
            unset,
        ),
    ];
    for op in [
        Op::Add,
        Op::Sub,
        Op::Mul,
        Op::FloorDiv,
        Op::Mod,
        Op::Pow,
        Op::Eq,
        Op::Ne,
        Op::Lt,
        Op::Le,
        Op::Gt,
        Op::Ge,
    ] {
        cases.push((body(op, 0, 0, 1), unset));
        cases.push((
            vec![
                wide(Op::LoadInt, 0, 1),
                abc(op, 0, 0, 1),
                abc(Op::Return, 0, 0, 0),
            ],
            unset,
        ));
    }
    for (instructions, message) in cases {
        let name = format!("{instructions:?}");
        let functions = vec![module(3, instructions), take_one()];
        let error = python_error(run(&program(&["print", "x"], vec![], functions)).0);
        assert_eq!(error.kind, Some(ErrorKind::TypeError), "{name}");
        assert_eq!(error.message, message, "{name}");
    }
}

#[test]
fn unused_operands_are_ignored() {
    let instructions = vec![
        abc(Op::LoadSpecial, 0, 0, 0),
        abc(Op::Move, 0, 0, u16::MAX),
        abc(Op::Not, 0, 0, u16::MAX),
        abc(Op::CheckLocal, 0, u16::MAX, u16::MAX),
        wide(Op::Jump, u16::MAX, 0),
        abc(Op::Return, 0, u16::MAX, u16::MAX),
    ];
    let functions = vec![function("<module>", 0, &["x"], 1, instructions)];
    assert_eq!(run(&program(&[], vec![], functions)).0, Ok(()));
}

/// `a` of the jump is no register, so nothing may write there.
#[test]
fn a_call_with_a_star_stores_its_result_in_its_own_register() {
    let instructions = vec![
        wide(Op::LoadGlobal, 2, 1),
        wide(Op::LoadConst, 4, 0),
        abc(Op::BuildTuple, 3, 4, 1),
        abc(Op::CallSpread, 1, 2, 0),
        wide(Op::Jump, 60_000, 0),
        wide(Op::LoadGlobal, 0, 0),
        abc(Op::Call, 0, 0, 1),
        abc(Op::Return, 0, 0, 0),
    ];
    let length = program(
        &["print", "len"],
        vec![text("abc")],
        vec![module(5, instructions)],
    );
    assert_prints(&length, "3\n");
}

#[test]
fn endless_recursion() {
    let thread = thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(|| python_error(run(&recurse_forever()).0))
        .unwrap();
    let error = thread.join().unwrap();
    assert_eq!(error.kind, Some(ErrorKind::RecursionError));
    assert_eq!(error.message, "maximum recursion depth exceeded");
    // The module and 999 calls, as in CPython.
    assert_eq!(error.traceback.len(), 1000);
    assert_eq!(
        error.to_string(),
        "Traceback (most recent call last):\n  \
           File \"app.py\", line 1, in <module>\n  \
           File \"app.py\", line 1, in f\n  \
           File \"app.py\", line 1, in f\n  \
           File \"app.py\", line 1, in f\n  \
           [Previous line repeated 996 more times]\n\
         RecursionError: maximum recursion depth exceeded"
    );
}

/// `def f(n): return 0 if n == 0 else 1 + f(n - 1)`, then `f(n)`
fn count_down(n: i32) -> VerifiedProgram {
    let body = vec![
        wide(Op::LoadInt, 1, 0),
        abc(Op::Eq, 2, 0, 1),
        wide(Op::JumpIfFalse, 2, 1),
        abc(Op::Return, 1, 0, 0),
        wide(Op::LoadInt, 1, 1),
        wide(Op::LoadGlobal, 2, 0),
        abc(Op::Sub, 3, 0, 1),
        abc(Op::Call, 2, 2, 1),
        abc(Op::Add, 1, 1, 2),
        abc(Op::Return, 1, 0, 0),
    ];
    let functions = vec![
        module(
            3,
            vec![
                wide(Op::MakeFunction, 0, 1),
                wide(Op::StoreGlobal, 0, 0),
                wide(Op::LoadGlobal, 0, 1),
                wide(Op::LoadGlobal, 1, 0),
                wide(Op::LoadInt, 2, n),
                abc(Op::Call, 1, 1, 1),
                abc(Op::Call, 0, 0, 1),
                abc(Op::Return, 0, 0, 0),
            ],
        ),
        function("f", 1, &["n"], 4, body),
    ];
    program(&["f", "print"], vec![], functions)
}

/// The largest working `n` is 998 in `CPython` 3.12.
#[test]
fn recursion_limit_matches_cpython() {
    assert_prints(&count_down(998), "998\n");
    let error = python_error(run(&count_down(999)).0);
    assert_eq!(error.kind, Some(ErrorKind::RecursionError));
}

#[test]
fn recursion_limit_can_change() {
    for (limit, works) in [(3, true), (2, false)] {
        let mut engine = Engine::builder()
            .output(io::sink())
            .recursion_limit(limit)
            .build();
        assert_eq!(engine.run(&count_down(1)).is_ok(), works);
    }
    let mut engine = Engine::builder().recursion_limit(0).build();
    let error = python_error(engine.run(&count_down(1)));
    assert_eq!(error.kind, Some(ErrorKind::RecursionError));
    assert_eq!(error.traceback, []);
}

#[test]
fn the_host_can_reduce_the_rust_stack_allowance() {
    // Formatting a list can re-enter Python through an element's __repr__.
    let code = print_after(vec![abc(Op::BuildList, 1, 1, 0)], 1, vec![]);
    let mut vm = Engine::builder().rust_stack_limit(0).build();
    let error = python_error(vm.run(&code));
    assert_eq!(error.kind, Some(ErrorKind::RecursionError));
    // Plain bytecode still runs after hitting the guard.
    vm.run(&set_global(7)).unwrap();
    let mut other = Engine::builder()
        .output(io::sink())
        .rust_stack_limit(usize::MAX)
        .build();
    other.run(&code).unwrap();
}

/// Both functions have the most registers there can be, so the stack must grow.
#[test]
fn the_stack_grows_for_large_frames() {
    // Under Miri, this is still larger than the first stack.
    let registers = if cfg!(miri) { 1500 } else { u16::MAX };
    let last = registers - 1;
    let body = vec![abc(Op::Move, last, 0, 0), abc(Op::Return, last, 0, 0)];
    let instructions = vec![
        wide(Op::LoadInt, 1, 7),
        wide(Op::MakeFunction, last - 1, 1),
        abc(Op::Move, last, 1, 0),
        abc(Op::Call, 2, last - 1, 1),
        wide(Op::LoadGlobal, 0, 0),
        abc(Op::Call, 0, 0, 2),
        // There is no register after this one, and the call has no arguments.
        wide(Op::MakeFunction, last, 2),
        abc(Op::Call, 1, last, 0),
        wide(Op::LoadGlobal, 0, 0),
        abc(Op::Call, 0, 0, 1),
        abc(Op::Return, 0, 0, 0),
    ];
    let no_arguments = vec![wide(Op::LoadInt, 0, 9), abc(Op::Return, 0, 0, 0)];
    let functions = vec![
        module(registers, instructions),
        function("f", 1, &["a"], registers, body),
        function("g", 0, &[], 1, no_arguments),
    ];
    assert_prints(&program(&["print"], vec![], functions), "7 7\n9\n");
}

#[test]
fn traceback_has_lines() {
    let zero_division = vec![
        wide(Op::LoadInt, 0, 0),
        abc(Op::FloorDiv, 0, 0, 0),
        abc(Op::Return, 0, 0, 0),
    ];
    let mut f = function("f", 0, &[], 1, zero_division);
    f.lines = vec![
        LineEntry { start: 0, line: 1 },
        LineEntry { start: 1, line: 2 },
        LineEntry { start: 2, line: 9 },
    ];
    let mut main = module(
        1,
        vec![
            wide(Op::MakeFunction, 0, 1),
            abc(Op::Call, 0, 0, 0),
            abc(Op::Return, 0, 0, 0),
        ],
    );
    main.lines = vec![
        LineEntry { start: 0, line: 1 },
        LineEntry { start: 1, line: 3 },
        LineEntry { start: 2, line: 8 },
    ];
    let error = python_error(run(&program(&[], vec![], vec![main, f])).0);
    let entry = |line, function: &str| TraceEntry {
        file: "app.py".to_owned(),
        line,
        function: function.to_owned(),
    };
    assert_eq!(error.traceback, [entry(3, "<module>"), entry(2, "f")]);
    assert_eq!(
        error.to_string(),
        "Traceback (most recent call last):\n  \
           File \"app.py\", line 3, in <module>\n  \
           File \"app.py\", line 2, in f\n\
         ZeroDivisionError: integer division or modulo by zero"
    );
}

#[test]
fn stop_from_another_thread() {
    let (mut engine, _) = engine();
    let handle = engine.stop_handle();
    let stopper = thread::spawn(move || {
        thread::sleep(Duration::from_millis(20));
        let requested = Instant::now();
        handle.stop();
        requested
    });
    let result = engine.run(&endless_loop());
    let end = Instant::now();
    assert_eq!(result, Err(RunError::Stopped));
    let requested = stopper.join().unwrap();
    assert!(end.saturating_duration_since(requested) < Duration::from_secs(1));
}

/// This also stops programs without loops and calls.
#[test]
fn stop_before_run() {
    let (mut engine, output) = engine();
    let hi = print_after(vec![wide(Op::LoadConst, 1, 0)], 1, vec![text("hi")]);
    let nothing = program(
        &[],
        vec![],
        vec![module(
            1,
            vec![wide(Op::LoadInt, 0, 1), abc(Op::Return, 0, 0, 0)],
        )],
    );
    for (program, expected) in [(&hi, "hi\n"), (&nothing, "")] {
        engine.stop_handle().stop();
        assert_eq!(engine.run(program), Err(RunError::Stopped));
        assert_eq!(output.take(), "");
        assert_eq!(engine.run(program), Ok(()));
        assert_eq!(output.take(), expected);
    }
}

/// Requests a stop in each write, and fails if there is an error.
struct StoppingWriter {
    handle: Arc<OnceLock<StopHandle>>,
    error: MakeError,
}

impl Write for StoppingWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.handle.get().unwrap().stop();
        (self.error)().map_or(Ok(bytes.len()), Err)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Returns the error of a program whose last action requests a stop. Then it runs
/// another program, which must not notice.
fn stop_in_the_last_print(error: MakeError) -> RunError {
    let handle = Arc::new(OnceLock::new());
    let output = StoppingWriter {
        handle: Arc::clone(&handle),
        error,
    };
    let mut engine = Engine::builder().output(output).build();
    handle.set(engine.stop_handle()).unwrap();
    let error = engine.run(&print_after(vec![], 0, vec![])).unwrap_err();
    assert_eq!(engine.run(&set_global(5)), Ok(()));
    error
}

#[test]
fn a_stop_at_the_end_does_not_reach_the_next_program() {
    assert_eq!(stop_in_the_last_print(|| None), RunError::Stopped);
}

/// The error came first, so the host gets the error.
#[test]
fn an_error_uses_up_the_stop_request() {
    let error = stop_in_the_last_print(|| Some(io::Error::from_raw_os_error(28)));
    let error = python_error(Err(error));
    assert_eq!(error.kind, Some(ErrorKind::OSError));
}

#[test]
fn engine_works_after_an_error() {
    let (mut engine, output) = engine();
    let error = python_error(engine.run(&recurse_forever()));
    assert_eq!(error.kind, Some(ErrorKind::RecursionError));
    assert_eq!(engine.run(&fib(FIB.0)), Ok(()));
    assert_eq!(output.take(), FIB.1);
}

fn set_global(value: i32) -> VerifiedProgram {
    let body = vec![
        wide(Op::LoadInt, 0, value),
        wide(Op::StoreGlobal, 0, 1),
        abc(Op::Return, 0, 0, 0),
    ];
    program(&["unused", "x"], vec![], vec![module(1, body)])
}

fn print_global() -> VerifiedProgram {
    let body = vec![
        wide(Op::LoadGlobal, 0, 1),
        wide(Op::LoadGlobal, 1, 0),
        abc(Op::Call, 0, 0, 1),
        abc(Op::Return, 0, 0, 0),
    ];
    program(&["x", "print"], vec![], vec![module(2, body)])
}

#[test]
fn second_run_sees_earlier_globals() {
    let (mut engine, output) = engine();
    assert_eq!(engine.run(&set_global(5)), Ok(()));
    assert_eq!(engine.run(&print_global()), Ok(()));
    assert_eq!(output.take(), "5\n");
}

#[test]
fn functions_of_an_earlier_run_still_work() {
    let (mut engine, output) = engine();
    assert_eq!(engine.run(&fib(3)), Ok(()));
    // This program has its own constants and functions at the same indexes.
    let body = vec![
        wide(Op::LoadGlobal, 0, 0),
        wide(Op::LoadConst, 1, 0),
        wide(Op::LoadGlobal, 2, 1),
        wide(Op::LoadInt, 3, 5),
        abc(Op::Call, 2, 2, 1),
        abc(Op::Call, 0, 0, 2),
        abc(Op::Return, 0, 0, 0),
    ];
    let functions = vec![module(4, body), function_with(&[])];
    let program = program(&["print", "fib"], vec![text("fib")], functions);
    assert_eq!(engine.run(&program), Ok(()));
    assert_eq!(output.take(), "2\nfib 5\n");
}

#[test]
fn two_engines_share_nothing() {
    let (mut first, first_output) = engine();
    let (mut second, second_output) = engine();
    assert_eq!(first.run(&set_global(5)), Ok(()));
    let error = python_error(second.run(&print_global()));
    assert_eq!(error.message, "name 'x' is not defined");
    assert_eq!(second.run(&set_global(6)), Ok(()));
    assert_eq!(first.run(&print_global()), Ok(()));
    assert_eq!(second.run(&print_global()), Ok(()));
    assert_eq!(first_output.take(), "5\n");
    assert_eq!(second_output.take(), "6\n");
    first.stop_handle().stop();
    assert_eq!(second.run(&fib(3)), Ok(()));
}

/// Both engines load the same program, but their objects have the attribute `a` at different
/// places. What the instructions of one engine remember must not reach the other one.
#[test]
fn two_engines_with_one_program_share_no_caches() {
    let read = Function {
        sites: vec![0],
        ..function(
            "read",
            1,
            &["object"],
            2,
            vec![abc(Op::GetAttr, 1, 0, 0), abc(Op::Return, 1, 0, 0)],
        )
    };
    let main = vec![
        // class C: pass
        wide(Op::MakeFunction, 0, 2),
        wide(Op::LoadConst, 1, 0),
        wide(Op::LoadConst, 2, 1),
        abc(Op::MakeClass, 0, 0, 0),
        abc(Op::Call, 0, 0, 0),
        // if x: object.b = 7
        wide(Op::LoadGlobal, 1, 1),
        wide(Op::JumpIfFalse, 1, 2),
        wide(Op::LoadInt, 2, 7),
        abc(Op::SetAttr, 0, 2, 0),
        // object.a = x
        abc(Op::SetAttr, 0, 1, 1),
        // read(object); print(read(object))
        wide(Op::MakeFunction, 1, 1),
        abc(Op::Move, 2, 1, 0),
        abc(Op::Move, 3, 0, 0),
        abc(Op::Call, 2, 2, 1),
        abc(Op::Move, 2, 1, 0),
        abc(Op::Move, 3, 0, 0),
        abc(Op::Call, 2, 2, 1),
        wide(Op::LoadGlobal, 1, 0),
        abc(Op::Call, 1, 1, 1),
        abc(Op::Return, 1, 0, 0),
    ];
    let main = Function {
        sites: vec![1, 0],
        ..module(4, main)
    };
    let body = vec![wide(Op::LoadInt, 0, 0), abc(Op::Return, 0, 0, 0)];
    let shared = Program {
        file_name: "app.py".to_owned(),
        globals: ["print", "x"].map(str::to_owned).to_vec(),
        names: ["a", "b"].map(str::to_owned).to_vec(),
        constants: vec![text("C"), Constant::Tuple(vec![])],
        functions: vec![main, read, function("C", 1, &["namespace"], 1, body)],
    };
    let shared = kringel_bytecode::load(&shared.to_bytes()).unwrap();
    let mut engines = [engine(), engine()];
    for (value, (engine, _)) in (0..).zip(&mut engines) {
        assert_eq!(engine.run(&set_global(value)), Ok(()));
    }
    for _ in 0..3 {
        for (engine, _) in &mut engines {
            assert_eq!(engine.run(&shared), Ok(()));
        }
    }
    let [first, second] = engines.map(|(_, output)| output.take());
    assert_eq!(
        [first.as_str(), second.as_str()],
        ["0\n0\n0\n", "1\n1\n1\n"]
    );
}

#[test]
fn engine_moves_between_threads() {
    fn assert_send<T: Send>() {}
    fn assert_sync<T: Sync>() {}
    assert_send::<Engine>();
    assert_send::<StopHandle>();
    assert_sync::<StopHandle>();

    let (mut engine, output) = engine();
    assert_eq!(engine.run(&fib(3)), Ok(()));
    let moved = thread::spawn(move || {
        assert_eq!(engine.run(&fib(FIB.0)), Ok(()));
        engine
    });
    let mut engine = moved.join().unwrap();
    assert_eq!(engine.run(&fib(4)), Ok(()));
    assert_eq!(output.take(), format!("2\n{}3\n", FIB.1));
}

type MakeError = fn() -> Option<io::Error>;

/// Records every call, and fails with `error` if there is one.
struct Writer {
    writes: Arc<Mutex<Vec<Vec<u8>>>>,
    error: MakeError,
}

impl Write for Writer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if let Some(error) = (self.error)() {
            return Err(error);
        }
        self.writes.lock().unwrap().push(bytes.to_vec());
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn print_writes_a_line_at_once() {
    let writes = Arc::default();
    let output = Writer {
        writes: Arc::clone(&writes),
        error: || None,
    };
    let load = vec![wide(Op::LoadInt, 1, 1), wide(Op::LoadInt, 2, 2)];
    let mut engine = Engine::builder().output(output).build();
    assert_eq!(engine.run(&print_after(load, 2, vec![])), Ok(()));
    assert_eq!(*writes.lock().unwrap(), [b"1 2\n"]);
}

/// Other systems have other numbers for these errors.
#[test]
#[cfg(unix)]
fn failed_writes_raise_errors() {
    let cases: [(MakeError, _, _); 3] = [
        (
            || Some(io::Error::from_raw_os_error(32)),
            ErrorKind::BrokenPipeError,
            "[Errno 32] Broken pipe",
        ),
        (
            || Some(io::Error::from_raw_os_error(28)),
            ErrorKind::OSError,
            "[Errno 28] No space left on device",
        ),
        (
            || Some(io::Error::other("the disk is on fire")),
            ErrorKind::OSError,
            "the disk is on fire",
        ),
    ];
    for (error, kind, message) in cases {
        let output = Writer {
            writes: Arc::default(),
            error,
        };
        let mut engine = Engine::builder().output(output).build();
        let error = python_error(engine.run(&print_after(vec![], 0, vec![])));
        assert_eq!((error.kind, error.message.as_str()), (Some(kind), message));
    }
}

/// The engine cannot remove its frames when the writer panics.
#[test]
fn a_panic_in_the_output_leaves_no_frames() {
    let output = Writer {
        writes: Arc::default(),
        error: || panic!("the writer is broken"),
    };
    // There is room for the module body, but not for a frame that is left over.
    let mut engine = Engine::builder().output(output).recursion_limit(1).build();
    let print = print_after(vec![], 0, vec![]);
    let nothing = vec![wide(Op::LoadSpecial, 0, NONE), abc(Op::Return, 0, 0, 0)];
    let nothing = program(&[], vec![], vec![module(1, nothing)]);
    for _ in 0..2 {
        let result = panic::catch_unwind(AssertUnwindSafe(|| engine.run(&print)));
        assert!(result.is_err());
        assert_eq!(engine.run(&nothing), Ok(()));
    }
}

#[test]
fn simple_constants_are_loaded() {
    let load = (0..3)
        .map(|index: u16| wide(Op::LoadConst, index + 1, index.into()))
        .collect();
    let constants = vec![Constant::None, Constant::False, Constant::True];
    assert_prints(&print_after(load, 3, constants), "None False True\n");
}

/// The registers of the function in `every_instruction_survives_every_operand`: one value of
/// each kind that an instruction treats in its own way. The last registers stay unset.
fn one_of_each_kind() -> Vec<Instruction> {
    vec![
        wide(Op::LoadInt, 1, 1),
        wide(Op::LoadConst, 2, 0),
        wide(Op::LoadConst, 3, 1),
        abc(Op::BuildList, 4, 1, 2),
        abc(Op::BuildDict, 5, 2, 1),
        abc(Op::BuildSet, 6, 1, 1),
        wide(Op::MakeFunction, 7, 2),
        abc(Op::MakeCell, 8, 0, 0),
        // It has a list of its own, because a list that takes in its own iterator never ends.
        abc(Op::BuildList, 9, 1, 2),
        abc(Op::GetIter, 9, 9, 0),
        wide(Op::LoadGlobal, 10, 1),
    ]
}

/// A damaged file can pass anything to an instruction, as long as the numbers in it are
/// inside their tables. Each instruction then works or raises a Python error.
///
/// Every test below takes one part of the instructions, so that Miri can run them at once.
#[track_caller]
fn instructions_survive_every_operand(part: usize) {
    const PARTS: usize = 4;
    const REGISTERS: u16 = 13;
    let operands = || (0..REGISTERS).step_by(if cfg!(miri) { 6 } else { 1 });
    let mut runs = 0_u32;
    // Each operand combination is a distinct program. Keep exercising dispatch
    // after the first batch without retaining all the programs in this shard.
    let (mut engine, mut output) = engine();
    for &op in Op::ALL.iter().skip(part).step_by(PARTS) {
        let all = operands()
            .flat_map(|a| operands().map(move |b| (a, b)))
            .flat_map(|(a, b)| operands().map(move |c| (a, b, c)));
        // Miri is slow, so it sees only every pair of two operands.
        for (a, b, c) in all.filter(|(a, b, c)| !cfg!(miri) || (a + b + c) % 18 == 0) {
            // If `b` is no register, then `c` is a part of a number. Only 0 is in range.
            let mut body = one_of_each_kind();
            body.push(abc(op, a, b, c));
            match op {
                Op::ForIter => body.push(wide(Op::Jump, 0, 0)),
                Op::CallKeywords => body.push(wide(Op::KeywordNames, 0, 2)),
                _ => {}
            }
            body.push(abc(Op::Return, a, 0, 0));
            // With one parameter, this can be a class body too.
            let mut damaged = function("f", 1, &["a", "b"], REGISTERS, body);
            damaged.sites = vec![0];
            let inner = function("g", 1, &["x"], 1, vec![abc(Op::Return, 0, 0, 0)]);
            for namespace in [Op::LoadInt, Op::BuildDict] {
                let argument = match namespace {
                    Op::LoadInt => wide(namespace, 1, 5),
                    _ => abc(namespace, 1, 0, 0),
                };
                let main = vec![
                    wide(Op::MakeFunction, 0, 1),
                    argument,
                    abc(Op::Call, 0, 0, 1),
                    abc(Op::Return, 0, 0, 0),
                ];
                let constants = vec![
                    text("k"),
                    Constant::Tuple(vec![0, 0]),
                    Constant::Tuple(vec![0]),
                ];
                let program = Program {
                    file_name: "app.py".to_owned(),
                    globals: vec!["x".to_owned(), "print".to_owned()],
                    names: vec!["k".to_owned()],
                    constants,
                    functions: vec![module(2, main), damaged.clone(), inner.clone()],
                };
                let Ok(program) = program.verify() else {
                    break;
                };
                let mut result = engine.run(&program);
                if result == Err(RunError::Limit(kringel_vm::Limit::Programs)) {
                    (engine, output) = self::engine();
                    result = engine.run(&program);
                }
                assert!(matches!(result, Ok(()) | Err(RunError::Python(_))));
                output.take();
                runs += 1;
                if !matches!(
                    op,
                    Op::LoadNamespace | Op::StoreNamespace | Op::DeleteNamespace
                ) {
                    break;
                }
            }
        }
    }
    assert!(runs > if cfg!(miri) { 75 } else { 12_500 }, "{runs}");
}

#[test]
fn every_instruction_survives_every_operand_1() {
    instructions_survive_every_operand(0);
}

#[test]
fn every_instruction_survives_every_operand_2() {
    instructions_survive_every_operand(1);
}

#[test]
fn every_instruction_survives_every_operand_3() {
    instructions_survive_every_operand(2);
}

#[test]
fn every_instruction_survives_every_operand_4() {
    instructions_survive_every_operand(3);
}

/// These numbers do not fit together only in a damaged file.
#[test]
fn wrong_parts_of_functions_and_classes_raise_errors() {
    let free = |instructions| {
        let mut inner = function("f", 0, &[], 2, vec![abc(Op::LoadCell, 0, 1, 0)]);
        inner.instructions.push(abc(Op::Return, 0, 0, 0));
        inner.first_free = 1;
        inner.free = vec!["outer".to_owned()];
        let mut body = vec![
            wide(Op::MakeFunction, 0, 1),
            wide(Op::LoadInt, 1, 1),
            abc(Op::MakeCell, 2, 0, 0),
            abc(Op::MakeCell, 3, 0, 0),
        ];
        body.extend::<Vec<_>>(instructions);
        body.extend([abc(Op::Call, 0, 0, 0), abc(Op::Return, 0, 0, 0)]);
        program(&[], vec![], vec![module(5, body), inner])
    };
    let type_error = |program: &VerifiedProgram, message| {
        assert_raises(program, ErrorKind::TypeError, message);
    };
    type_error(&free(vec![]), "f() needs 1 cells, but it has 0");
    type_error(
        &free(vec![abc(Op::SetClosure, 0, 2, 2)]),
        "the program gives 2 cells to a function that needs 1",
    );
    type_error(
        &free(vec![abc(Op::SetClosure, 0, 1, 1)]),
        "the program needs a cell here, not 'int'",
    );
    type_error(
        &free(vec![abc(Op::SetClosure, 0, 4, 1)]),
        "a value of type 'unset' cannot be used",
    );
    assert_raises(
        &free(vec![abc(Op::SetClosure, 0, 2, 1)]),
        ErrorKind::NameError,
        "cannot access free variable 'outer' where it is not associated with a value in \
         enclosing scope",
    );
}

/// The file format has all bits of a float, but only some of them can be a value.
#[test]
fn any_bits_can_be_a_float_constant() {
    for bits in [
        0,
        1 << 63,
        u64::MAX,
        0x7ff8 << 48,
        0xfffc << 48,
        0x7ff0 << 48,
    ] {
        let load = vec![wide(Op::LoadConst, 0, 0), abc(Op::Eq, 1, 0, 0)];
        let is_equal = !f64::from_bits(bits).is_nan();
        assert_prints(
            &print_after(load, 1, vec![Constant::Float(bits)]),
            if is_equal { "True\n" } else { "False\n" },
        );
    }
}

/// Written out, this constant has two to the power of 60 items.
#[test]
fn tuple_constants_share_their_items() {
    let mut constants = vec![Constant::Tuple(vec![])];
    constants.extend((0..60).map(|index| Constant::Tuple(vec![index, index])));
    let load = vec![
        wide(Op::LoadConst, 1, 60),
        abc(Op::Unpack, 1, 1, 2),
        abc(Op::Is, 2, 1, 2),
        abc(Op::Move, 1, 2, 0),
    ];
    assert_prints(&print_after(load, 2, constants), "True True\n");
}

/// `CPython` rejects the same name twice, but the file format does not. The first one gets
/// the keyword.
#[test]
fn parameters_with_the_same_name_do_no_harm() {
    let body = vec![abc(Op::BuildTuple, 0, 0, 2), abc(Op::Return, 0, 0, 0)];
    let twice = function("f", 2, &["a", "a"], 2, body);
    let main = vec![
        wide(Op::MakeFunction, 0, 1),
        wide(Op::LoadInt, 1, 1),
        wide(Op::LoadInt, 2, 2),
        abc(Op::CallKeywords, 0, 0, 2),
        wide(Op::KeywordNames, 0, 1),
        abc(Op::Return, 0, 0, 0),
    ];
    let names = vec![text("a"), Constant::Tuple(vec![0, 0])];
    assert_raises(
        &program(&[], names, vec![module(3, main), twice]),
        ErrorKind::TypeError,
        "f() got multiple values for argument 'a'",
    );
}

/// A stop during a handler must bypass cleanup. A later run keeps the
/// global, but a bare raise cannot see the earlier exception.
#[test]
fn a_stop_or_host_panic_in_a_handler_allows_a_fresh_run() {
    let mut body = module(
        2,
        vec![
            wide(Op::LoadInt, 0, 17),
            wide(Op::StoreGlobal, 0, 0),
            abc(Op::RaiseAssertion, 0, 0, 0),
            wide(Op::LoadGlobal, 0, 1),
            abc(Op::Call, 0, 0, 0),
            abc(Op::Return, 0, 0, 0),
            wide(Op::LoadInt, 0, 0),
            wide(Op::StoreGlobal, 0, 0),
            abc(Op::Return, 0, 0, 0),
        ],
    );
    body.handlers = vec![
        kringel_bytecode::ExceptionHandler {
            start: 2,
            end: 3,
            target: 3,
            exc: 1,
            keep: 0,
        },
        kringel_bytecode::ExceptionHandler {
            start: 3,
            end: 5,
            target: 6,
            exc: 1,
            keep: 0,
        },
    ];
    let interrupted = program(&["x", "print"], vec![], vec![body]);
    let again = program(
        &["x"],
        vec![],
        vec![module(
            2,
            vec![
                wide(Op::LoadGlobal, 0, 0),
                wide(Op::LoadInt, 1, 17),
                abc(Op::Eq, 0, 0, 1),
                wide(Op::JumpIfTrue, 0, 1),
                abc(Op::RaiseAssertion, 0, 0, 0),
                abc(Op::Raise, 0, 0, 0),
                abc(Op::Return, 0, 0, 0),
            ],
        )],
    );
    let handle = Arc::new(OnceLock::new());
    let mut stopped = Engine::builder()
        .output(StoppingWriter {
            handle: Arc::clone(&handle),
            error: || None,
        })
        .build();
    handle.set(stopped.stop_handle()).unwrap();
    assert_eq!(stopped.run(&interrupted), Err(RunError::Stopped));
    let mut panicked = Engine::builder()
        .output(Writer {
            writes: Arc::default(),
            error: || panic!("output failed"),
        })
        .build();
    assert!(panic::catch_unwind(AssertUnwindSafe(|| panicked.run(&interrupted))).is_err());
    for engine in [&mut stopped, &mut panicked] {
        let error = python_error(engine.run(&again));
        assert_eq!(error.kind, Some(ErrorKind::RuntimeError));
        assert_eq!(error.chain, []);
    }
}

#[test]
fn an_empty_cleanup_slot_cannot_reraise() {
    // The verified join admits either slot value. This path pushes None.
    let mut body = module(
        1,
        vec![
            wide(Op::LoadInt, 0, 1),
            abc(Op::PushNoExc, 0, 0, 0),
            abc(Op::Reraise, 0, 0, 0),
            abc(Op::Return, 0, 0, 0),
        ],
    );
    body.handlers.push(kringel_bytecode::ExceptionHandler {
        start: 0,
        end: 1,
        target: 2,
        exc: 0,
        keep: 0,
    });
    let code = program(&[], vec![], vec![body]);
    assert_raises(
        &code,
        ErrorKind::RuntimeError,
        "No active exception to reraise",
    );
}

/// Suspend in a protected region and leave the generator in a global.
fn suspended_generator(last: Instruction) -> VerifiedProgram {
    let mut g = function(
        "generate",
        0,
        &[],
        4,
        vec![
            wide(Op::LoadInt, 0, 7),
            abc(Op::Yield, 0, 1, 0),
            abc(Op::Yield, 0, 1, 0),
            abc(Op::Return, 1, 0, 0),
            wide(Op::LoadGlobal, 2, 1),
            abc(Op::Move, 3, 0, 0),
            abc(Op::Call, 2, 2, 1),
            last,
            abc(Op::Return, 2, 0, 0),
        ],
    );
    g.kind = kringel_bytecode::FunctionKind::Generator;
    g.handlers.push(kringel_bytecode::ExceptionHandler {
        start: 1,
        end: 3,
        target: 4,
        exc: 1,
        keep: 0,
    });
    let main = module(
        2,
        vec![
            wide(Op::MakeFunction, 1, 1),
            abc(Op::Call, 1, 1, 0),
            wide(Op::StoreGlobal, 1, 0),
            wide(Op::LoadGlobal, 0, 2),
            abc(Op::Call, 0, 0, 1),
            abc(Op::Return, 0, 0, 0),
        ],
    );
    program(&["saved", "print", "next"], vec![], vec![main, g])
}

#[test]
fn a_stored_modules_suspended_cleanup_uses_its_own_globals_on_another_thread() {
    let output = Output::default();
    let mut vm = Engine::builder()
        .collect_always(true)
        .output(output.clone())
        .build();
    let handle = vm.register(kringel_vm::Module::new("tools")).unwrap();
    let bytes = suspended_generator(abc(Op::Reraise, 0, 0, 0)).to_bytes();
    let code = kringel_bytecode::load(&bytes).unwrap();
    vm.run_in(&handle, &code).unwrap();
    // Main shadows print. Only the module still sees the callable built-in.
    vm.run(&program(
        &["print"],
        vec![],
        vec![module(
            1,
            vec![
                wide(Op::LoadSpecial, 0, NONE),
                wide(Op::StoreGlobal, 0, 0),
                abc(Op::Return, 0, 0, 0),
            ],
        )],
    ))
    .unwrap();
    assert!(vm.get("saved").is_err());
    thread::spawn(move || {
        vm.collect().unwrap();
        vm.run_in(&handle, &code).unwrap();
        drop(handle);
        vm.collect().unwrap();
        vm.close().unwrap();
    })
    .join()
    .unwrap();
    assert_eq!(output.take(), "7\n7\n");
}

#[test]
fn generator_survives_another_run_and_closes_before_output_is_dropped() {
    let (mut vm, output) = engine();
    vm.run(&suspended_generator(abc(Op::Reraise, 0, 0, 0)))
        .unwrap();
    let again = program(
        &["saved", "print", "next"],
        vec![],
        vec![module(
            3,
            vec![
                wide(Op::LoadGlobal, 0, 1),
                wide(Op::LoadGlobal, 1, 2),
                wide(Op::LoadGlobal, 2, 0),
                abc(Op::Call, 1, 1, 1),
                abc(Op::Call, 0, 0, 1),
                abc(Op::Return, 0, 0, 0),
            ],
        )],
    );
    vm.run(&again).unwrap();
    assert_eq!(output.take(), "7\n");
    vm.close().unwrap();
    assert_eq!(output.take(), "7\n");

    let (mut vm, output) = engine();
    vm.run(&suspended_generator(abc(Op::RaiseAssertion, 0, 0, 0)))
        .unwrap();
    let failure = python_error(vm.close());
    assert_eq!(failure.kind, Some(ErrorKind::AssertionError));
    assert_eq!(output.take(), "7\n");
}

#[test]
fn generator_shutdown_can_be_interrupted_from_another_thread() {
    struct Signal(std::sync::mpsc::Sender<()>);
    impl Write for Signal {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            let _ = self.0.send(());
            Ok(data.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let (send, receive) = std::sync::mpsc::channel();
    let mut vm = Engine::builder().output(Signal(send)).build();
    vm.run(&suspended_generator(wide(Op::Jump, 0, -1))).unwrap();
    let handle = vm.stop_handle();
    let stopper = thread::spawn(move || {
        receive.recv().unwrap();
        handle.stop();
    });
    assert_eq!(vm.close(), Err(RunError::Stopped));
    stopper.join().unwrap();
}

#[test]
fn generator_stop_in_a_running_frame_releases_the_owner() {
    let handle = Arc::new(OnceLock::new());
    let mut vm = Engine::builder()
        .output(StoppingWriter {
            handle: Arc::clone(&handle),
            error: || None,
        })
        .build();
    handle.set(vm.stop_handle()).unwrap();
    let mut g = function(
        "g",
        0,
        &[],
        2,
        vec![
            wide(Op::LoadGlobal, 0, 1),
            abc(Op::Call, 0, 0, 0),
            abc(Op::Yield, 0, 1, 0),
            abc(Op::Return, 1, 0, 0),
        ],
    );
    g.kind = kringel_bytecode::FunctionKind::Generator;
    let main = module(
        2,
        vec![
            wide(Op::MakeFunction, 0, 1),
            abc(Op::Call, 0, 0, 0),
            wide(Op::StoreGlobal, 0, 0),
            abc(Op::ForIter, 1, 0, 0),
            wide(Op::Jump, 0, 0),
            abc(Op::Return, 0, 0, 0),
        ],
    );
    assert_eq!(
        vm.run(&program(&["saved", "print"], vec![], vec![main, g])),
        Err(RunError::Stopped)
    );
    let again = program(
        &["saved", "next"],
        vec![],
        vec![module(
            2,
            vec![
                wide(Op::LoadGlobal, 0, 1),
                wide(Op::LoadGlobal, 1, 0),
                abc(Op::Call, 0, 0, 1),
                abc(Op::Return, 0, 0, 0),
            ],
        )],
    );
    assert_eq!(
        python_error(vm.run(&again)).kind,
        Some(ErrorKind::StopIteration)
    );
    vm.close().unwrap();
}

#[test]
fn dropping_a_generator_engine_does_not_run_cleanup() {
    let (mut vm, output) = engine();
    vm.run(&suspended_generator(wide(Op::Jump, 0, -1))).unwrap();
    drop(vm);
    assert_eq!(output.take(), "");
}

#[test]
fn stored_delegation_survives_stack_growth_and_collection() {
    // The delegate yields None, then returns 42. The parent yields both.
    let mut child = function(
        "child",
        0,
        &[],
        1024,
        vec![
            wide(Op::LoadSpecial, 0, NONE),
            abc(Op::Yield, 0, 1, 0),
            wide(Op::LoadInt, 0, 42),
            abc(Op::Return, 0, 0, 0),
        ],
    );
    child.kind = kringel_bytecode::FunctionKind::Generator;
    let mut parent = function(
        "parent",
        0,
        &[],
        3,
        vec![
            wide(Op::MakeFunction, 0, 2),
            abc(Op::Call, 0, 0, 0),
            abc(Op::Delegate, 0, 0, 0),
            wide(Op::LoadSpecial, 1, NONE),
            abc(Op::Send, 2, 0, 1),
            wide(Op::Jump, 0, 2),
            abc(Op::Yield, 2, 1, 0),
            wide(Op::Jump, 0, -4),
            abc(Op::Yield, 2, 1, 0),
            abc(Op::Return, 1, 0, 0),
        ],
    );
    parent.kind = kringel_bytecode::FunctionKind::Generator;
    let main = module(
        3,
        vec![
            wide(Op::LoadGlobal, 0, 0),
            wide(Op::LoadGlobal, 1, 1),
            wide(Op::MakeFunction, 2, 1),
            abc(Op::Call, 2, 2, 0),
            abc(Op::Call, 1, 1, 1),
            abc(Op::Call, 0, 0, 1),
            abc(Op::Return, 0, 0, 0),
        ],
    );
    let code = program(&["print", "list"], vec![], vec![main, parent, child]);
    let output = Output::default();
    let mut vm = Engine::builder()
        .collect_always(true)
        .output(output.clone())
        .build();
    vm.run(&code).unwrap();
    assert_eq!(output.take(), "[None, 42]\n");
}

fn clear_saved(vm: &mut Engine) {
    vm.run(&program(
        &["saved"],
        vec![],
        vec![module(
            1,
            vec![
                wide(Op::LoadSpecial, 0, NONE),
                wide(Op::StoreGlobal, 0, 0),
                abc(Op::Return, 0, 0, 0),
            ],
        )],
    ))
    .unwrap();
}

#[test]
fn handles_keep_a_suspended_generator_alive_until_the_last_clone_drops() {
    let (mut vm, output) = engine();
    vm.run(&suspended_generator(abc(Op::Reraise, 0, 0, 0)))
        .unwrap();
    let saved = vm.get("saved").unwrap();
    let other = saved.clone();
    clear_saved(&mut vm);
    drop(saved);
    vm.collect().unwrap();
    assert_eq!(output.take(), "");
    thread::spawn(move || {
        assert!(other.belongs_to(&vm));
        drop(other);
        vm.collect().unwrap();
        assert_eq!(output.take(), "7\n");
        vm.collect().unwrap();
        vm.close().unwrap();
        assert_eq!(output.take(), "");
    })
    .join()
    .unwrap();
}

#[test]
fn handles_reject_other_engines_even_after_the_original_engine_closes() {
    let (mut first, _) = engine();
    let (mut second, _) = engine();
    let one = first.get("print").unwrap();
    let two = second.get("print").unwrap();
    assert!(!one.belongs_to(&second));
    assert!(!two.belongs_to(&first));
    first.close().unwrap();
    assert!(!one.belongs_to(&second));
    thread::spawn(move || drop(one)).join().unwrap();
    assert!(
        matches!(second.get("missing"), Err(kringel_vm::HostError::UnknownGlobal(name)) if name == "missing")
    );
    assert!(two.belongs_to(&second));
    second.stop_handle().stop();
    assert_eq!(second.collect(), Err(RunError::Stopped));
    second.collect().unwrap();
}

#[test]
fn flushing_reports_the_writers_error() {
    struct Broken;
    impl Write for Broken {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Err(io::ErrorKind::BrokenPipe.into())
        }
    }

    let mut vm = Engine::builder().output(Broken).build();
    assert_eq!(vm.flush().unwrap_err().kind(), io::ErrorKind::BrokenPipe);
    vm.run(&fib(FIB.0)).unwrap();
}

#[test]
fn explicit_collection_reports_cleanup_failures_and_leaves_the_engine_usable() {
    let (mut vm, output) = engine();
    vm.run(&suspended_generator(abc(Op::RaiseAssertion, 0, 0, 0)))
        .unwrap();
    let saved = vm.get("saved").unwrap();
    clear_saved(&mut vm);
    vm.collect().unwrap();
    assert_eq!(output.take(), "");
    drop(saved);
    assert_eq!(
        python_error(vm.collect()).kind,
        Some(ErrorKind::AssertionError)
    );
    assert_eq!(output.take(), "7\n");
    vm.collect().unwrap();
    assert!(vm.get("ValueError").unwrap().belongs_to(&vm));
    vm.close().unwrap();
    assert_eq!(output.take(), "");
}

#[test]
#[cfg(not(miri))]
fn default_program_limit_counts_independent_loads() {
    let code = print_after(vec![wide(Op::LoadInt, 1, 1)], 1, vec![]);
    let bytes = code.to_bytes();
    let mut vm = Engine::builder().output(io::sink()).build();
    vm.run(&code).unwrap();
    for _ in 1..4096 {
        vm.run(&kringel_bytecode::load(&bytes).unwrap()).unwrap();
    }
    assert_eq!(
        vm.run(&kringel_bytecode::load(&bytes).unwrap()),
        Err(RunError::Limit(kringel_vm::Limit::Programs))
    );
    vm.run(&code).unwrap();
}

#[test]
fn program_limit_allows_clones_and_keeps_assignments_after_an_exception() {
    let mut body = module(
        3,
        vec![
            wide(Op::LoadGlobal, 0, 0),
            wide(Op::LoadGlobal, 1, 1),
            wide(Op::LoadGlobal, 2, 2),
            abc(Op::Call, 0, 0, 2),
            wide(Op::LoadInt, 0, 42),
            wide(Op::StoreGlobal, 0, 1),
            wide(Op::StoreGlobal, 0, 2),
            abc(Op::RaiseAssertion, 0, 0, 0),
            abc(Op::Return, 0, 0, 0),
        ],
    );
    body.doc = Some("original".into());
    let code = program(&["print", "__doc__", "x"], vec![], vec![body]);
    let init = |x| {
        program(
            &["x"],
            vec![],
            vec![module(
                1,
                vec![
                    wide(Op::LoadInt, 0, x),
                    wide(Op::StoreGlobal, 0, 0),
                    abc(Op::Return, 0, 0, 0),
                ],
            )],
        )
    };
    let refused = Err(RunError::Limit(kringel_vm::Limit::Programs));
    assert_eq!(
        Engine::builder().program_limit(0).build().run(&code),
        refused
    );
    let output = Output::default();
    let mut first = Engine::builder()
        .output(output.clone())
        .program_limit(2)
        .build();
    let mut second = Engine::builder()
        .output(output.clone())
        .program_limit(2)
        .build();
    first.run(&init(1)).unwrap();
    second.run(&init(2)).unwrap();
    for vm in [&mut first, &mut second] {
        assert_eq!(
            python_error(vm.run(&code)).kind,
            Some(ErrorKind::AssertionError)
        );
        assert_eq!(vm.run(&init(99)), refused);
    }
    assert_eq!(output.take(), "original 1\noriginal 2\n");
    assert_eq!(
        python_error(first.run(&code.clone())).kind,
        Some(ErrorKind::AssertionError)
    );
    assert_eq!(
        python_error(second.run(&code)).kind,
        Some(ErrorKind::AssertionError)
    );
    assert_eq!(output.take(), "original 42\noriginal 42\n");
}

#[test]
fn program_limit_keeps_suspended_frames_functions_and_tracebacks() {
    let output = Output::default();
    let mut vm = Engine::builder()
        .collect_always(true)
        .program_limit(5)
        .output(output.clone())
        .build();
    // Link the caller first so we can use it again after reaching the limit.
    let caller = program(
        &["old", "saved", "next", "print", "error"],
        vec![],
        vec![module(
            4,
            vec![
                wide(Op::LoadGlobal, 1, 0),
                abc(Op::Call, 1, 1, 0),
                wide(Op::LoadGlobal, 2, 2),
                wide(Op::LoadGlobal, 3, 1),
                abc(Op::Call, 2, 2, 1),
                wide(Op::LoadGlobal, 0, 3),
                abc(Op::Call, 0, 0, 2),
                wide(Op::LoadGlobal, 0, 4),
                abc(Op::Raise, 0, 1, 0),
                abc(Op::Return, 0, 0, 0),
            ],
        )],
    );
    assert_eq!(
        python_error(vm.run(&caller)).kind,
        Some(ErrorKind::NameError)
    );
    let mut save = module(
        1,
        vec![
            wide(Op::MakeFunction, 0, 1),
            wide(Op::StoreGlobal, 0, 0),
            wide(Op::MakeFunction, 0, 2),
            abc(Op::Call, 0, 0, 0),
            abc(Op::Return, 0, 0, 0),
            wide(Op::StoreGlobal, 0, 1),
            abc(Op::PopExc, 0, 0, 0),
            abc(Op::Return, 0, 0, 0),
        ],
    );
    save.handlers.push(kringel_bytecode::ExceptionHandler {
        start: 3,
        end: 4,
        target: 5,
        exc: 0,
        keep: 0,
    });
    let old = function(
        "old",
        0,
        &[],
        1,
        vec![wide(Op::LoadConst, 0, 0), abc(Op::Return, 0, 0, 0)],
    );
    let fail = function(
        "fail",
        0,
        &[],
        1,
        vec![abc(Op::RaiseAssertion, 0, 0, 0), abc(Op::Return, 0, 0, 0)],
    );
    vm.run(&program(
        &["old", "error"],
        vec![text("retained")],
        vec![save, old, fail],
    ))
    .unwrap();
    vm.run(&suspended_generator(abc(Op::Reraise, 0, 0, 0)))
        .unwrap();
    vm.run(&fib(1)).unwrap();
    vm.run(&fib(2)).unwrap();
    assert_eq!(
        vm.run(&fib(3)),
        Err(RunError::Limit(kringel_vm::Limit::Programs))
    );
    let error = python_error(vm.run(&caller));
    assert_eq!(output.take(), "1\n1\nretained 7\n");
    assert_eq!(error.kind, Some(ErrorKind::AssertionError));
    assert_eq!(error.traceback.last().unwrap().function, "fail");
    vm.close().unwrap();
    assert_eq!(output.take(), "7\n");
}

#[test]
fn a_cache_hit_keeps_the_old_generator_alive_through_its_handle() {
    let output = Output::default();
    let mut vm = Engine::builder()
        .program_limit(1)
        .collect_always(true)
        .output(output.clone())
        .build();
    let code = suspended_generator(abc(Op::Reraise, 0, 0, 0));
    vm.run(&code).unwrap();
    let old = vm.get("saved").unwrap();
    vm.run(&code.clone()).unwrap();
    // A separate load must fail without retiring either suspended frame.
    let independent = kringel_bytecode::load(&code.to_bytes()).unwrap();
    assert_eq!(
        vm.run(&independent),
        Err(RunError::Limit(kringel_vm::Limit::Programs))
    );
    vm.collect().unwrap();
    assert_eq!(output.take(), "");
    assert!(old.belongs_to(&vm));
    drop(old);
    vm.collect().unwrap();
    assert_eq!(output.take(), "7\n");
    vm.close().unwrap();
    assert_eq!(output.take(), "7\n");
}

#[test]
fn rust_calls_keep_keyword_values_alive_during_collection() {
    // def take(*, items): return len(items)
    let mut take = function(
        "take",
        0,
        &["items"],
        3,
        vec![
            wide(Op::LoadGlobal, 1, 1),
            abc(Op::Move, 2, 0, 0),
            abc(Op::Call, 1, 1, 1),
            abc(Op::Return, 1, 0, 0),
        ],
    );
    take.keyword_only = 1;
    let main = module(
        1,
        vec![
            wide(Op::MakeFunction, 0, 1),
            wide(Op::StoreGlobal, 0, 0),
            abc(Op::Return, 0, 0, 0),
        ],
    );
    let code = program(&["take", "len"], vec![], vec![main, take]);
    let mut vm = Engine::builder().collect_always(true).build();
    vm.run(&code).unwrap();
    let take = vm.get("take").unwrap();
    let count: usize = vm
        .call_handle_kw(&take, (), [("items", vec!["a", "b"])])
        .unwrap();
    assert_eq!(count, 2);
    let missing: Result<(), _> = vm.call_handle(&take, ());
    assert!(matches!(
        missing,
        Err(kringel_vm::HostError::Run(RunError::Python(_)))
    ));
    let count: usize = vm.call_kw("take", (), [("items", vec!["c"])]).unwrap();
    assert_eq!(count, 1);
}

#[test]
fn rust_calls_can_use_a_retained_function_on_another_thread() {
    let (mut vm, output) = engine();
    vm.run(&fib(3)).unwrap();
    assert_eq!(output.take(), "2\n");
    let handle = vm.get("fib").unwrap();
    thread::spawn(move || {
        vm.collect().unwrap();
        let reply: i64 = vm.call_handle(&handle, (5,)).unwrap();
        assert_eq!(reply, 5);
        let reply: i64 = vm.call("fib", (6,)).unwrap();
        assert_eq!(reply, 8);
        vm.close().unwrap();
    })
    .join()
    .unwrap();
}
