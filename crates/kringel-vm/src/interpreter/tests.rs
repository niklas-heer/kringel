//! Frames, the stack and collections.

use kringel_bytecode::{Constant, Op, VerifiedProgram};

use super::programs::{Output, abc, fib, function, module, program, wide};
use super::*;
use crate::error::{ErrorKind, Raised, RunError};
use crate::vm::{Options, Vm};

mod storage;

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
fn a_failed_frame_cannot_continue() {
    let main = module(1, vec![abc(Op::Return, 0, 0, 0)]);
    let (mut vm, _) = new_vm(false);
    vm.start(&program(&[], vec![], vec![main])).unwrap();
    assert!(vm.execute().is_err());
    assert_eq!(vm.execute(), Ok(Value::NONE));
    assert!(vm.interpreter.frames.is_empty());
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
fn handler_cycle_checks_interrupts_and_slots_stay_rooted() {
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
    let cycle = program(&[], vec![], vec![body]);
    vm.start(&cycle).unwrap();
    vm.interrupt().request_stop();
    assert_eq!(vm.execute(), Err(Raised::Stopped));
    let old = vm.active_error();
    assert_ne!(old, Value::NONE);
    vm.interpreter.set_register(0, Value::NONE);
    vm.collect();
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

    // Every transfer goes directly to another raise. A host must be able
    // to bound this loop without an external cancellation request.
    vm.step_limit = Some(8);
    assert_eq!(vm.run(&cycle), Err(RunError::Limit(crate::Limit::Steps)));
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

/// Save a reference to the generator in its own locals. Only a protected
/// yield can run the optional cleanup code after the last global disappears.
fn generator_cycle(cleanup: &[kringel_bytecode::Instruction]) -> VerifiedProgram {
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
    let mut body = vec![
        wide(Op::LoadGlobal, 0, 0),
        wide(Op::LoadInt, 1, 7),
        abc(Op::Yield, 1, 2, 0),
        abc(Op::Return, 2, 0, 0),
    ];
    body.extend_from_slice(cleanup);
    let mut g = function("g", 0, &[], 256, body);
    g.kind = FunctionKind::Generator;
    if !cleanup.is_empty() {
        g.handlers.push(ExceptionHandler {
            start: 2,
            end: 3,
            target: 4,
            exc: 2,
            keep: 0,
        });
    }
    program(&["owner", "print", "saved", "exit"], vec![], vec![main, g])
}

#[test]
fn generator_cycle_without_cleanup_is_swept_immediately() {
    let (mut vm, _) = new_vm(false);
    vm.run(&generator_cycle(&[])).unwrap();
    let name = vm.intern("owner").unwrap();
    vm.collect();
    let before = vm.heap.live_objects();
    vm.interpreter.set_global(name, Value::NONE).unwrap();
    vm.collect();
    assert_eq!(vm.heap.pending_finalizers(), 0);
    assert_eq!(vm.heap.live_objects(), before - 2); // function and generator
}

#[test]
fn generator_finalizer_grows_stack_collects_and_resurrects_once() {
    let (mut vm, output) = new_vm(true);
    let start = generator_cycle(&[
        wide(Op::StoreGlobal, 0, 2),
        wide(Op::StoreGlobal, 2, 3),
        wide(Op::LoadGlobal, 3, 1),
        abc(Op::Move, 4, 1, 0),
        abc(Op::Call, 3, 3, 1),
        abc(Op::Reraise, 0, 0, 0),
        abc(Op::Return, 1, 0, 0),
    ]);
    vm.run(&start).unwrap();
    let name = vm.intern("owner").unwrap();
    let owner = vm.interpreter.global(name);
    vm.interpreter.set_global(name, Value::NONE).unwrap();
    vm.collect_and_check(&[], &[]);
    vm.collect();
    assert_eq!(vm.heap.pending_finalizers(), 1);
    assert_eq!(output.take(), "");
    vm.interpreter.shrink_stack().unwrap();

    // The interrupt happens immediately after entering this handler.
    // The interrupted exception must survive, without becoming the context
    // of GeneratorExit. The caller must reload its registers after cleanup.
    let mut main = module(
        3,
        vec![
            abc(Op::RaiseAssertion, 0, 0, 0),
            wide(Op::LoadGlobal, 1, 0),
            wide(Op::LoadInt, 2, 11),
            abc(Op::Call, 1, 1, 1),
            abc(Op::Reraise, 0, 0, 0),
            abc(Op::Return, 1, 0, 0),
        ],
    );
    main.handlers.push(ExceptionHandler {
        start: 0,
        end: 1,
        target: 1,
        exc: 0,
        keep: 0,
    });
    vm.interrupt().request_collection();
    let result = vm.run(&program(&["print"], vec![], vec![main]));
    let Err(RunError::Python(error)) = result else {
        panic!("unexpected {result:?}")
    };
    assert_eq!(error.kind, Some(ErrorKind::AssertionError));
    assert_eq!(output.take(), "7\n11\n");
    vm.collect();
    let saved = vm.intern("saved").unwrap();
    assert_eq!(vm.interpreter.global(saved), owner);
    let exit = vm.intern("exit").unwrap();
    let exit = vm.interpreter.global(exit);
    assert_eq!(
        vm.object::<crate::heap::ExceptionObject>(exit)
            .unwrap()
            .context,
        Value::NONE
    );
    assert!(matches!(
        vm.resume(owner, ResumeInput::Send(Value::NONE)),
        Ok(ResumeResult::Returned(Value::NONE))
    ));
    vm.close().unwrap();
    assert_eq!(output.take(), "");
}

#[test]
fn generator_stop_discards_queued_and_reachable_cleanup() {
    for queued in [true, false] {
        let (mut vm, output) = new_vm(false);
        vm.run(&generator_cycle(&[
            wide(Op::LoadGlobal, 3, 1),
            abc(Op::Call, 3, 3, 0),
            wide(Op::Jump, 0, -1),
        ]))
        .unwrap();
        let name = vm.intern("owner").unwrap();
        if queued {
            vm.interpreter.set_global(name, Value::NONE).unwrap();
            vm.collect();
            assert_eq!(vm.heap.pending_finalizers(), 1);
        }
        vm.interrupt().request_stop();
        assert_eq!(vm.run(&fib(3)), Err(RunError::Stopped));
        assert_eq!(vm.heap.pending_finalizers(), 0);
        if !queued {
            let owner = vm.interpreter.global(name);
            assert!(matches!(
                vm.resume(owner, ResumeInput::Send(Value::NONE)),
                Ok(ResumeResult::Returned(Value::NONE))
            ));
        }
        vm.run(&fib(3)).unwrap();
        vm.close().unwrap();
        assert_eq!(output.take(), "2\n");
    }
}

#[test]
fn generator_cleanup_retries_at_the_frame_limit() {
    let output = Output::default();
    let mut vm = Vm::new(Options {
        output: Box::new(output.clone()),
        recursion_limit: 2,
        collect_always: false,
    });
    vm.run(&generator_cycle(&[
        wide(Op::LoadGlobal, 3, 1),
        abc(Op::Move, 4, 1, 0),
        abc(Op::Call, 3, 3, 1),
        abc(Op::Return, 1, 0, 0),
    ]))
    .unwrap();
    let name = vm.intern("owner").unwrap();
    vm.interpreter.set_global(name, Value::NONE).unwrap();
    vm.start(&fib(2)).unwrap();
    vm.start(&fib(3)).unwrap();
    vm.collect();
    assert_eq!(vm.heap.pending_finalizers(), 1);
    vm.drain_finalizers().unwrap();
    assert_eq!(output.take(), "");
    vm.collect();
    vm.abandon_to(0);
    vm.finish(Ok(Value::NONE)).unwrap();
    vm.close().unwrap();
    assert_eq!(output.take(), "7\n");
}

#[test]
fn generator_cleanup_stop_in_native_code_does_not_reach_the_next_run() {
    use crate::native::{NativeSpec, Parameters};
    // Like a native fold, report Stopped without consuming the request.
    static STOP: NativeSpec = NativeSpec::new("saved", Parameters::NONE, |vm, _| {
        vm.interrupt().request_stop();
        vm.check_stop()?;
        Ok(Value::NONE)
    });
    let (mut vm, output) = new_vm(false);
    vm.add_function(&STOP).unwrap();
    vm.run(&generator_cycle(&[
        wide(Op::LoadGlobal, 3, 2),
        abc(Op::Call, 3, 3, 0),
        abc(Op::Return, 1, 0, 0),
    ]))
    .unwrap();
    let name = vm.intern("owner").unwrap();
    vm.interpreter.set_global(name, Value::NONE).unwrap();
    vm.collect();
    assert_eq!(vm.heap.pending_finalizers(), 1);
    assert_eq!(vm.finish(Ok(Value::NONE)), Err(RunError::Stopped));
    assert_eq!(vm.run(&fib(3)), Ok(()));
    assert_eq!(output.take(), "2\n");
}

#[test]
fn repeated_class_creation_consumes_ids_even_for_the_same_program() {
    let (mut vm, _) = new_vm(true);
    let code = program(
        &["C"],
        vec![Constant::Str("C".to_owned()), Constant::Tuple(vec![])],
        vec![
            module(
                3,
                vec![
                    wide(Op::MakeFunction, 0, 1),
                    wide(Op::LoadConst, 1, 0),
                    wide(Op::LoadConst, 2, 1),
                    abc(Op::MakeClass, 0, 0, 0),
                    wide(Op::StoreGlobal, 0, 0),
                    abc(Op::Return, 0, 0, 0),
                ],
            ),
            function(
                "C",
                1,
                &["namespace"],
                1,
                vec![wide(Op::LoadInt, 0, 0), abc(Op::Return, 0, 0, 0)],
            ),
        ],
    );
    vm.types.class_limit = TypeId::BUILT_IN_COUNT + 2;
    let name = vm.intern("C").unwrap();
    vm.run(&code).unwrap();
    let first = vm.interpreter.global(name);
    let old = vm.call(first, &[]).unwrap();
    let table = &mut vm.interpreter;
    let retained = table.handles.insert(old, &mut table.memory).unwrap();
    vm.run(&code).unwrap();
    let second = vm.interpreter.global(name);
    assert_ne!(first, second);
    vm.collect();
    let Err(RunError::Python(error)) = vm.run(&code) else {
        panic!("expected class table exhaustion");
    };
    assert_eq!(error.kind, Some(ErrorKind::MemoryError));
    assert_eq!(vm.interpreter.global(name), second);
    let old = vm.interpreter.handles.resolve(&retained).unwrap();
    assert_eq!(vm.type_value(vm.type_of(old)), first);
    let another = vm.call(first, &[]).unwrap();
    assert_eq!(vm.type_of(another), vm.type_of(old));
    assert!(TypeId::from_index(65_535).is_ok());
    assert!(TypeId::from_index(65_536).is_err());
}

#[test]
fn explicit_collection_releases_an_oversized_idle_stack() {
    let (mut vm, output) = new_vm(false);
    vm.interpreter.make_room(8192).unwrap();
    vm.collect_idle().unwrap();
    assert_eq!(vm.interpreter.stack.len(), FIRST_STACK_SIZE);
    assert_eq!(vm.interpreter.stack.capacity(), FIRST_STACK_SIZE);
    vm.run(&fib(3)).unwrap();
    assert_eq!(output.take(), "2\n");
}

#[test]
fn a_native_callback_cannot_swallow_a_nested_stop() {
    use crate::native::{Keywords, NativeSpec, Parameters};
    static STOP: NativeSpec = NativeSpec::new("stop", Parameters::NONE, |vm, _| {
        vm.interrupt().request_stop();
        Ok(Value::NONE)
    });
    static IGNORE: NativeSpec = NativeSpec::new("ignore", Parameters::NONE, |vm, _| {
        let name = vm.intern("inner").unwrap();
        let inner = vm.interpreter.global(name);
        let result = vm.call_values(inner, None, &[], Keywords::None);
        assert_eq!(result, Err(Raised::Stopped));
        Ok(Value::NONE)
    });
    let (mut vm, output) = new_vm(true);
    vm.add_function(&IGNORE).unwrap();
    vm.add_function(&STOP).unwrap();
    let inner = function(
        "inner",
        0,
        &[],
        1,
        vec![
            wide(Op::LoadGlobal, 0, 3),
            abc(Op::Call, 0, 0, 0),
            abc(Op::Return, 0, 0, 0),
        ],
    );
    let body = module(
        1,
        vec![
            wide(Op::MakeFunction, 0, 1),
            wide(Op::StoreGlobal, 0, 0),
            wide(Op::LoadGlobal, 0, 1),
            abc(Op::Call, 0, 0, 0),
            wide(Op::LoadGlobal, 0, 2),
            abc(Op::Call, 0, 0, 0),
            abc(Op::Return, 0, 0, 0),
        ],
    );
    let code = program(
        &["inner", "ignore", "print", "stop"],
        vec![],
        vec![body, inner],
    );
    assert_eq!(vm.run(&code), Err(RunError::Stopped));
    assert_eq!(vm.run(&fib(3)), Ok(()));
    assert_eq!(output.take(), "2\n");
}

#[test]
fn the_outer_call_owns_the_step_budget() {
    use crate::native::{Keywords, NativeSpec, Parameters};
    static IGNORE: NativeSpec = NativeSpec::new("ignore", Parameters::NONE, |vm, _| {
        let name = vm.intern("inner").unwrap();
        let inner = vm.interpreter.global(name);
        let _ = vm.call_values(inner, None, &[], Keywords::None);
        Ok(Value::NONE)
    });
    let (mut vm, output) = new_vm(false);
    vm.add_function(&IGNORE).unwrap();
    let inner = function(
        "inner",
        0,
        &[],
        1,
        vec![wide(Op::LoadInt, 0, 7), abc(Op::Return, 0, 0, 0)],
    );
    let body = module(
        1,
        vec![
            wide(Op::MakeFunction, 0, 1),
            wide(Op::StoreGlobal, 0, 0),
            wide(Op::LoadGlobal, 0, 1),
            abc(Op::Call, 0, 0, 0),
            wide(Op::LoadGlobal, 0, 2),
            abc(Op::Call, 0, 0, 0),
            abc(Op::Return, 0, 0, 0),
        ],
    );
    let code = program(&["inner", "ignore", "print"], vec![], vec![body, inner]);
    // Four outer instructions and one inner instruction. Rust ignores the
    // interruption at the inner return. The outer print must still be skipped.
    for count in [0, 5, 7] {
        vm.step_limit = Some(count);
        assert_eq!(vm.run(&code), Err(RunError::Limit(crate::Limit::Steps)));
        assert_eq!(output.take(), "");
    }
    vm.step_limit = Some(8);
    assert_eq!(vm.run(&code), Err(RunError::Limit(crate::Limit::Steps)));
    assert_eq!(output.take(), "\n");
    vm.step_limit = Some(9);
    for _ in 0..2 {
        assert_eq!(vm.run(&code), Ok(()));
        assert_eq!(output.take(), "\n");
    }
}

#[test]
fn a_handler_transfer_costs_one_step() {
    let (mut vm, _) = new_vm(true);
    let mut body = module(
        1,
        vec![abc(Op::RaiseAssertion, 0, 0, 0), abc(Op::Return, 0, 0, 0)],
    );
    body.handlers.push(ExceptionHandler {
        start: 0,
        end: 1,
        target: 1,
        keep: 0,
        exc: 0,
    });
    let code = program(&[], vec![], vec![body]);
    vm.step_limit = Some(2);
    assert_eq!(vm.run(&code), Err(RunError::Limit(crate::Limit::Steps)));
    vm.step_limit = Some(3);
    assert_eq!(vm.run(&code), Ok(()));
}

#[test]
fn shutdown_charges_the_finalizer_and_its_handler() {
    // One finalizer, one transfer to its handler and three instructions.
    let code = generator_cycle(&[
        wide(Op::LoadGlobal, 3, 1),
        abc(Op::Call, 3, 3, 0),
        abc(Op::Return, 1, 0, 0),
    ]);
    for (steps, expected) in [(0, ""), (3, ""), (4, "\n"), (5, "\n")] {
        let (mut vm, output) = new_vm(false);
        vm.run(&code).unwrap();
        vm.step_limit = Some(steps);
        let result = vm.close();
        if steps < 5 {
            assert_eq!(result, Err(RunError::Limit(crate::Limit::Steps)));
        } else {
            assert_eq!(result, Ok(()));
        }
        assert_eq!(output.take(), expected);
    }
}

#[test]
fn metered_backward_jumps_stay_on_a_fixed_stack() {
    let rounds = if cfg!(miri) { 2 } else { 20_000 };
    let code = big_loop(rounds);
    let (mut vm, output) = new_vm(false);
    // Two initial loads, eight operations per iteration, three for the
    // last loop test, then load, move, print, its one item and return.
    let budget = 10 + 8 * u64::try_from(rounds).unwrap();
    vm.step_limit = Some(budget - 2);
    assert_eq!(vm.run(&code), Err(RunError::Limit(crate::Limit::Steps)));
    assert_eq!(output.take(), "");
    vm.step_limit = Some(budget);
    vm.run(&code).unwrap();
    assert_eq!(output.take(), big_loop_output(rounds));
}
