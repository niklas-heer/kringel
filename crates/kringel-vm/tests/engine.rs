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
    assert_eq!((error.kind, error.message.as_str()), (kind, message));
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
    assert_eq!(error.kind, ErrorKind::ValueError);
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
    assert_eq!(error.kind, ErrorKind::TypeError);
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
fn unset_registers_raise_errors() {
    let unset = "a value of type 'unset' cannot be used";
    let take_one = || function_with(&["a"]);
    let body = |op, a, b, c| vec![abc(op, a, b, c), abc(Op::Return, 0, 0, 0)];
    let mut cases = vec![
        (vec![abc(Op::Return, 0, 0, 0)], unset),
        (body(Op::Move, 0, 1, 0), unset),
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
        let functions = vec![module(2, instructions), take_one()];
        let error = python_error(run(&program(&["print", "x"], vec![], functions)).0);
        assert_eq!(error.kind, ErrorKind::TypeError, "{name}");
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

#[test]
fn endless_recursion() {
    let thread = thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(|| python_error(run(&recurse_forever()).0))
        .unwrap();
    let error = thread.join().unwrap();
    assert_eq!(error.kind, ErrorKind::RecursionError);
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
    assert_eq!(error.kind, ErrorKind::RecursionError);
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
    assert_eq!(error.kind, ErrorKind::RecursionError);
    assert_eq!(error.traceback, []);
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
    assert_eq!(error.kind, ErrorKind::OSError);
}

#[test]
fn engine_works_after_an_error() {
    let (mut engine, output) = engine();
    let error = python_error(engine.run(&recurse_forever()));
    assert_eq!(error.kind, ErrorKind::RecursionError);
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

#[test]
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
        assert_eq!((error.kind, error.message.as_str()), (kind, message));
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

/// A compiled file can contain these before the engine can run them.
#[test]
fn new_instructions_are_not_supported_yet() {
    let first = Op::ALL.iter().position(|&op| op == Op::DeleteGlobal);
    for &op in Op::ALL.iter().skip(first.unwrap()) {
        // These need a tuple constant, which the engine rejects while loading.
        if matches!(op, Op::CallKeywords | Op::KeywordNames) {
            continue;
        }
        // These already work.
        if matches!(
            op,
            Op::InPlaceAdd
                | Op::InPlaceSub
                | Op::InPlaceMul
                | Op::InPlaceFloorDiv
                | Op::InPlaceMod
                | Op::InPlacePow
        ) {
            continue;
        }
        let mut body = vec![abc(op, 1, 0, 0)];
        if op == Op::ForIter {
            body.push(wide(Op::Jump, 0, 0));
        }
        body.push(abc(Op::Return, 0, 0, 0));
        // With one parameter, this can be a class body too.
        let mut function = function("f", 1, &["a", "b"], 3, body);
        function.sites = vec![0];
        let main = vec![
            wide(Op::MakeFunction, 0, 1),
            wide(Op::LoadInt, 1, 1),
            abc(Op::Call, 0, 0, 1),
            abc(Op::Return, 0, 0, 0),
        ];
        let program = Program {
            file_name: "app.py".to_owned(),
            globals: vec!["x".to_owned()],
            names: vec!["x".to_owned()],
            constants: vec![],
            functions: vec![module(2, main), function],
        };
        assert_raises(
            &program.verify().unwrap(),
            ErrorKind::NotImplementedError,
            &format!("the instruction {op:?} is not supported yet"),
        );
    }
}

#[test]
fn new_constants_are_not_supported_yet() {
    for (constant, name) in [
        (Constant::Ellipsis, "the constant '...'"),
        (Constant::Bytes(vec![0xff]), "a bytes constant"),
        (Constant::Float(0), "a float constant"),
        (Constant::Tuple(vec![]), "a tuple constant"),
    ] {
        assert_raises(
            &print_after(vec![], 0, vec![constant]),
            ErrorKind::NotImplementedError,
            &format!("{name} is not supported yet"),
        );
    }
    for value in [3, 4] {
        assert_raises(
            &print_after(vec![wide(Op::LoadSpecial, 1, value)], 1, vec![]),
            ErrorKind::NotImplementedError,
            "this special value is not supported yet",
        );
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

/// Without these errors, a call would silently ignore a part of the function.
#[test]
fn special_parameters_and_free_names_are_not_supported_yet() {
    type Edit = fn(&mut Function);
    let edits: [(Edit, &str); 4] = [
        (|function| function.keyword_only = 1, "special parameters"),
        (|function| function.has_rest = true, "special parameters"),
        (
            |function| function.has_keywords = true,
            "special parameters",
        ),
        (
            |function| {
                function.first_free = 1;
                function.free = vec!["outer".to_owned()];
            },
            "free names",
        ),
    ];
    for (edit, name) in edits {
        let mut special = function("f", 0, &["a"], 2, vec![abc(Op::Return, 0, 0, 0)]);
        edit(&mut special);
        let main = module(1, vec![abc(Op::Return, 0, 0, 0)]);
        assert_raises(
            &program(&[], vec![], vec![main, special]),
            ErrorKind::NotImplementedError,
            &format!("a function with {name} is not supported yet"),
        );
    }
}
