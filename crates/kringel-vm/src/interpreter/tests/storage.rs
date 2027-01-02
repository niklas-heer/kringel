//! Deny each buffer replacement before any live registers or owners move.

use super::*;
use crate::heap::{Generator, GeneratorState};

fn freeze(vm: &mut Vm) -> usize {
    let used = vm.interpreter.memory.used();
    vm.interpreter.memory.set_limit(used);
    used
}

fn thaw(vm: &mut Vm) {
    vm.interpreter.memory.set_limit(usize::MAX);
}

#[test]
fn setup_and_nested_registers_charge_peak_and_refund_idle_capacity() {
    let initial = FIRST_STACK_SIZE.strict_mul(size_of::<Value>());
    assert!(Interpreter::try_new(Memory::new(initial.strict_sub(1))).is_err());
    let table = Interpreter::try_new(Memory::new(initial)).unwrap();
    assert_eq!(table.memory.used(), initial);

    let (mut vm, _) = new_vm(false);
    let used = freeze(&mut vm);
    vm.with_reserved_registers(1, &[Value::TRUE], |vm, start| {
        for count in [usize::MAX, FIRST_STACK_SIZE] {
            let result = vm.with_reserved_registers(count, &[], |_, _| panic!("entered body"));
            assert!(result.is_err());
            assert_eq!(vm.interpreter.reserved_end, 1);
            assert_eq!(vm.interpreter.register(start), Value::TRUE);
            assert_eq!(vm.interpreter.memory.used(), used);
        }
    })
    .unwrap();
    assert!(vm.is_at_rest());

    let large = 8192_usize.strict_mul(size_of::<Value>());
    vm.interpreter
        .memory
        .set_limit(used.strict_add(large).strict_sub(1));
    assert!(vm.interpreter.make_room(8192).is_err());
    vm.interpreter.memory.set_limit(used.strict_add(large));
    vm.interpreter.make_room(8192).unwrap();
    vm.reset();
    assert_eq!(
        vm.interpreter.memory.used(),
        used.strict_add(large).strict_sub(initial)
    );
    vm.interpreter.shrink_stack().unwrap();
    assert_eq!(vm.interpreter.memory.used(), used);
}

#[test]
fn frames_and_handlers_can_retry_without_losing_their_callers() {
    let (mut vm, _) = new_vm(false);
    let code = program(
        &[],
        vec![],
        vec![module(
            1,
            vec![wide(Op::LoadInt, 0, 7), abc(Op::Return, 0, 0, 0)],
        )],
    );
    let body = vm.load(Value::UNSET, &code).unwrap();
    freeze(&mut vm);
    assert!(vm.interpreter.push_module(body).is_err());
    assert!(vm.is_at_rest());
    thaw(&mut vm);
    vm.interpreter.push_module(body).unwrap();
    while vm.interpreter.depth() < vm.interpreter.frames.capacity() {
        vm.interpreter.push_module(body).unwrap();
    }
    let depth = vm.interpreter.depth();
    let used = freeze(&mut vm);
    assert!(vm.interpreter.push_module(body).is_err());
    assert_eq!(vm.interpreter.depth(), depth);
    assert!(vm.interpreter.push_exception(Value::NONE).is_err());
    assert_eq!(vm.interpreter.handled, []);
    assert_eq!(vm.interpreter.memory.used(), used);
    thaw(&mut vm);
    vm.interpreter.push_exception(Value::NONE).unwrap();
    vm.interpreter.push_module(body).unwrap();
    let grown = vm.interpreter.memory.used();
    assert_eq!(vm.execute(), Ok(Value::from_i32(7)));
    assert_eq!(vm.interpreter.pop_exception(), Ok(Value::NONE));
    vm.reset();
    assert_eq!(vm.interpreter.memory.used(), grown);
}

fn generator_program(registers: u16) -> VerifiedProgram {
    let main = module(
        2,
        vec![
            wide(Op::MakeFunction, 0, 1),
            wide(Op::LoadInt, 1, 42),
            abc(Op::Call, 0, 0, 1),
            wide(Op::StoreGlobal, 0, 0),
            abc(Op::Return, 0, 0, 0),
        ],
    );
    let mut g = function(
        "g",
        1,
        &["x"],
        registers,
        vec![abc(Op::Yield, 0, 1, 0), abc(Op::Return, 0, 0, 0)],
    );
    g.kind = FunctionKind::Generator;
    program(&["owner"], vec![], vec![main, g])
}

#[test]
fn generator_creation_and_activation_check_each_destination_before_moving_values() {
    let (mut vm, _) = new_vm(false);
    let code = generator_program(256);
    vm.start(&code).unwrap();
    vm.interpreter.make_room(257).unwrap();
    let name = vm.intern("owner").unwrap();
    let used = freeze(&mut vm);
    assert!(vm.execute().is_err());
    assert_eq!(vm.interpreter.global(name), Value::UNSET);
    assert_eq!(vm.interpreter.memory.used(), used);
    thaw(&mut vm);
    vm.run(&code).unwrap();
    let owner = vm.interpreter.global(name);
    vm.interpreter.shrink_stack().unwrap();

    // Deny the owner slot, then allow just that slot and deny the registers.
    let used = freeze(&mut vm);
    for extra in [0, size_of::<Value>()] {
        vm.interpreter.memory.set_limit(used.strict_add(extra));
        assert!(vm.resume(owner, ResumeInput::Send(Value::NONE)).is_err());
        assert_eq!(vm.interpreter.memory.used(), used.strict_add(extra));
        let g = vm.object::<Generator>(owner).unwrap();
        assert!(g.state == GeneratorState::Created);
        assert_eq!(g.registers[0], Value::from_i32(42));
        assert_eq!(vm.interpreter.running, []);
        assert!(vm.is_at_rest());
    }
    thaw(&mut vm);
    vm.collect();
    assert!(matches!(vm.resume(owner, ResumeInput::Send(Value::NONE)),
        Ok(ResumeResult::Yielded(value)) if value == Value::from_i32(42)));
}

#[test]
fn a_close_denied_before_activation_retries_on_the_next_drain() {
    let limit = usize::MAX - 1;
    let mut vm = Vm::try_new(crate::Engine::builder().options, limit).unwrap();
    vm.run(&generator_program(256)).unwrap();
    let name = vm.intern("owner").unwrap();
    let owner = vm.interpreter.global(name);
    vm.resume(owner, ResumeInput::Send(Value::NONE)).unwrap();
    vm.interpreter.shrink_stack().unwrap();
    let held = limit.strict_sub(vm.interrupt().retained());
    vm.interrupt().charge_memory(held).unwrap();
    assert_eq!(vm.close(), Err(RunError::Limit(crate::Limit::Memory)));
    assert_eq!(vm.heap.pending_finalizers(), 1);
    assert!(vm.object::<Generator>(owner).unwrap().state == GeneratorState::Suspended);
    vm.interrupt().release_memory(held);
    vm.collect_idle().unwrap();
    assert_eq!(vm.heap.pending_finalizers(), 0);
    assert!(vm.object::<Generator>(owner).unwrap().state == GeneratorState::Closed);
}

#[test]
fn suspended_handlers_move_only_after_both_reservations_succeed() {
    let (mut vm, _) = new_vm(false);
    let code = generator_program(2);
    vm.run(&code).unwrap();
    let name = vm.intern("owner").unwrap();
    let owner = vm.interpreter.global(name);
    let after = vm
        .activate(owner, 0, FrameKind::GeneratorEntry, Some(Value::NONE))
        .unwrap()
        .wrapping_add(1);
    vm.interpreter.push_exception(Value::NONE).unwrap();
    let used = freeze(&mut vm);
    assert!(vm.suspend_generator(after, 1).is_err());
    assert_eq!(vm.interpreter.running, [owner]);
    assert_eq!(vm.interpreter.handled, [Value::NONE]);
    assert_eq!(vm.interpreter.register(0), Value::from_i32(42));
    let g = vm.object::<Generator>(owner).unwrap();
    assert!(g.state == GeneratorState::Running);
    assert_eq!(g.handled, []);
    assert_eq!(g.registers[0], Value::UNSET);
    thaw(&mut vm);
    vm.suspend_generator(after, 1).unwrap();
    // The heap now owns the saved handler.
    assert_eq!(vm.interpreter.memory.used(), used);

    vm.interpreter.push_module(0).unwrap();
    vm.interpreter.push_exception(Value::TRUE).unwrap();
    freeze(&mut vm);
    assert!(vm.resume(owner, ResumeInput::Send(Value::NONE)).is_err());
    assert_eq!(vm.interpreter.handled, [Value::TRUE]);
    assert_eq!(vm.interpreter.depth(), 1);
    let g = vm.object::<Generator>(owner).unwrap();
    assert!(g.state == GeneratorState::Suspended);
    assert_eq!(g.handled, [Value::NONE]);
    assert_eq!(g.registers[0], Value::from_i32(42));
    thaw(&mut vm);
    vm.collect();
    assert!(matches!(vm.resume(owner, ResumeInput::Send(Value::NONE)),
        Ok(ResumeResult::Returned(value)) if value == Value::from_i32(42)));
    assert_eq!(vm.interpreter.pop_exception(), Ok(Value::TRUE));
}

#[test]
fn delegated_resume_preserves_both_suspended_frames_until_all_destinations_fit() {
    let (mut vm, _) = new_vm(false);
    let code = generator_program(2);
    let name = vm.intern("owner").unwrap();
    vm.run(&code).unwrap();
    let child = vm.interpreter.global(name);
    let mut parent = function(
        "parent",
        0,
        &[],
        3,
        vec![
            wide(Op::LoadGlobal, 0, 0),
            abc(Op::Delegate, 0, 0, 0),
            abc(Op::PushNoExc, 0, 0, 0),
            wide(Op::LoadSpecial, 1, 0),
            abc(Op::Send, 2, 0, 1),
            wide(Op::Jump, 0, 2),
            abc(Op::Yield, 2, 1, 0),
            wide(Op::Jump, 0, -4),
            abc(Op::PopExc, 0, 0, 0),
            abc(Op::Return, 2, 0, 0),
        ],
    );
    parent.kind = FunctionKind::Generator;
    let main = module(
        1,
        vec![
            wide(Op::MakeFunction, 0, 1),
            abc(Op::Call, 0, 0, 0),
            wide(Op::StoreGlobal, 0, 1),
            abc(Op::Return, 0, 0, 0),
        ],
    );
    vm.run(&program(&["owner", "parent"], vec![], vec![main, parent]))
        .unwrap();
    let name = vm.intern("parent").unwrap();
    let parent = vm.interpreter.global(name);
    let send = ResumeInput::Send(Value::NONE);
    assert!(
        matches!(vm.resume(parent, send), Ok(ResumeResult::Yielded(value)) if value == Value::from_i32(42))
    );

    // Fill each destination with outer calls. Releasing those calls must
    // allow the very same suspended Send to finish under the same limit.
    let used = freeze(&mut vm);
    while vm.interpreter.depth() < vm.interpreter.frames.capacity() {
        vm.interpreter.push_module(0).unwrap();
    }
    assert!(vm.resume(parent, send).is_err());
    vm.abandon_to(1);
    vm.interpreter.push_exception(Value::NONE).unwrap();
    assert!(vm.resume(parent, send).is_err());
    // Forwarding close would defer the parent's handlers. It must still
    // check their destination before touching either generator.
    assert!(
        vm.activate(parent, 0, FrameKind::GeneratorEntry, None)
            .is_err()
    );
    vm.abandon_to(0);
    vm.collect();
    let g = vm.object::<Generator>(parent).unwrap();
    assert!(g.state == GeneratorState::Suspended);
    assert_eq!(g.pc, 7);
    assert_eq!(g.delegate_pc, Some(4));
    assert_eq!(g.delegate, child);
    assert_eq!(g.registers[0], child);
    assert_eq!(g.handled, [Value::NONE]);
    let g = vm.object::<Generator>(child).unwrap();
    assert!(g.state == GeneratorState::Suspended);
    assert_eq!(g.pc, 1);
    assert_eq!(g.registers[0], Value::from_i32(42));
    assert_eq!(vm.interpreter.memory.used(), used);
    assert!(
        matches!(vm.resume(parent, send), Ok(ResumeResult::Returned(value)) if value == Value::from_i32(42))
    );
    assert!(vm.is_at_rest());
}

#[test]
fn cleanup_uses_a_separate_charged_handler_buffer() {
    let (mut vm, _) = new_vm(false);
    let mut code = generator_program(2).program().clone();
    code.functions[1]
        .instructions
        .insert(0, abc(Op::PushNoExc, 0, 0, 0));
    let code = code.verify().unwrap();
    let name = vm.intern("owner").unwrap();
    vm.run(&code).unwrap();
    let owner = vm.interpreter.global(name);
    let send = ResumeInput::Send(Value::NONE);
    assert!(matches!(
        vm.resume(owner, send),
        Ok(ResumeResult::Yielded(_))
    ));
    assert_eq!(vm.interpreter.handled.capacity(), 1);
    let used = freeze(&mut vm);
    assert!(vm.close().is_err());
    assert_eq!(vm.interpreter.handled.capacity(), 1);
    assert_eq!(vm.interpreter.interrupted.capacity(), 0);
    assert_eq!(vm.interpreter.memory.used(), used);
    thaw(&mut vm);
    assert!(
        matches!(vm.resume(owner, send), Ok(ResumeResult::Returned(value)) if value == Value::from_i32(42))
    );

    for _ in 0..2 {
        vm.run(&code).unwrap();
        let owner = vm.interpreter.global(name);
        assert!(matches!(
            vm.resume(owner, send),
            Ok(ResumeResult::Yielded(_))
        ));
        vm.close().unwrap();
        assert_eq!(vm.interpreter.handled.capacity(), 1);
        assert_eq!(vm.interpreter.interrupted.capacity(), 1);
        assert_eq!(
            vm.interpreter.memory.used(),
            used.strict_add(size_of::<Value>())
        );
    }
}

#[test]
fn heap_budget_keeps_saved_handlers_and_registers_charged_until_close() {
    let mut vm = Vm::try_new(crate::Engine::builder().options, usize::MAX - 1).unwrap();
    vm.run(&generator_program(2)).unwrap();
    let name = vm.intern("owner").unwrap();
    let owner = vm.interpreter.global(name);
    let after = vm
        .activate(owner, 0, FrameKind::GeneratorEntry, Some(Value::NONE))
        .unwrap()
        .wrapping_add(1);
    vm.interpreter.push_exception(Value::NONE).unwrap();
    let before = vm.interrupt().retained();
    vm.suspend_generator(after, 1).unwrap();
    assert_eq!(vm.interrupt().retained(), before + size_of::<Value>());
    vm.resume(owner, ResumeInput::Send(Value::NONE)).unwrap();
    assert_eq!(vm.interrupt().retained(), before - 2 * size_of::<Value>());
    vm.heap.release_generator(owner);
    assert_eq!(vm.interrupt().retained(), before - 2 * size_of::<Value>());
}

#[test]
fn table_budget_denied_global_name_does_not_publish_a_slot() {
    use crate::heap::Interrupt;
    use crate::types::shape::Symbol;
    use std::sync::Arc;

    const LIMIT: usize = usize::MAX - 1;
    let account = Arc::new(Interrupt::with_memory_limit(LIMIT));
    let mut memory = Memory::new(usize::MAX);
    memory.attach(&account).unwrap();
    let mut table = Interpreter::try_new(memory).unwrap();
    table.memory.reserve(&mut table.globals, 1).unwrap();
    table.memory.reserve(&mut table.is_own, 1).unwrap();
    let held = LIMIT.strict_sub(account.retained());
    account.charge_memory(held).unwrap();
    let name = Symbol(123);
    assert_eq!(table.set_global(name, Value::TRUE), Err(Raised::Stopped));
    assert!(account.take_memory_denial());
    assert!(table.globals.is_empty() && table.is_own.is_empty());
    assert_eq!(table.built_ins.position(name), None);
    account.release_memory(held);
    table.set_global(name, Value::TRUE).unwrap();
    assert_eq!(table.global(name), Value::TRUE);
    drop(table);
    assert_eq!(account.retained(), 0);
}
