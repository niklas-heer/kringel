//! Frames, the stack and collections.

use kringel_bytecode::{Constant, Op, VerifiedProgram};

use super::programs::{Output, abc, fib, function, module, program, wide};
use super::*;
use crate::error::{ErrorKind, Raised, RunError};
use crate::vm::{Options, Vm};

/// 2^60 is too large for a small integer, so it lives on the heap.
const BIG: &str = "1000000000000000";

fn new_vm(collect_always: bool) -> (Vm, Output) {
    let output = Output::default();
    let vm = Vm::new(Options {
        output: Box::new(output.clone()),
        recursion_limit: 1000,
        collect_always,
    });
    (vm, output)
}

/// Adds 2^60 to a total `rounds` times and prints the total.
fn big_loop(rounds: i32) -> VerifiedProgram {
    let instructions = vec![
        wide(Op::LoadInt, 0, 0),
        wide(Op::LoadInt, 1, 0),
        wide(Op::LoadInt, 2, rounds),
        abc(Op::Lt, 2, 1, 2),
        wide(Op::JumpIfFalse, 2, 5),
        wide(Op::LoadConst, 2, 0),
        abc(Op::Add, 0, 0, 2),
        wide(Op::LoadInt, 2, 1),
        abc(Op::Add, 1, 1, 2),
        wide(Op::Jump, 0, -8),
        wide(Op::LoadGlobal, 1, 0),
        abc(Op::Move, 2, 0, 0),
        abc(Op::Call, 1, 1, 1),
        abc(Op::Return, 1, 0, 0),
    ];
    let constants = vec![Constant::Int(BIG.to_owned())];
    program(&["print"], constants, vec![module(3, instructions)])
}

fn big_loop_output(rounds: i32) -> String {
    format!("{}\n", i128::from(rounds) << 60)
}

#[test]
fn collection_does_not_change_results() {
    let rounds = if cfg!(miri) { 60 } else { 1000 };
    let (mut vm, output) = new_vm(true);
    let built_in = vm.heap.live_objects();
    vm.start(&big_loop(rounds)).unwrap();
    let mut live_after_first_round = None;
    for round in 1..=rounds {
        vm.interrupt().request_stop();
        assert_eq!(vm.execute(), Err(Raised::Stopped));
        // Each round creates one object and makes another one garbage.
        let live = vm.heap.live_objects();
        let expected = *live_after_first_round.get_or_insert(live);
        assert_eq!(live, expected, "after round {round}");
        assert!(live < built_in + 50, "{live} objects are alive");
    }
    assert_eq!(vm.execute(), Ok(Value::NONE));
    assert_eq!(output.take(), big_loop_output(rounds));
    assert_eq!(vm.run(&fib(5)), Ok(()));
    assert_eq!(output.take(), "5\n");
}

#[test]
#[cfg_attr(miri, ignore = "this needs many objects")]
fn a_full_heap_is_collected() {
    let (mut vm, output) = new_vm(false);
    assert_eq!(vm.run(&big_loop(100_000)), Ok(()));
    assert_eq!(output.take(), big_loop_output(100_000));
    let live = vm.heap.live_objects();
    assert!(live < 50_000, "{live} objects are alive");
}

#[test]
fn a_frame_can_be_saved_and_resumed() {
    // The total is on the heap, so a collection must find it in the saved frame.
    let (mut vm, output) = new_vm(true);
    let rounds = 20;
    vm.start(&big_loop(rounds)).unwrap();
    vm.interrupt().request_stop();
    assert_eq!(vm.execute(), Err(Raised::Stopped));
    assert_eq!(vm.interpreter.frames.len(), 1);
    let saved = vm.interpreter.save_frame().unwrap();
    assert!(vm.interpreter.frames.is_empty());
    assert_eq!(vm.run(&fib(5)), Ok(()));
    assert_eq!(output.take(), "5\n");

    assert!(vm.interpreter.restore_frame(saved));
    assert_eq!(vm.execute(), Ok(Value::NONE));
    assert_eq!(output.take(), big_loop_output(rounds));
    assert!(vm.interpreter.frames.is_empty());
    assert!(vm.interpreter.save_frame().is_none());
}

#[test]
fn several_frames_can_be_saved() {
    let (mut vm, output) = new_vm(true);
    let mut saved = Vec::new();
    for rounds in [3, 4, 5] {
        vm.start(&big_loop(rounds)).unwrap();
        vm.interrupt().request_stop();
        assert_eq!(vm.execute(), Err(Raised::Stopped));
        saved.push(vm.interpreter.save_frame().unwrap());
    }
    for rounds in [3, 4, 5] {
        assert!(vm.interpreter.restore_frame(saved.remove(0)));
        assert_eq!(vm.execute(), Ok(Value::NONE));
        assert_eq!(output.take(), big_loop_output(rounds));
    }
    // Later frames use the free places again.
    assert_eq!(vm.interpreter.paused_frames.len(), 3);
    vm.start(&big_loop(1)).unwrap();
    vm.interpreter.save_frame().unwrap();
    assert_eq!(vm.interpreter.paused_frames.len(), 3);
}

#[test]
fn a_frame_can_continue_at_another_place_in_the_stack() {
    let (mut vm, output) = new_vm(true);
    let stop_in_loop = |vm: &mut Vm, rounds| {
        vm.start(&big_loop(rounds)).unwrap();
        vm.interrupt().request_stop();
        assert!(vm.execute().is_err());
    };
    stop_in_loop(&mut vm, 4);
    assert_eq!(vm.interpreter.frames[0].base, 0);
    let saved = vm.interpreter.save_frame().unwrap();

    stop_in_loop(&mut vm, 5);
    assert!(vm.interpreter.restore_frame(saved));
    assert_eq!(vm.interpreter.frames[1].base, 3);
    assert_eq!(vm.execute(), Ok(Value::NONE));
    assert_eq!(output.take(), big_loop_output(4));
    // The frame below still has its own registers.
    assert_eq!(vm.execute(), Ok(Value::NONE));
    assert_eq!(output.take(), big_loop_output(5));
}

#[test]
fn a_restored_call_does_not_continue_its_caller() {
    let body = vec![
        wide(Op::LoadGlobal, 0, 0),
        wide(Op::LoadInt, 1, 7),
        abc(Op::Call, 0, 0, 1),
        abc(Op::Return, 0, 0, 0),
    ];
    let main = vec![
        wide(Op::MakeFunction, 0, 1),
        abc(Op::Call, 0, 0, 0),
        abc(Op::Return, 0, 0, 0),
    ];
    let functions = vec![module(1, main), function("f", 0, &[], 2, body)];
    let (mut vm, output) = new_vm(true);
    vm.start(&program(&["print"], vec![], functions)).unwrap();
    vm.interrupt().request_stop();
    assert_eq!(vm.execute(), Err(Raised::Stopped));
    assert_eq!(vm.interpreter.frames.len(), 2);

    let saved = vm.interpreter.save_frame().unwrap();
    assert!(vm.interpreter.restore_frame(saved));
    assert_eq!(vm.execute(), Ok(Value::NONE));
    assert_eq!(output.take(), "7\n");
    assert_eq!(vm.interpreter.frames.len(), 1);
    assert!(vm.execute().is_ok());
    assert_eq!(output.take(), "");
    assert!(vm.interpreter.frames.is_empty());
}

/// The last instruction fails, so no instruction follows that could run.
#[test]
fn a_failed_frame_cannot_continue() {
    let main = module(1, vec![abc(Op::Return, 0, 0, 0)]);
    let (mut vm, _) = new_vm(false);
    vm.start(&program(&[], vec![], vec![main])).unwrap();
    assert!(vm.execute().is_err());
    assert_eq!(vm.execute(), Ok(Value::NONE));
    assert!(vm.interpreter.save_frame().is_none());
}

#[test]
fn an_error_removes_only_the_frames_from_the_entry_frame_on() {
    let (mut vm, output) = new_vm(true);
    vm.start(&big_loop(3)).unwrap();
    vm.interrupt().request_stop();
    assert!(vm.execute().is_err());

    let main = vec![
        wide(Op::MakeFunction, 0, 1),
        abc(Op::Call, 0, 0, 0),
        abc(Op::Return, 0, 0, 0),
    ];
    let fail = vec![abc(Op::Return, 0, 0, 0)];
    let functions = vec![module(1, main), function("f", 0, &[], 1, fail)];
    vm.start(&program(&[], vec![], functions)).unwrap();
    let result = vm.execute();
    let crate::error::RunError::Python(error) = vm.run_error(result.clone().unwrap_err()) else {
        panic!("unexpected {result:?}");
    };
    let functions: Vec<_> = error
        .traceback
        .iter()
        .map(|entry| &entry.function)
        .collect();
    assert_eq!(functions, ["<module>", "f"]);
    assert_eq!(vm.interpreter.frames.len(), 1);

    assert_eq!(vm.execute(), Ok(Value::NONE));
    assert_eq!(output.take(), big_loop_output(3));
}

/// This is what happens when a request comes during a long operation at the
/// end of the program.
#[test]
fn a_stop_request_after_the_last_check_counts_for_the_same_program() {
    let (mut vm, output) = new_vm(false);
    vm.start(&fib(5)).unwrap();
    let result = vm.execute();
    assert_eq!(result, Ok(Value::NONE));
    vm.interrupt().request_stop();
    assert_eq!(vm.finish(result), Err(RunError::Stopped));
    assert_eq!(output.take(), "5\n");

    assert_eq!(vm.run(&fib(5)), Ok(()));
    assert_eq!(output.take(), "5\n");
}

#[test]
fn a_discarded_frame_keeps_nothing_alive() {
    let (mut vm, _) = new_vm(false);
    vm.start(&big_loop(5)).unwrap();
    vm.interrupt().request_stop();
    assert_eq!(vm.execute(), Err(Raised::Stopped));
    let saved = vm.interpreter.save_frame().unwrap();
    vm.collect();
    let live = vm.heap.live_objects();
    assert!(vm.interpreter.discard_frame(saved));
    vm.collect();
    // Only the frame held the total.
    assert_eq!(vm.heap.live_objects(), live - 1);
}

#[test]
fn a_saved_frame_of_another_engine_is_rejected() {
    let (mut first, _) = new_vm(false);
    let (mut second, _) = new_vm(false);
    first.start(&big_loop(1)).unwrap();
    let saved = first.interpreter.save_frame().unwrap();
    assert!(!second.interpreter.restore_frame(saved));
    first.start(&big_loop(1)).unwrap();
    let saved = first.interpreter.save_frame().unwrap();
    assert!(!second.interpreter.discard_frame(saved));
}

/// The compiler never uses registers after the arguments during a call. The
/// load checks allow it, so a collection must still keep their values.
#[test]
fn registers_after_a_short_call_stay_alive() {
    let main = vec![
        wide(Op::LoadConst, 4, 0),
        abc(Op::Add, 4, 4, 4),
        wide(Op::MakeFunction, 0, 1),
        abc(Op::Call, 0, 0, 0),
        wide(Op::LoadGlobal, 0, 0),
        abc(Op::Move, 1, 4, 0),
        abc(Op::Call, 0, 0, 1),
        abc(Op::Return, 0, 0, 0),
    ];
    let body = vec![wide(Op::LoadInt, 0, 1), abc(Op::Return, 0, 0, 0)];
    let functions = vec![module(5, main), function("f", 0, &[], 1, body)];
    let constants = vec![Constant::Int(BIG.to_owned())];
    let (mut vm, output) = new_vm(true);
    let program = program(&["print"], constants, functions);
    assert_eq!(vm.run(&program), Ok(()));
    assert_eq!(output.take(), big_loop_output(2));
}

/// `f` leaves a value behind that the next collection frees. `g` gets the
/// same registers and must not see it.
#[test]
fn a_call_does_not_see_the_registers_of_an_earlier_call() {
    let main = vec![
        wide(Op::MakeFunction, 0, 1),
        abc(Op::Call, 0, 0, 0),
        wide(Op::LoadGlobal, 0, 0),
        abc(Op::Call, 0, 0, 0),
        wide(Op::MakeFunction, 0, 2),
        abc(Op::Call, 0, 0, 0),
        abc(Op::Return, 0, 0, 0),
    ];
    let leave_garbage = vec![
        wide(Op::LoadConst, 2, 0),
        abc(Op::Add, 2, 2, 2),
        wide(Op::LoadInt, 0, 1),
        abc(Op::Return, 0, 0, 0),
    ];
    let read_garbage = vec![abc(Op::CheckLocal, 2, 0, 0), abc(Op::Return, 2, 0, 0)];
    let functions = vec![
        module(1, main),
        function("f", 0, &[], 3, leave_garbage),
        function("g", 0, &["x", "y", "z"], 3, read_garbage),
    ];
    let constants = vec![Constant::Int(BIG.to_owned())];
    let (mut vm, _) = new_vm(true);
    let result = vm.run(&program(&["print"], constants, functions));
    let Err(RunError::Python(error)) = result else {
        panic!("unexpected {result:?}");
    };
    assert_eq!(error.kind, Some(ErrorKind::UnboundLocalError));
    assert!(error.message.contains("'z'"));
}

#[test]
fn collect_always_does_not_wait_for_a_full_heap() {
    let (mut vm, _) = new_vm(true);
    assert_eq!(vm.run(&big_loop(2)), Ok(()));
    assert!(vm.interrupt().is_collection_requested());
}

#[test]
fn site_is_thirty_two_bytes_and_direct_native_checks_receiver() {
    assert_eq!(size_of::<super::Site>(), 32);

    // Call `list.append(1, 2)` via `Op::Call`: direct native path must reject the wrong
    // receiver and fall back to the exact TypeError.
    let main = vec![
        wide(Op::LoadGlobal, 0, 0),
        abc(Op::GetAttr, 0, 0, 0),
        wide(Op::LoadInt, 1, 1),
        wide(Op::LoadInt, 2, 2),
        abc(Op::Call, 0, 0, 2),
        abc(Op::Return, 0, 0, 0),
    ];
    let program = kringel_bytecode::Program {
        file_name: "test.py".to_owned(),
        globals: vec!["list".to_owned()],
        names: vec!["append".to_owned()],
        constants: vec![],
        functions: vec![kringel_bytecode::Function {
            sites: vec![0],
            ..module(3, main)
        }],
    };
    let program = kringel_bytecode::load(&program.to_bytes()).unwrap();
    let (mut vm, _) = new_vm(true);
    let Err(RunError::Python(error)) = vm.run(&program) else {
        panic!("expected TypeError for list.append(1, 2)");
    };
    assert_eq!(error.kind, Some(ErrorKind::TypeError));
    assert_eq!(
        error.message,
        "descriptor 'append' for 'list' objects doesn't apply to a 'int' object"
    );

    // Call `list.append()` with zero arguments on the highest register of the frame:
    // must not read past `stack_end()` and must raise TypeError.
    let empty_call = vec![
        wide(Op::LoadGlobal, 0, 0),
        abc(Op::GetAttr, 0, 0, 0),
        abc(Op::Call, 0, 0, 0),
        abc(Op::Return, 0, 0, 0),
    ];
    let program = kringel_bytecode::Program {
        file_name: "test.py".to_owned(),
        globals: vec!["list".to_owned()],
        names: vec!["append".to_owned()],
        constants: vec![],
        functions: vec![kringel_bytecode::Function {
            sites: vec![0],
            ..module(1, empty_call)
        }],
    };
    let program = kringel_bytecode::load(&program.to_bytes()).unwrap();
    let (mut vm, _) = new_vm(true);
    let Err(RunError::Python(error)) = vm.run(&program) else {
        panic!("expected TypeError for list.append()");
    };
    assert_eq!(error.kind, Some(ErrorKind::TypeError));
    assert!(error.message.contains("needs an argument"), "{error:?}");
}

/// Fails if any pointer-matched fast call path (`len`, `list.append`, `dict.get`) stops
/// matching its `NativeSpec` address (for example, from a `const` copy across codegen units).
#[test]
fn fast_call_paths_are_taken() {
    use super::run::fast_path_hits::{self, Counts};

    const G_PRINT: i32 = 0;
    const G_LEN: i32 = 1;
    const C_AB: i32 = 0;
    const C_FLOAT: i32 = 1;
    const S_APPEND_1: u16 = 0;
    const S_APPEND_2: u16 = 1;
    const S_GET_1: u16 = 2;
    const S_GET_2: u16 = 3;
    const S_GET_3: u16 = 4;

    let main = vec![
        // r0 = 1, r1 = 2, r2 = [1, 2], r3 = "ab", r4 = (1, 2), r5 = {1: 2}, r6 = {1, 2}
        wide(Op::LoadInt, 0, 1),
        wide(Op::LoadInt, 1, 2),
        abc(Op::BuildList, 2, 0, 2),
        wide(Op::LoadConst, 3, C_AB),
        abc(Op::BuildTuple, 4, 0, 2),
        abc(Op::BuildDict, 5, 0, 1),
        abc(Op::BuildSet, 6, 0, 2),
        // Four fast `len(...)` calls and one slow `len(set)` fallback.
        wide(Op::LoadGlobal, 7, G_LEN),
        abc(Op::Move, 8, 2, 0),
        abc(Op::Call, 11, 7, 1),
        abc(Op::Move, 8, 3, 0),
        abc(Op::Call, 12, 7, 1),
        abc(Op::Move, 8, 4, 0),
        abc(Op::Call, 13, 7, 1),
        abc(Op::Move, 8, 5, 0),
        abc(Op::Call, 14, 7, 1),
        abc(Op::Move, 8, 6, 0),
        abc(Op::Call, 15, 7, 1),
        // `r2.append(3)` grows capacity via fallback; `r2.append(4)` hits the fast path.
        wide(Op::LoadInt, 9, 3),
        abc(Op::LoadMethod, 7, 2, S_APPEND_1),
        abc(Op::CallMethod, 16, 7, 1),
        wide(Op::LoadInt, 9, 4),
        abc(Op::LoadMethod, 7, 2, S_APPEND_2),
        abc(Op::CallMethod, 16, 7, 1),
        // `r5.get(1)` (2-arg fast hit), `r5.get(9, 42)` (3-arg fast miss), `r5.get(1.5)` (slow).
        wide(Op::LoadInt, 9, 1),
        abc(Op::LoadMethod, 7, 5, S_GET_1),
        abc(Op::CallMethod, 16, 7, 1),
        wide(Op::LoadInt, 9, 9),
        wide(Op::LoadInt, 10, 42),
        abc(Op::LoadMethod, 7, 5, S_GET_2),
        abc(Op::CallMethod, 17, 7, 2),
        wide(Op::LoadConst, 9, C_FLOAT),
        abc(Op::LoadMethod, 7, 5, S_GET_3),
        abc(Op::CallMethod, 18, 7, 1),
        // Print all results to verify values as well as hit counters.
        wide(Op::LoadGlobal, 7, G_PRINT),
        abc(Op::Move, 8, 11, 0),
        abc(Op::Move, 9, 12, 0),
        abc(Op::Move, 10, 13, 0),
        abc(Op::Move, 11, 14, 0),
        abc(Op::Move, 12, 15, 0),
        abc(Op::Move, 13, 16, 0),
        abc(Op::Move, 14, 17, 0),
        abc(Op::Move, 15, 18, 0),
        abc(Op::Move, 16, 2, 0),
        abc(Op::Call, 0, 7, 9),
        abc(Op::Return, 0, 0, 0),
    ];
    let program = kringel_bytecode::Program {
        file_name: "fast_paths.py".to_owned(),
        globals: vec!["print".to_owned(), "len".to_owned()],
        names: vec!["append".to_owned(), "get".to_owned()],
        constants: vec![
            Constant::Str("ab".to_owned()),
            Constant::Float(1.5_f64.to_bits()),
        ],
        functions: vec![kringel_bytecode::Function {
            sites: vec![0, 0, 1, 1, 1],
            ..module(19, main)
        }],
    };
    let program = kringel_bytecode::load(&program.to_bytes()).unwrap();

    let (mut vm, output) = new_vm(false);
    fast_path_hits::reset();
    assert_eq!(vm.run(&program), Ok(()));
    assert_eq!(output.take(), "2 2 2 1 2 2 42 None [1, 2, 3, 4]\n");
    assert_eq!(
        fast_path_hits::snapshot(),
        Counts {
            len: 4,
            list_append: 1,
            dict_get: 2,
        }
    );
}

#[test]
fn handler_cycle_checks_interrupts_and_saved_slots_stay_rooted() {
    // No calls or backward jumps. Both transfers replace the top slot.
    let mut body = module(
        1,
        vec![
            abc(Op::RaiseAssertion, 0, 0, 0),
            abc(Op::RaiseAssertion, 0, 0, 0),
            abc(Op::RaiseAssertion, 0, 0, 0),
            abc(Op::Return, 0, 0, 0),
        ],
    );
    for (start, target) in [(0, 1), (1, 2), (2, 1)] {
        body.handlers.push(ExceptionHandler {
            start,
            end: start + 1,
            target,
            keep: 0,
            exc: 0,
        });
    }
    let (mut vm, _) = new_vm(true);
    vm.start(&program(&[], vec![], vec![body])).unwrap();
    vm.interrupt().request_stop();
    assert_eq!(vm.execute(), Err(Raised::Stopped));
    let old = vm.active_error();
    assert_ne!(old, Value::NONE);
    vm.interpreter.set_register(0, Value::NONE);
    let saved = vm.interpreter.save_frame().unwrap();
    assert_eq!(vm.active_error(), Value::NONE);
    vm.collect();
    assert!(vm.interpreter.restore_frame(saved));
    assert_eq!(vm.active_error(), old);
    vm.interrupt().request_stop();
    assert_eq!(vm.execute(), Err(Raised::Stopped));
    assert_eq!(
        vm.object::<crate::heap::ExceptionObject>(vm.active_error())
            .unwrap()
            .context,
        old
    );
    assert_eq!(vm.interpreter.handled.len(), 1);
    assert_eq!(vm.run(&fib(3)), Ok(()));
    assert_eq!(vm.active_error(), Value::NONE);
}

#[test]
fn catch_after_a_callback_grows_the_stack_preserves_both_contexts() {
    // An IndexError handler runs list(map(callback, [1])). The callback
    // catches KeyError and raises ValueError. Its frame exceeds the initial stack.
    let mut callback = function(
        "callback",
        1,
        &["x"],
        256,
        vec![
            wide(Op::LoadGlobal, 1, 1),
            abc(Op::Raise, 1, 1, 0),
            wide(Op::LoadGlobal, 1, 2),
            abc(Op::Raise, 1, 1, 0),
            abc(Op::Return, 0, 0, 0),
        ],
    );
    callback.handlers.push(ExceptionHandler {
        start: 1,
        end: 2,
        target: 2,
        exc: 1,
        keep: 0,
    });
    let mut main = module(
        5,
        vec![
            wide(Op::LoadGlobal, 0, 0),
            abc(Op::Raise, 0, 1, 0),
            wide(Op::LoadGlobal, 0, 3),
            wide(Op::LoadGlobal, 1, 4),
            wide(Op::MakeFunction, 2, 1),
            wide(Op::LoadInt, 3, 1),
            abc(Op::BuildList, 3, 3, 1),
            abc(Op::Call, 1, 1, 2),
            abc(Op::Call, 0, 0, 1),
            abc(Op::Return, 0, 0, 0),
            wide(Op::LoadGlobal, 0, 2),
            abc(Op::CheckExc, 1, 1, 0),
            abc(Op::Reraise, 0, 0, 0),
            abc(Op::Return, 0, 0, 0),
        ],
    );
    main.handlers = vec![
        ExceptionHandler {
            start: 1,
            end: 2,
            target: 2,
            exc: 0,
            keep: 0,
        },
        ExceptionHandler {
            start: 8,
            end: 9,
            target: 10,
            exc: 1,
            keep: 1,
        },
    ];
    let code = program(
        &["IndexError", "KeyError", "ValueError", "list", "map"],
        vec![],
        vec![main, callback],
    );
    let (mut vm, _) = new_vm(true);
    let Err(RunError::Python(error)) = vm.run(&code) else {
        panic!("expected ValueError")
    };
    assert_eq!(error.kind, Some(ErrorKind::ValueError));
    assert_eq!(error.traceback.len(), 2);
    assert_eq!(
        error.chain.iter().map(|link| link.kind).collect::<Vec<_>>(),
        [Some(ErrorKind::KeyError), Some(ErrorKind::IndexError)]
    );
}
