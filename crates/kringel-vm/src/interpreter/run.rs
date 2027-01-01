//! The main loop, and what it does when a program ends early.
//!
//! Each bytecode operation has its own handler function in [`HANDLERS`]. In release builds
//! (outside Miri), every handler ends with a tail call to the next handler, giving each
//! operation its own indirect branch instead of routing every instruction through one shared
//! jump. In debug builds and under Miri, where tail-call optimization does not run, handlers
//! return the next state to a trampoline loop in [`Vm::execute`] so deep loops never grow
//! the Rust call stack.

#![allow(
    unsafe_code,
    reason = "checking every register and instruction again would slow down each step"
)]
#![allow(
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_sign_loss,
    reason = "register positions are far below the limits of usize, an i32 fits into an isize, \
              and no index in a linked instruction is negative"
)]

use std::ptr;

use kringel_bytecode::{Instruction, Op, VerifiedProgram, is_missing_built_in};

use super::arguments::Given;
use super::instructions::unknown_instruction;
use super::items::check_set;
use super::{Code, Frame, FrameKind, Site, numbers};
use crate::error::{ErrorKind, Raised, RunError, TraceEntry};
use crate::heap::{CellObject, Function, Instance, NativeFunction, NativeKind, Type, TypeId};
use crate::int::small;
use crate::native::{Args, Keywords};
use crate::types::{Comparison, Operator, Special, UnaryOperator, dict, is_built_in, list, str};
use crate::value::{Truth, Value};
use crate::vm::Vm;

/// Running programs.
impl Vm {
    pub fn run(&mut self, program: &VerifiedProgram) -> Result<(), RunError> {
        self.reset();
        // The program may not contain a call or a loop, which check this too.
        if self.take_stop_request() {
            return Err(RunError::Stopped);
        }
        let result = self.start(program).and_then(|()| self.execute());
        self.interpreter.reset();
        self.finish(result)
    }

    /// Loads a program and adds a frame for its module body.
    pub(super) fn start(&mut self, program: &VerifiedProgram) -> Result<(), Raised> {
        let index = self.load(program)?;
        if self.interpreter.depth() >= self.recursion_limit() {
            return Err(Raised::recursion_error());
        }
        self.interpreter.push_module(index)
    }

    /// Ends a run: uses up a stop request, so that it cannot stop the next program.
    ///
    /// The main loop does not notice a request that comes after its last check. An
    /// exception wins over the request, because its details would be lost.
    pub(super) fn finish(&self, result: Result<Value, Raised>) -> Result<(), RunError> {
        let must_stop = self.take_stop_request();
        match result {
            Ok(_) if must_stop => Err(RunError::Stopped),
            Ok(_) => Ok(()),
            Err(raised) => Err(raised.into()),
        }
    }

    /// Handles all requests, and returns whether the program must stop.
    #[cold]
    #[inline(never)]
    fn handle_interrupts(&mut self, next: *const Instruction) -> bool {
        self.set_next(next);
        self.maybe_collect();
        self.take_stop_request()
    }

    fn set_next(&mut self, next: *const Instruction) {
        if let Some(frame) = self.interpreter.frames.last_mut() {
            frame.next = next;
        }
    }

    /// Returns the first register of the innermost frame. The pointer is valid until the
    /// stack moves.
    ///
    /// # Safety
    ///
    /// At least one frame must be active on `self.interpreter.frames`.
    #[inline]
    unsafe fn current_registers(&mut self) -> *mut Value {
        // SAFETY: Caller guarantees `frames` is non-empty, and `base` is inside `stack` by
        // rule 3.
        let base = unsafe { self.interpreter.frames.last().unwrap_unchecked().base };
        // SAFETY: The position is inside the stack by rule 3.
        unsafe { self.interpreter.stack.as_mut_ptr().add(base) }
    }
}

/// Newtype to break the recursive type alias between [`Handler`] and the dispatch table.
#[derive(Clone, Copy)]
#[repr(transparent)]
struct Table(*const Handler);

/// What a handler returns.
///
/// In release builds outside Miri, every handler tail-calls the next one and returns the
/// final `Value` directly (or [`Value::UNSET`] when an error was stored through `error`).
/// In debug builds and Miri, handlers return [`Step::Next`] to the trampoline loop.
#[cfg(all(not(debug_assertions), not(miri)))]
type Step = Value;

#[cfg(any(debug_assertions, miri))]
enum Step {
    Next {
        next: *const Instruction,
        registers: *mut Value,
        sites: *const Site,
    },
    Done(Value),
}

/// Every handler shares this six-argument signature so all arguments stay in registers on
/// both arm64 and x86-64 System V, enabling sibling tail calls without stack frames.
type Handler =
    fn(&mut Vm, *const Instruction, *mut Value, *const Site, Table, *mut Option<Raised>) -> Step;

const HANDLER_COUNT: usize = Op::ALL.len();

const fn handler_for(op: Op) -> Handler {
    match op {
        Op::LoadConst => op_load_const,
        Op::LoadInt => op_load_int,
        Op::LoadSpecial => op_load_special,
        Op::Move => op_move,
        Op::LoadGlobal => op_load_global,
        Op::StoreGlobal => op_store_global,
        Op::CheckLocal => op_check_local,
        Op::Add | Op::InPlaceAdd => op_add,
        Op::Sub | Op::InPlaceSub => op_sub,
        Op::Mul | Op::InPlaceMul => op_mul,
        Op::FloorDiv | Op::InPlaceFloorDiv => op_floor_div,
        Op::Mod | Op::InPlaceMod => op_mod,
        Op::Eq => op_eq,
        Op::Ne => op_ne,
        Op::Lt => op_lt,
        Op::Le => op_le,
        Op::Gt => op_gt,
        Op::Ge => op_ge,
        Op::Is => op_is,
        Op::IsNot => op_is_not,
        Op::Neg => op_neg,
        Op::Not => op_not,
        Op::Jump => op_jump,
        Op::JumpIfFalse => op_jump_if_false,
        Op::JumpIfTrue => op_jump_if_true,
        Op::JumpIfSet => op_jump_if_set,
        Op::Call => op_call,
        Op::CallMethod => op_call_method,
        Op::Return => op_return,
        Op::ForIter => op_for_iter,
        Op::GetItem => op_get_item,
        Op::SetItem => op_set_item,
        Op::GetAttr => op_get_attr,
        Op::SetAttr => op_set_attr,
        Op::LoadMethod => op_load_method,
        Op::LoadCell => op_load_cell,
        Op::StoreCell => op_store_cell,
        Op::BuildList | Op::BuildTuple | Op::BuildSlice => op_build,
        Op::ListAppend => op_list_append,
        Op::KeywordNames => op_keyword_names,
        _ => op_other,
    }
}

#[allow(
    clippy::indexing_slicing,
    reason = "compile-time table build indexed by Op::ALL discriminants"
)]
static HANDLERS: [Handler; HANDLER_COUNT] = {
    let mut table = [op_other as Handler; HANDLER_COUNT];
    let mut index = 0;
    while index < HANDLER_COUNT {
        let op = Op::ALL[index];
        table[op as usize] = handler_for(op);
        index += 1;
    }
    table
};

#[cfg(all(not(debug_assertions), not(miri)))]
#[allow(
    clippy::inline_always,
    reason = "each handler must emit its own indirect tail branch"
)]
#[inline(always)]
fn dispatch(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to an instruction by rules 1 and 5, and `op` is in `0..HANDLER_COUNT`.
    let op = unsafe { (*next).op as usize };
    // SAFETY: `table` points to `HANDLERS`, which has `HANDLER_COUNT` entries.
    let handler = unsafe { *table.0.add(op) };
    handler(vm, next, registers, sites, table, error)
}

#[cfg(any(debug_assertions, miri))]
#[inline]
const fn dispatch(
    _vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    _table: Table,
    _error: *mut Option<Raised>,
) -> Step {
    Step::Next {
        next,
        registers,
        sites,
    }
}

#[cfg(all(not(debug_assertions), not(miri)))]
#[inline]
const fn done(value: Value) -> Step {
    value
}

#[cfg(any(debug_assertions, miri))]
#[inline]
const fn done(value: Value) -> Step {
    Step::Done(value)
}

#[cold]
#[inline(never)]
fn fail_unwind(
    vm: &mut Vm,
    next: *const Instruction,
    error: *mut Option<Raised>,
    raised: Raised,
) -> Step {
    // SAFETY: `next` points to the instruction that failed, so `next.add(1)` is at most
    // one past the end of its function by rule 1.
    let unwound = vm.unwind(raised, unsafe { next.add(1) });
    // SAFETY: `error` points to the `Option<Raised>` slot on `execute`'s stack.
    unsafe { *error = Some(unwound) };
    done(Value::UNSET)
}

#[cold]
#[inline(never)]
fn fail_unset(
    vm: &mut Vm,
    next: *const Instruction,
    _registers: *mut Value,
    _sites: *const Site,
    _table: Table,
    error: *mut Option<Raised>,
) -> Step {
    fail_unwind(vm, next, error, Raised::unset())
}

#[cold]
#[inline(never)]
fn fail_recursion(
    vm: &mut Vm,
    next: *const Instruction,
    _registers: *mut Value,
    _sites: *const Site,
    _table: Table,
    error: *mut Option<Raised>,
) -> Step {
    fail_unwind(vm, next, error, Raised::recursion_error())
}

#[cold]
#[inline(never)]
fn fail_missing_global(
    vm: &mut Vm,
    next: *const Instruction,
    _registers: *mut Value,
    _sites: *const Site,
    _table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to the `LoadGlobal` instruction.
    let slot = unsafe { (*next).value() } as usize;
    let raised = vm.missing_global(slot);
    fail_unwind(vm, next, error, raised)
}

#[cold]
#[inline(never)]
fn fail_unbound_local(
    vm: &mut Vm,
    next: *const Instruction,
    _registers: *mut Value,
    _sites: *const Site,
    _table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to the `CheckLocal` instruction.
    let local = unsafe { (*next).a };
    let raised = vm.unbound_local(local);
    fail_unwind(vm, next, error, raised)
}

#[cold]
#[inline(never)]
fn op_interrupt(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    if vm.handle_interrupts(next) {
        // SAFETY: `error` points to `execute`'s slot.
        unsafe { *error = Some(Raised::Stopped) };
        return done(Value::UNSET);
    }
    dispatch(vm, next, registers, sites, table, error)
}

fn op_load_const(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to a valid instruction by rules 1 and 5.
    let ins = unsafe { *next };
    let index = ins.value() as usize;
    // SAFETY: The constant exists by rule 1.
    let value = unsafe { *vm.interpreter.constants.get_unchecked(index) };
    // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
    let next = unsafe { next.add(1) };
    // SAFETY: Destination register is in bounds by rule 1.
    unsafe { *registers.add(usize::from(ins.a)) = value };
    dispatch(vm, next, registers, sites, table, error)
}

fn op_load_int(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to a valid instruction by rules 1 and 5.
    let ins = unsafe { *next };
    // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
    let next = unsafe { next.add(1) };
    // SAFETY: Destination register is in bounds by rule 1.
    unsafe { *registers.add(usize::from(ins.a)) = Value::from_i32(ins.value()) };
    dispatch(vm, next, registers, sites, table, error)
}

fn op_load_special(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to a valid instruction by rules 1 and 5.
    let ins = unsafe { *next };
    let value = match ins.value() {
        0 => Value::NONE,
        1 => Value::FALSE,
        2 => Value::TRUE,
        3 => Value::ELLIPSIS,
        _ => Value::NOT_IMPLEMENTED,
    };
    // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
    let next = unsafe { next.add(1) };
    // SAFETY: Destination register is in bounds by rule 1.
    unsafe { *registers.add(usize::from(ins.a)) = value };
    dispatch(vm, next, registers, sites, table, error)
}

fn op_move(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to a valid instruction by rules 1 and 5.
    let ins = unsafe { *next };
    // SAFETY: Source register is in bounds by rule 1.
    let value = unsafe { *registers.add(usize::from(ins.b)) };
    if value == Value::UNSET {
        return fail_unset(vm, next, registers, sites, table, error);
    }
    // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
    let next = unsafe { next.add(1) };
    // SAFETY: Destination register is in bounds by rule 1.
    unsafe { *registers.add(usize::from(ins.a)) = value };
    dispatch(vm, next, registers, sites, table, error)
}

fn op_load_global(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to a valid instruction by rules 1 and 5.
    let ins = unsafe { *next };
    let slot = ins.value() as usize;
    // SAFETY: The global exists by rule 1. Reading through `globals` here avoids a cached
    // pointer that could dangle when Step 4 loads new code.
    let value = unsafe { *vm.interpreter.globals.get_unchecked(slot) };
    if value == Value::UNSET {
        return fail_missing_global(vm, next, registers, sites, table, error);
    }
    // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
    let next = unsafe { next.add(1) };
    // SAFETY: Destination register is in bounds by rule 1.
    unsafe { *registers.add(usize::from(ins.a)) = value };
    dispatch(vm, next, registers, sites, table, error)
}

fn op_store_global(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to a valid instruction by rules 1 and 5.
    let ins = unsafe { *next };
    // SAFETY: Source register is in bounds by rule 1.
    let value = unsafe { *registers.add(usize::from(ins.a)) };
    if value == Value::UNSET {
        return fail_unset(vm, next, registers, sites, table, error);
    }
    let slot = ins.value() as usize;
    // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
    let next = unsafe { next.add(1) };
    // SAFETY: The global and `is_own` slot exist by rule 1.
    unsafe {
        *vm.interpreter.globals.get_unchecked_mut(slot) = value;
        *vm.interpreter.is_own.get_unchecked_mut(slot) = true;
    }
    dispatch(vm, next, registers, sites, table, error)
}

fn op_check_local(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to a valid instruction by rules 1 and 5.
    let local = unsafe { (*next).a };
    // SAFETY: Register is in bounds by rule 1.
    if unsafe { *registers.add(usize::from(local)) } == Value::UNSET {
        return fail_unbound_local(vm, next, registers, sites, table, error);
    }
    // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
    let next = unsafe { next.add(1) };
    dispatch(vm, next, registers, sites, table, error)
}

#[cold]
#[inline(never)]
fn op_slow_binary(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to a valid instruction by rules 1 and 5.
    let ins = unsafe { *next };
    // SAFETY: Operand registers are in bounds by rule 1.
    let left = unsafe { *registers.add(usize::from(ins.b)) };
    // SAFETY: Operand registers are in bounds by rule 1.
    let right = unsafe { *registers.add(usize::from(ins.c)) };
    let value = match vm.slow_operator(ins.op, left, right) {
        Ok(value) => value,
        Err(raised) => return fail_unwind(vm, next, error, raised),
    };
    // SAFETY: An active frame is running.
    let registers = unsafe { vm.current_registers() };
    // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
    let next = unsafe { next.add(1) };
    // SAFETY: Destination register is in bounds by rule 1.
    unsafe { *registers.add(usize::from(ins.a)) = value };
    dispatch(vm, next, registers, sites, table, error)
}

macro_rules! define_binary_op {
    ($name:ident, $small:path) => {
        fn $name(
            vm: &mut Vm,
            next: *const Instruction,
            registers: *mut Value,
            sites: *const Site,
            table: Table,
            error: *mut Option<Raised>,
        ) -> Step {
            // SAFETY: `next` points to a valid instruction by rules 1 and 5.
            let ins = unsafe { *next };
            // SAFETY: Operand registers are in bounds by rule 1.
            let left = unsafe { *registers.add(usize::from(ins.b)) };
            // SAFETY: Operand registers are in bounds by rule 1.
            let right = unsafe { *registers.add(usize::from(ins.c)) };
            if let Some(value) = $small(left, right) {
                // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
                let next = unsafe { next.add(1) };
                // SAFETY: Destination register is in bounds by rule 1.
                unsafe { *registers.add(usize::from(ins.a)) = value };
                return dispatch(vm, next, registers, sites, table, error);
            }
            op_slow_binary(vm, next, registers, sites, table, error)
        }
    };
}

define_binary_op!(op_add, small::add);
define_binary_op!(op_sub, small::sub);
define_binary_op!(op_mul, small::mul);
define_binary_op!(op_floor_div, small::floor_div);
define_binary_op!(op_mod, small::modulo);

#[cold]
#[inline(never)]
fn op_slow_cmp(
    vm: &mut Vm,
    next: *const Instruction,
    _registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to a valid instruction by rules 1 and 5.
    let ins = unsafe { *next };
    let value = match vm.slow_comparison(ins) {
        Ok(value) => value,
        Err(raised) => return fail_unwind(vm, next, error, raised),
    };
    // SAFETY: An active frame is running.
    let registers = unsafe { vm.current_registers() };
    // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
    let next = unsafe { next.add(1) };
    // SAFETY: Destination register is in bounds by rule 1.
    unsafe { *registers.add(usize::from(ins.a)) = value };
    dispatch(vm, next, registers, sites, table, error)
}

macro_rules! define_cmp_op {
    ($name:ident, $cmp:path) => {
        fn $name(
            vm: &mut Vm,
            next: *const Instruction,
            registers: *mut Value,
            sites: *const Site,
            table: Table,
            error: *mut Option<Raised>,
        ) -> Step {
            // SAFETY: `next` points to a valid instruction by rules 1 and 5.
            let ins = unsafe { *next };
            // SAFETY: Operand registers are in bounds by rule 1.
            let left = unsafe { *registers.add(usize::from(ins.b)) };
            // SAFETY: Operand registers are in bounds by rule 1.
            let right = unsafe { *registers.add(usize::from(ins.c)) };
            if let Some(value) = small::compare(left, right, $cmp) {
                // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
                let next = unsafe { next.add(1) };
                // SAFETY: Destination register is in bounds by rule 1.
                unsafe { *registers.add(usize::from(ins.a)) = value };
                return dispatch(vm, next, registers, sites, table, error);
            }
            op_slow_cmp(vm, next, registers, sites, table, error)
        }
    };
}

define_cmp_op!(op_eq, i64::eq);
define_cmp_op!(op_ne, i64::ne);
define_cmp_op!(op_lt, i64::lt);
define_cmp_op!(op_le, i64::le);
define_cmp_op!(op_gt, i64::gt);
define_cmp_op!(op_ge, i64::ge);

fn op_is(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to a valid instruction by rules 1 and 5.
    let ins = unsafe { *next };
    // SAFETY: Operand registers are in bounds by rule 1.
    let is_same =
        unsafe { *registers.add(usize::from(ins.b)) == *registers.add(usize::from(ins.c)) };
    // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
    let next = unsafe { next.add(1) };
    // SAFETY: Destination register is in bounds by rule 1.
    unsafe { *registers.add(usize::from(ins.a)) = Value::bool(is_same) };
    dispatch(vm, next, registers, sites, table, error)
}

fn op_is_not(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to a valid instruction by rules 1 and 5.
    let ins = unsafe { *next };
    // SAFETY: Operand registers are in bounds by rule 1.
    let is_same =
        unsafe { *registers.add(usize::from(ins.b)) == *registers.add(usize::from(ins.c)) };
    // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
    let next = unsafe { next.add(1) };
    // SAFETY: Destination register is in bounds by rule 1.
    unsafe { *registers.add(usize::from(ins.a)) = Value::bool(!is_same) };
    dispatch(vm, next, registers, sites, table, error)
}

fn op_neg(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to a valid instruction by rules 1 and 5.
    let ins = unsafe { *next };
    // SAFETY: Operand register is in bounds by rule 1.
    let operand = unsafe { *registers.add(usize::from(ins.b)) };
    if let Some(value) = small::negate(operand) {
        // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
        let next = unsafe { next.add(1) };
        // SAFETY: Destination register is in bounds by rule 1.
        unsafe { *registers.add(usize::from(ins.a)) = value };
        return dispatch(vm, next, registers, sites, table, error);
    }
    op_other(vm, next, registers, sites, table, error)
}

fn op_not(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to a valid instruction by rules 1 and 5.
    let ins = unsafe { *next };
    // SAFETY: Operand register is in bounds by rule 1.
    let value = match unsafe { *registers.add(usize::from(ins.b)) } {
        Value::TRUE => Value::FALSE,
        Value::FALSE | Value::NONE => Value::TRUE,
        _ => return op_other(vm, next, registers, sites, table, error),
    };
    // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
    let next = unsafe { next.add(1) };
    // SAFETY: Destination register is in bounds by rule 1.
    unsafe { *registers.add(usize::from(ins.a)) = value };
    dispatch(vm, next, registers, sites, table, error)
}

fn op_jump(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to a valid jump instruction by rules 1 and 5.
    let distance = unsafe { (*next).value() };
    // SAFETY: Jump target stays inside the function by rule 1.
    let next = unsafe { next.offset(distance as isize + 1) };
    if distance < 0 && vm.interrupt().is_any_requested() {
        return op_interrupt(vm, next, registers, sites, table, error);
    }
    dispatch(vm, next, registers, sites, table, error)
}

fn op_jump_if_false(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to a valid instruction by rules 1 and 5.
    let ins = unsafe { *next };
    // SAFETY: Operand register is in bounds by rule 1.
    match unsafe { *registers.add(usize::from(ins.a)) } {
        Value::TRUE => {
            // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
            let next = unsafe { next.add(1) };
            dispatch(vm, next, registers, sites, table, error)
        }
        Value::FALSE | Value::NONE => {
            let distance = ins.value();
            // SAFETY: Jump target stays inside the function by rule 1.
            let next = unsafe { next.offset(distance as isize + 1) };
            if distance < 0 && vm.interrupt().is_any_requested() {
                return op_interrupt(vm, next, registers, sites, table, error);
            }
            dispatch(vm, next, registers, sites, table, error)
        }
        _ => op_other(vm, next, registers, sites, table, error),
    }
}

fn op_jump_if_true(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to a valid instruction by rules 1 and 5.
    let ins = unsafe { *next };
    // SAFETY: Operand register is in bounds by rule 1.
    match unsafe { *registers.add(usize::from(ins.a)) } {
        Value::TRUE => {
            let distance = ins.value();
            // SAFETY: Jump target stays inside the function by rule 1.
            let next = unsafe { next.offset(distance as isize + 1) };
            if distance < 0 && vm.interrupt().is_any_requested() {
                return op_interrupt(vm, next, registers, sites, table, error);
            }
            dispatch(vm, next, registers, sites, table, error)
        }
        Value::FALSE | Value::NONE => {
            // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
            let next = unsafe { next.add(1) };
            dispatch(vm, next, registers, sites, table, error)
        }
        _ => op_other(vm, next, registers, sites, table, error),
    }
}

fn op_jump_if_set(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to a valid instruction by rules 1 and 5.
    let ins = unsafe { *next };
    // SAFETY: Operand register is in bounds by rule 1.
    if unsafe { *registers.add(usize::from(ins.a)) } != Value::UNSET {
        let distance = ins.value();
        // SAFETY: Jump target stays inside the function by rule 1.
        let next = unsafe { next.offset(distance as isize + 1) };
        if distance < 0 && vm.interrupt().is_any_requested() {
            return op_interrupt(vm, next, registers, sites, table, error);
        }
        return dispatch(vm, next, registers, sites, table, error);
    }
    // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
    let next = unsafe { next.add(1) };
    dispatch(vm, next, registers, sites, table, error)
}

#[allow(
    clippy::inline_always,
    clippy::too_many_arguments,
    reason = "inlined into the two leaf call handlers so plain calls stay frame-free"
)]
#[inline(always)]
fn enter_plain(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
    result_reg: u16,
    first: usize,
    count: usize,
    code: *const Code,
    fallback: Handler,
) -> Step {
    // SAFETY: The code lives as long as the engine by rule 2.
    let code_ref = unsafe { &*code };
    // SAFETY: `first..first + count` are registers of the caller by rule 1.
    let arguments = unsafe { registers.add(first) };
    // SAFETY: Every index in `0..count` is inside the caller's registers.
    if (0..count).any(|index| unsafe { *arguments.add(index) } == Value::UNSET) {
        return fail_unset(vm, next, registers, sites, table, error);
    }
    let depth = vm.interpreter.frames.len();
    if depth >= vm.recursion_limit() {
        return fail_recursion(vm, next, registers, sites, table, error);
    }
    if depth == vm.interpreter.frames.capacity() {
        return fallback(vm, next, registers, sites, table, error);
    }
    // SAFETY: An active frame is running.
    let current = unsafe { vm.interpreter.frames.last_mut().unwrap_unchecked() };
    let base = current.base + first;
    let end = base + usize::from(code_ref.registers);
    if end > vm.interpreter.stack.len() {
        return fallback(vm, next, registers, sites, table, error);
    }
    // SAFETY: By rule 1, the instruction after this call stays inside the function.
    current.next = unsafe { next.add(1) };
    // SAFETY: `end <= stack.len()`, so the registers of the new frame are inside `stack`.
    let registers = unsafe { vm.interpreter.stack.as_mut_ptr().add(base) };
    for index in count..usize::from(code_ref.registers) {
        // A normal write becomes a call to `bzero`, which takes longer than setting the few
        // registers that most functions have.
        // SAFETY: `index < code_ref.registers` and `base + code_ref.registers <= stack.len()`.
        unsafe { registers.add(index).write_volatile(Value::UNSET) };
    }
    let next = code_ref.instructions.as_ptr();
    let sites = code_ref.sites.as_ptr();
    // SAFETY: `depth < frames.capacity()` was checked above.
    unsafe {
        vm.interpreter.frames.as_mut_ptr().add(depth).write(Frame {
            next,
            code,
            base,
            result: result_reg,
            kind: FrameKind::Call,
        });
        vm.interpreter.frames.set_len(depth + 1);
    }
    if vm.interrupt().is_any_requested() {
        return op_interrupt(vm, next, registers, sites, table, error);
    }
    dispatch(vm, next, registers, sites, table, error)
}

fn op_call(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to a valid `Call` instruction by rules 1 and 5.
    let ins = unsafe { *next };
    // SAFETY: Callee register is in bounds by rule 1.
    let callee = unsafe { *registers.add(usize::from(ins.b)) };
    let first = usize::from(ins.b) + 1;
    let count = usize::from(ins.c);
    if let Some(code) = vm.plain_code(callee, count) {
        return enter_plain(
            vm,
            next,
            registers,
            sites,
            table,
            error,
            ins.a,
            first,
            count,
            code,
            op_call_other,
        );
    }
    op_call_other(vm, next, registers, sites, table, error)
}

fn op_call_method(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to a valid `CallMethod` instruction by rules 1 and 5.
    let ins = unsafe { *next };
    // SAFETY: Callee register is in bounds by rule 1.
    let callee = unsafe { *registers.add(usize::from(ins.b)) };
    // SAFETY: Receiver register is `b + 1`, in bounds by rule 1.
    let is_method = usize::from(unsafe { *registers.add(usize::from(ins.b) + 1) } != Value::UNSET);
    let first = usize::from(ins.b) + 2 - is_method;
    let count = usize::from(ins.c) + is_method;
    if let Some(code) = vm.plain_code(callee, count) {
        return enter_plain(
            vm,
            next,
            registers,
            sites,
            table,
            error,
            ins.a,
            first,
            count,
            code,
            op_call_other,
        );
    }
    op_call_other(vm, next, registers, sites, table, error)
}

/// Handles `Call` and `CallMethod` when the callee is not a plain Python function, or when
/// the stack or frame vector must grow.
#[inline(never)]
#[allow(clippy::too_many_lines)]
fn op_call_other(
    vm: &mut Vm,
    mut next: *const Instruction,
    mut registers: *mut Value,
    mut sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to a valid `Call` or `CallMethod` instruction.
    let ins = unsafe { *next };
    let (a, b, c) = (ins.a, ins.b, ins.c);
    // SAFETY: Callee register is in bounds by rule 1.
    let callee = unsafe { *registers.add(usize::from(b)) };
    let (mut first, mut count) = if ins.op == Op::CallMethod {
        // SAFETY: Receiver register is in bounds by rule 1.
        let is_method = usize::from(unsafe { *registers.add(usize::from(b) + 1) } != Value::UNSET);
        (usize::from(b) + 2 - is_method, usize::from(c) + is_method)
    } else {
        (usize::from(b) + 1, usize::from(c))
    };
    let mut new_object = Value::UNSET;
    let code: *const Code = if let Some(native) = vm.heap.get::<NativeFunction>(callee) {
        let (function, mut kind) = (native.function, native.kind);
        if count >= 2 {
            if ptr::eq(function, &raw const list::APPEND) && count == 2 {
                // SAFETY: Argument registers `first` and `first + 1` are in bounds by rule 1.
                let (list_val, item_val) =
                    unsafe { (*registers.add(first), *registers.add(first + 1)) };
                if vm.push_to_list(list_val, item_val) {
                    // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
                    let next = unsafe { next.add(1) };
                    // SAFETY: Destination register is in bounds by rule 1.
                    unsafe { *registers.add(usize::from(a)) = Value::NONE };
                    return dispatch(vm, next, registers, sites, table, error);
                }
            }
            if ptr::eq(function, &raw const dict::GET) && count <= 3 {
                let default = if count == 3 {
                    // SAFETY: Third argument register is in bounds when `count == 3`.
                    unsafe { *registers.add(first + 2) }
                } else {
                    Value::NONE
                };
                // SAFETY: First two argument registers are in bounds by rule 1.
                let (dict_val, key_val) =
                    unsafe { (*registers.add(first), *registers.add(first + 1)) };
                let value = vm.get_from_dict(dict_val, key_val, default);
                if value != Value::UNSET {
                    // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
                    let next = unsafe { next.add(1) };
                    // SAFETY: Destination register is in bounds by rule 1.
                    unsafe { *registers.add(usize::from(a)) = value };
                    return dispatch(vm, next, registers, sites, table, error);
                }
                kind = NativeKind::Method(TypeId::DICT);
            }
        }
        // SAFETY: By rule 1, `first..first + count` are registers of the current frame, or
        // one-past-the-end when `count == 0`.
        let args_ptr = unsafe { registers.add(first) };
        // SAFETY: `index < count`, so every register is in bounds.
        let has_unset = (0..count).any(|index| unsafe { *args_ptr.add(index) == Value::UNSET });
        let parameters = &function.parameters;
        let named = parameters.positional.len();
        let receiver_ok = match kind {
            NativeKind::Method(id) => {
                count > 0 && {
                    // SAFETY: `count > 0` guarantees `*args_ptr` is a register.
                    let actual = vm.type_of(unsafe { *args_ptr });
                    actual == id || id == TypeId::OBJECT
                }
            }
            _ => true,
        };
        let fits = !has_unset
            && receiver_ok
            && count >= usize::from(parameters.required)
            && (count <= named || parameters.rest);
        let result = if fits {
            // SAFETY: An active frame is running.
            let base = unsafe { vm.interpreter.frames.last().unwrap_unchecked().base };
            let args = Args::direct(base + first, count, named);
            (function.code)(vm, args)
        } else {
            vm.call_built_in(function, kind, first, count)
        };
        let value = match result {
            Ok(value) => value,
            Err(raised) => return fail_unwind(vm, next, error, raised),
        };
        // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
        next = unsafe { next.add(1) };
        // SAFETY: An active frame is running.
        registers = unsafe { vm.current_registers() };
        // SAFETY: Destination register is in bounds by rule 1.
        unsafe { *registers.add(usize::from(a)) = value };
        if vm.interrupt().is_any_requested() {
            return op_interrupt(vm, next, registers, sites, table, error);
        }
        return dispatch(vm, next, registers, sites, table, error);
    } else if let Some(code) = vm.plain_code(callee, count) {
        // Reached only when the stack or frame vector needed to grow.
        code
    } else {
        let (object, init_code) = vm.new_instance(callee, first, count);
        if init_code.is_null() {
            if object != Value::UNSET {
                // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
                let next = unsafe { next.add(1) };
                // SAFETY: Destination register is in bounds by rule 1.
                unsafe { *registers.add(usize::from(a)) = object };
                return dispatch(vm, next, registers, sites, table, error);
            }
            // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
            let after = unsafe { next.add(1) };
            vm.set_next(after);
            let result = match vm.begin_local_call(callee, first, count, a) {
                Ok(value) => value,
                Err(raised) => return fail_unwind(vm, next, error, raised),
            };
            // SAFETY: An active frame is running.
            registers = unsafe { vm.current_registers() };
            if result == Value::UNSET {
                if let Some(frame) = vm.interpreter.frames.last() {
                    next = frame.next;
                    sites = frame.code().sites.as_ptr();
                }
            } else {
                next = after;
                // SAFETY: Destination register is in bounds by rule 1.
                unsafe { *registers.add(usize::from(a)) = result };
            }
            if vm.interrupt().is_any_requested() {
                return op_interrupt(vm, next, registers, sites, table, error);
            }
            return dispatch(vm, next, registers, sites, table, error);
        }
        new_object = object;
        first -= 1;
        // After `LoadMethod`, this register is unset instead of the class. The check for
        // unset arguments below includes it.
        // SAFETY: By rule 1, the class is in a register before the arguments.
        unsafe { registers.add(first).write(callee) };
        count += 1;
        init_code
    };
    // SAFETY: The code lives as long as the engine by rule 2.
    let code = unsafe { &*code };
    // SAFETY: By rule 1, `first..first + count` are registers of the caller.
    let arguments = unsafe { registers.add(first) };
    // SAFETY: The arguments are registers as above.
    if (0..count).any(|index| unsafe { *arguments.add(index) } == Value::UNSET) {
        return fail_unwind(vm, next, error, Raised::unset());
    }
    if vm.interpreter.frames.len() >= vm.recursion_limit() {
        return fail_unwind(vm, next, error, Raised::recursion_error());
    }
    // SAFETY: An active frame is running.
    let current = unsafe { vm.interpreter.frames.last_mut().unwrap_unchecked() };
    // SAFETY: By rule 1, the instruction after this call stays inside the function.
    current.next = unsafe { next.add(1) };
    let base = current.base + first;
    let end = base + usize::from(code.registers);
    if end > vm.interpreter.stack.len() {
        vm.interpreter.grow_stack(end);
    }
    // SAFETY: The registers of the new frame are inside the stack now, which rule 3 requires.
    registers = unsafe { vm.interpreter.stack.as_mut_ptr().add(base) };
    for index in count..usize::from(code.registers) {
        // SAFETY: As in `enter_plain`.
        unsafe { registers.add(index).write_volatile(Value::UNSET) };
    }
    next = code.instructions.as_ptr();
    sites = code.sites.as_ptr();
    let kind = if new_object == Value::UNSET {
        FrameKind::Call
    } else {
        // SAFETY: This is `self`, the first register of the new frame.
        unsafe { registers.write(new_object) };
        vm.interpreter.new_objects.push(new_object);
        FrameKind::Init
    };
    vm.interpreter.frames.push(Frame {
        next,
        code,
        base,
        result: a,
        kind,
    });
    if vm.interrupt().is_any_requested() {
        return op_interrupt(vm, next, registers, sites, table, error);
    }
    dispatch(vm, next, registers, sites, table, error)
}

#[cold]
#[inline(never)]
fn op_return_init(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    _sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to the `Return` instruction and register is in bounds by rule 1.
    let reg = unsafe { (*next).a };
    // SAFETY: Return register is in bounds by rule 1.
    let value = unsafe { *registers.add(usize::from(reg)) };
    // SAFETY: Caller verified `frames.last()` is an `Init` frame.
    let frame = unsafe { vm.interpreter.frames.pop().unwrap_unchecked() };
    // SAFETY: An `Init` frame has a caller below it on `frames`.
    let caller = unsafe { vm.interpreter.frames.last().unwrap_unchecked() };
    let next = caller.next;
    let sites = caller.code().sites.as_ptr();
    // SAFETY: `caller.base` is inside `stack` by rule 3.
    let registers = unsafe { vm.interpreter.stack.as_mut_ptr().add(caller.base) };
    let object = vm.interpreter.new_objects.pop().unwrap_or(Value::NONE);
    if value != Value::NONE {
        // `caller.next` already points after the call instruction.
        let unwound = vm.unwind(vm.wrong_init_result(value), next);
        // SAFETY: `error` points to `execute`'s slot.
        unsafe { *error = Some(unwound) };
        return done(Value::UNSET);
    }
    // SAFETY: `frame.result` belongs to the caller frame.
    unsafe { *registers.add(usize::from(frame.result)) = object };
    dispatch(vm, next, registers, sites, table, error)
}

fn op_return(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to a valid `Return` instruction by rules 1 and 5.
    let reg = unsafe { (*next).a };
    // SAFETY: Register is in bounds by rule 1.
    let value = unsafe { *registers.add(usize::from(reg)) };
    if value == Value::UNSET {
        return fail_unset(vm, next, registers, sites, table, error);
    }
    // SAFETY: An active frame is always on `frames`.
    let kind = unsafe { vm.interpreter.frames.last().unwrap_unchecked().kind };
    if kind == FrameKind::Init {
        return op_return_init(vm, next, registers, sites, table, error);
    }
    // SAFETY: Checked `frames` is non-empty above.
    let frame = unsafe { vm.interpreter.frames.pop().unwrap_unchecked() };
    if kind == FrameKind::Entry {
        return done(value);
    }
    // SAFETY: A non-`Entry` frame has a caller below it on `frames`.
    let caller = unsafe { vm.interpreter.frames.last().unwrap_unchecked() };
    let next = caller.next;
    let sites = caller.code().sites.as_ptr();
    // SAFETY: `caller.base` is inside `stack` by rule 3.
    let registers = unsafe { vm.interpreter.stack.as_mut_ptr().add(caller.base) };
    // SAFETY: `frame.result` is a register of the caller.
    unsafe { *registers.add(usize::from(frame.result)) = value };
    dispatch(vm, next, registers, sites, table, error)
}

#[cold]
#[inline(never)]
fn op_for_iter_other(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to a valid `ForIter` instruction.
    let ins = unsafe { *next };
    // SAFETY: Iterator register is in bounds by rule 1.
    let iterator = unsafe { *registers.add(usize::from(ins.b)) };
    let item = match vm.next_other(iterator) {
        Ok(item) => item,
        Err(raised) => return fail_unwind(vm, next, error, raised),
    };
    // SAFETY: An active frame is running.
    let registers = unsafe { vm.current_registers() };
    if item == Value::UNSET {
        // The next instruction leaves the loop.
        // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
        let next = unsafe { next.add(1) };
        return dispatch(vm, next, registers, sites, table, error);
    }
    // SAFETY: A jump follows by rule 1, and it is not the last instruction.
    let next = unsafe { next.add(2) };
    // SAFETY: Destination register is in bounds by rule 1.
    unsafe { *registers.add(usize::from(ins.a)) = item };
    dispatch(vm, next, registers, sites, table, error)
}

fn op_for_iter(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to a valid `ForIter` instruction by rules 1 and 5.
    let ins = unsafe { *next };
    // SAFETY: Iterator register is in bounds by rule 1.
    let iterator = unsafe { *registers.add(usize::from(ins.b)) };
    if let Some(item) = vm.next_known(iterator) {
        // SAFETY: A jump follows by rule 1, and it is not the last instruction.
        let next = unsafe { next.add(2) };
        // SAFETY: Destination register is in bounds by rule 1.
        unsafe { *registers.add(usize::from(ins.a)) = item };
        return dispatch(vm, next, registers, sites, table, error);
    }
    op_for_iter_other(vm, next, registers, sites, table, error)
}

#[cold]
#[inline(never)]
fn op_get_item_other(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to a valid `GetItem` instruction.
    let ins = unsafe { *next };
    // SAFETY: Operand registers are in bounds by rule 1.
    let object = unsafe { *registers.add(usize::from(ins.b)) };
    // SAFETY: Operand registers are in bounds by rule 1.
    let key = unsafe { *registers.add(usize::from(ins.c)) };
    let value = match vm.other_item(object, key) {
        Ok(value) => value,
        Err(raised) => return fail_unwind(vm, next, error, raised),
    };
    // SAFETY: An active frame is running.
    let registers = unsafe { vm.current_registers() };
    // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
    let next = unsafe { next.add(1) };
    // SAFETY: Destination register is in bounds by rule 1.
    unsafe { *registers.add(usize::from(ins.a)) = value };
    dispatch(vm, next, registers, sites, table, error)
}

fn op_get_item(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to a valid `GetItem` instruction by rules 1 and 5.
    let ins = unsafe { *next };
    // SAFETY: Operand registers are in bounds by rule 1.
    let object = unsafe { *registers.add(usize::from(ins.b)) };
    // SAFETY: Operand registers are in bounds by rule 1.
    let key = unsafe { *registers.add(usize::from(ins.c)) };
    if let Some(value) = vm.list_item(object, key) {
        // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
        let next = unsafe { next.add(1) };
        // SAFETY: Destination register is in bounds by rule 1.
        unsafe { *registers.add(usize::from(ins.a)) = value };
        return dispatch(vm, next, registers, sites, table, error);
    }
    op_get_item_other(vm, next, registers, sites, table, error)
}

#[inline(never)]
fn op_set_item_other(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to a valid `SetItem` instruction.
    let ins = unsafe { *next };
    // SAFETY: Operand registers are in bounds by rule 1.
    let object = unsafe { *registers.add(usize::from(ins.a)) };
    // SAFETY: Operand registers are in bounds by rule 1.
    let key = unsafe { *registers.add(usize::from(ins.b)) };
    // SAFETY: Operand registers are in bounds by rule 1.
    let value = unsafe { *registers.add(usize::from(ins.c)) };
    let result = match vm.set_other_item(object, key, value) {
        Ok(value) => value,
        Err(raised) => return fail_unwind(vm, next, error, raised),
    };
    // SAFETY: An active frame is running.
    let registers = unsafe { vm.current_registers() };
    // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
    let next = unsafe { next.add(1) };
    // SAFETY: Destination register is in bounds by rule 1.
    unsafe { *registers.add(usize::from(ins.a)) = result };
    dispatch(vm, next, registers, sites, table, error)
}

fn op_set_item(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to a valid `SetItem` instruction by rules 1 and 5.
    let ins = unsafe { *next };
    // SAFETY: Operand registers are in bounds by rule 1.
    let object = unsafe { *registers.add(usize::from(ins.a)) };
    // SAFETY: Operand registers are in bounds by rule 1.
    let key = unsafe { *registers.add(usize::from(ins.b)) };
    // SAFETY: Operand registers are in bounds by rule 1.
    let value = unsafe { *registers.add(usize::from(ins.c)) };
    if vm.set_list_item(object, key, value) {
        // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
        let next = unsafe { next.add(1) };
        return dispatch(vm, next, registers, sites, table, error);
    }
    op_set_item_other(vm, next, registers, sites, table, error)
}

#[cold]
#[inline(never)]
fn op_get_attr_other(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to a valid `GetAttr` instruction.
    let ins = unsafe { *next };
    // SAFETY: Operand register and site index are in bounds by rule 1.
    let object = unsafe { *registers.add(usize::from(ins.b)) };
    // SAFETY: Site index is in bounds by rule 1, and `sites` stays valid by rule 2.
    let site = unsafe { &*sites.add(usize::from(ins.c)) };
    let value = match vm.load_attribute(object, site) {
        Ok(value) => value,
        Err(raised) => return fail_unwind(vm, next, error, raised),
    };
    // SAFETY: An active frame is running.
    let registers = unsafe { vm.current_registers() };
    // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
    let next = unsafe { next.add(1) };
    // SAFETY: Destination register is in bounds by rule 1.
    unsafe { *registers.add(usize::from(ins.a)) = value };
    dispatch(vm, next, registers, sites, table, error)
}

fn op_get_attr(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to a valid `GetAttr` instruction by rules 1 and 5.
    let ins = unsafe { *next };
    // SAFETY: Operand register is in bounds by rule 1.
    let object = unsafe { *registers.add(usize::from(ins.b)) };
    // SAFETY: Site index is in bounds by rule 1, and `sites` stays valid by rule 2.
    let site = unsafe { &*sites.add(usize::from(ins.c)) };
    let value = vm.cached_attribute(object, site);
    if value != Value::UNSET {
        // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
        let next = unsafe { next.add(1) };
        // SAFETY: Destination register is in bounds by rule 1.
        unsafe { *registers.add(usize::from(ins.a)) = value };
        return dispatch(vm, next, registers, sites, table, error);
    }
    op_get_attr_other(vm, next, registers, sites, table, error)
}

#[cold]
#[inline(never)]
fn op_set_attr_other(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to a valid `SetAttr` instruction.
    let ins = unsafe { *next };
    // SAFETY: Operand registers are in bounds by rule 1.
    let object = unsafe { *registers.add(usize::from(ins.a)) };
    // SAFETY: Operand registers are in bounds by rule 1.
    let value = unsafe { *registers.add(usize::from(ins.b)) };
    // SAFETY: Site index is in bounds by rule 1, and `sites` stays valid by rule 2.
    let site = unsafe { &*sites.add(usize::from(ins.c)) };
    let result = match vm.store_attribute(object, value, site) {
        Ok(value) => value,
        Err(raised) => return fail_unwind(vm, next, error, raised),
    };
    // SAFETY: An active frame is running.
    let registers = unsafe { vm.current_registers() };
    // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
    let next = unsafe { next.add(1) };
    // SAFETY: Destination register is in bounds by rule 1.
    unsafe { *registers.add(usize::from(ins.a)) = result };
    dispatch(vm, next, registers, sites, table, error)
}

fn op_set_attr(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to a valid `SetAttr` instruction by rules 1 and 5.
    let ins = unsafe { *next };
    // SAFETY: Operand registers are in bounds by rule 1.
    let object = unsafe { *registers.add(usize::from(ins.a)) };
    // SAFETY: Operand registers are in bounds by rule 1.
    let value = unsafe { *registers.add(usize::from(ins.b)) };
    // SAFETY: Site index is in bounds by rule 1, and `sites` stays valid by rule 2.
    let site = unsafe { &*sites.add(usize::from(ins.c)) };
    if vm.set_cached_attribute(object, value, site) {
        // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
        let next = unsafe { next.add(1) };
        return dispatch(vm, next, registers, sites, table, error);
    }
    op_set_attr_other(vm, next, registers, sites, table, error)
}

#[cold]
#[inline(never)]
fn op_load_method_other(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to a valid `LoadMethod` instruction.
    let ins = unsafe { *next };
    // SAFETY: Operand register is in bounds by rule 1.
    let object = unsafe { *registers.add(usize::from(ins.b)) };
    // SAFETY: Site index is in bounds by rule 1, and `sites` stays valid by rule 2.
    let site = unsafe { &*sites.add(usize::from(ins.c)) };
    if let Err(raised) = vm.load_method(object, site, ins.a) {
        return fail_unwind(vm, next, error, raised);
    }
    // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
    let next = unsafe { next.add(1) };
    // SAFETY: An active frame is running.
    let registers = unsafe { vm.current_registers() };
    dispatch(vm, next, registers, sites, table, error)
}

fn op_load_method(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to a valid `LoadMethod` instruction by rules 1 and 5.
    let ins = unsafe { *next };
    // SAFETY: Operand register is in bounds by rule 1.
    let object = unsafe { *registers.add(usize::from(ins.b)) };
    // SAFETY: Site index is in bounds by rule 1, and `sites` stays valid by rule 2.
    let site = unsafe { &*sites.add(usize::from(ins.c)) };
    let function = vm.cached_method(object, site);
    if function != Value::UNSET {
        // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
        let next = unsafe { next.add(1) };
        let dst = usize::from(ins.a);
        // SAFETY: Both `dst` and `dst + 1` are in bounds by rule 1.
        unsafe {
            *registers.add(dst) = function;
            *registers.add(dst + 1) = object;
        }
        return dispatch(vm, next, registers, sites, table, error);
    }
    op_load_method_other(vm, next, registers, sites, table, error)
}

fn op_build(
    vm: &mut Vm,
    next: *const Instruction,
    _registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to a valid `BuildList`, `BuildTuple` or `BuildSlice` instruction.
    let ins = unsafe { *next };
    let value = match vm.build(ins) {
        Ok(value) => value,
        Err(raised) => return fail_unwind(vm, next, error, raised),
    };
    // SAFETY: An active frame is running.
    let registers = unsafe { vm.current_registers() };
    // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
    let next = unsafe { next.add(1) };
    // SAFETY: Destination register is in bounds by rule 1.
    unsafe { *registers.add(usize::from(ins.a)) = value };
    dispatch(vm, next, registers, sites, table, error)
}

fn op_load_cell(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to a valid `LoadCell` instruction by rules 1 and 5.
    let ins = unsafe { *next };
    // SAFETY: Source register is in bounds by rule 1.
    let cell_value = unsafe { *registers.add(usize::from(ins.b)) };
    let cell = vm.heap.get::<CellObject>(cell_value);
    let value = cell.map_or(Value::UNSET, |cell| cell.value);
    if value == Value::UNSET {
        return op_other(vm, next, registers, sites, table, error);
    }
    // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
    let next = unsafe { next.add(1) };
    // SAFETY: Destination register is in bounds by rule 1.
    unsafe { *registers.add(usize::from(ins.a)) = value };
    dispatch(vm, next, registers, sites, table, error)
}

fn op_store_cell(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to a valid `StoreCell` instruction by rules 1 and 5.
    let ins = unsafe { *next };
    // SAFETY: Value register is in bounds by rule 1.
    let value = unsafe { *registers.add(usize::from(ins.b)) };
    // SAFETY: Cell register is in bounds by rule 1.
    let cell_value = unsafe { *registers.add(usize::from(ins.a)) };
    if let Some(cell) = vm.heap.get_mut::<CellObject>(cell_value)
        && value != Value::UNSET
    {
        cell.value = value;
        // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
        let next = unsafe { next.add(1) };
        return dispatch(vm, next, registers, sites, table, error);
    }
    op_other(vm, next, registers, sites, table, error)
}

fn op_list_append(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `next` points to a valid `ListAppend` instruction by rules 1 and 5.
    let ins = unsafe { *next };
    // SAFETY: Operand registers are in bounds by rule 1.
    let list = unsafe { *registers.add(usize::from(ins.a)) };
    // SAFETY: Operand registers are in bounds by rule 1.
    let item = unsafe { *registers.add(usize::from(ins.b)) };
    if vm.push_to_list(list, item) {
        // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
        let next = unsafe { next.add(1) };
        return dispatch(vm, next, registers, sites, table, error);
    }
    op_other(vm, next, registers, sites, table, error)
}

#[allow(
    clippy::missing_const_for_fn,
    reason = "dispatch is only const in the debug/Miri trampoline"
)]
fn op_keyword_names(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    // SAFETY: `KeywordNames` is followed by another instruction by rule 1.
    let next = unsafe { next.add(1) };
    dispatch(vm, next, registers, sites, table, error)
}

/// Runs one remaining or slow-path instruction, then continues via [`dispatch`].
#[inline(never)]
#[allow(clippy::too_many_lines)]
fn op_other(
    vm: &mut Vm,
    mut next: *const Instruction,
    mut registers: *mut Value,
    mut sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> Step {
    macro_rules! instruction {
        () => {
            // SAFETY: `next` points to the current instruction by rules 1 and 5.
            unsafe { *next }
        };
    }
    macro_rules! operand {
        (value) => {
            instruction!().value()
        };
        ($name:ident) => {
            instruction!().$name
        };
    }
    macro_rules! step {
        () => {
            // SAFETY: Rule 1 guarantees `next.add(1)` stays within the function.
            next = unsafe { next.add(1) };
        };
    }
    macro_rules! get {
        ($register:expr) => {{
            let register = usize::from($register);
            // SAFETY: The register belongs to the current frame by rule 1.
            unsafe { *registers.add(register) }
        }};
    }
    macro_rules! set {
        ($register:expr, $value:expr) => {{
            let (register, value) = (usize::from($register), $value);
            // SAFETY: As in `get`.
            unsafe { *registers.add(register) = value }
        }};
    }
    macro_rules! check {
        ($result:expr) => {
            match $result {
                Ok(value) => value,
                Err(raised) => return fail_unwind(vm, next, error, raised),
            }
        };
    }
    macro_rules! finish {
        () => {
            return dispatch(vm, next, registers, sites, table, error)
        };
    }
    macro_rules! handle_interrupts {
        () => {
            if vm.interrupt().is_any_requested() && vm.handle_interrupts(next) {
                // SAFETY: `error` points to `execute`'s slot.
                unsafe { *error = Some(Raised::Stopped) };
                return done(Value::UNSET);
            }
        };
    }
    macro_rules! jump {
        () => {{
            let distance = operand!(value);
            // SAFETY: Target is inside the function by rule 1.
            next = unsafe { next.offset(distance as isize + 1) };
            if distance < 0 {
                handle_interrupts!();
            }
            finish!();
        }};
    }
    macro_rules! truth {
        ($register:expr) => {
            match get!($register) {
                Value::TRUE => true,
                Value::FALSE | Value::NONE => false,
                value => {
                    let truth = check!(vm.slow_truth(value));
                    // SAFETY: An active frame is running.
                    registers = unsafe { vm.current_registers() };
                    truth == Value::TRUE
                }
            }
        };
    }
    macro_rules! begin {
        ($register:expr, $skip:expr, $call:expr) => {{
            let dst = $register;
            // SAFETY: By rule 1, the instruction after this call stays inside the function.
            let after = unsafe { next.add($skip) };
            vm.set_next(after);
            let result = check!($call);
            // SAFETY: An active frame is running.
            registers = unsafe { vm.current_registers() };
            if result == Value::UNSET {
                if let Some(frame) = vm.interpreter.frames.last() {
                    next = frame.next;
                    sites = frame.code().sites.as_ptr();
                }
            } else {
                next = after;
                set!(dst, result);
            }
            handle_interrupts!();
            finish!();
        }};
    }

    // SAFETY: `next` points to an instruction by rules 1 and 5.
    let op = unsafe { (*next).op };
    let result = match op {
        Op::TrueDiv | Op::InPlaceTrueDiv => {
            let (left, right) = (get!(operand!(b)), get!(operand!(c)));
            if let Some(value) = numbers::true_div(left, right) {
                let dst = operand!(a);
                step!();
                set!(dst, value);
                finish!();
            }
            vm.slow_operator(op, left, right)
        }
        Op::Pow
        | Op::InPlacePow
        | Op::MatMul
        | Op::LShift
        | Op::RShift
        | Op::And
        | Op::Or
        | Op::Xor
        | Op::InPlaceMatMul
        | Op::InPlaceLShift
        | Op::InPlaceRShift
        | Op::InPlaceAnd
        | Op::InPlaceOr
        | Op::InPlaceXor => vm.slow_operator(op, get!(operand!(b)), get!(operand!(c))),
        Op::In | Op::NotIn => vm.membership(instruction!()),
        Op::Neg | Op::Pos | Op::Invert => vm.slow_unary(instruction!()),
        Op::Not => {
            let truth = truth!(operand!(b));
            let dst = operand!(a);
            step!();
            set!(dst, Value::bool(!truth));
            finish!();
        }
        Op::JumpIfFalse => {
            if !truth!(operand!(a)) {
                jump!();
            }
            step!();
            finish!();
        }
        Op::JumpIfTrue => {
            if truth!(operand!(a)) {
                jump!();
            }
            step!();
            finish!();
        }
        Op::CallKeywords => {
            let call = instruction!();
            // SAFETY: `Op::KeywordNames` follows by rule 1.
            let names = unsafe { (*next.add(1)).value() } as usize;
            begin!(call.a, 2, vm.begin_keyword_call(call, names))
        }
        Op::CallSpread => begin!(operand!(a), 1, vm.begin_spread(instruction!())),
        Op::GetIter => vm.get_iter(get!(operand!(b))),
        Op::LoadCell => return fail_unwind(vm, next, error, vm.no_cell_value(operand!(b))),
        Op::StoreCell => return fail_unwind(vm, next, error, vm.no_store(instruction!())),
        Op::Unpack => {
            check!(vm.unpack(instruction!()));
            step!();
            // SAFETY: An active frame is running.
            registers = unsafe { vm.current_registers() };
            finish!();
        }
        Op::ListAppend => {
            check!(vm.append_to_list(get!(operand!(a)), get!(operand!(b))));
            step!();
            finish!();
        }
        Op::DeleteLocal
        | Op::DeleteGlobal
        | Op::MakeFunction
        | Op::MakeCell
        | Op::DeleteCell
        | Op::DeleteItem
        | Op::DeleteAttr
        | Op::UnpackRest
        | Op::BuildSet
        | Op::BuildDict
        | Op::BuildString
        | Op::SetAdd
        | Op::DictSet
        | Op::ListExtend
        | Op::SetUpdate
        | Op::DictUpdate
        | Op::KeywordsUpdate
        | Op::ListToTuple
        | Op::FormatValue
        | Op::SetDefaults
        | Op::SetKeywordDefaults
        | Op::SetAnnotations
        | Op::SetClosure
        | Op::MakeClass
        | Op::LoadNamespace
        | Op::StoreNamespace
        | Op::DeleteNamespace
        | Op::RaiseAssertion => {
            check!(vm.execute_other(instruction!()));
            step!();
            // SAFETY: An active frame is running.
            registers = unsafe { vm.current_registers() };
            finish!();
        }
        _ => Err(unknown_instruction()),
    };
    let value = check!(result);
    // SAFETY: An active frame is running.
    registers = unsafe { vm.current_registers() };
    let dst = operand!(a);
    step!();
    set!(dst, value);
    finish!();
}

/// The main loop.
impl Vm {
    /// Runs until the innermost entry frame returns, and returns its result.
    ///
    /// After [`Raised::Stopped`], all frames stay. If this loop noticed the request, and
    /// not a function that it called, another call continues the program. After
    /// [`Raised::Error`], the frames from the entry frame on are gone, and the traceback
    /// describes them. The frames below stay.
    #[inline(never)]
    pub fn execute(&mut self) -> Result<Value, Raised> {
        let Some(frame) = self.interpreter.frames.last() else {
            return Ok(Value::NONE);
        };
        let next: *const Instruction = frame.next;
        let sites: *const Site = frame.code().sites.as_ptr();
        // SAFETY: Checked `frames.last()` above.
        let registers = unsafe { self.current_registers() };
        let mut error: Option<Raised> = None;
        let value = run_threaded(self, next, registers, sites, &raw mut error);
        if let Some(raised) = error {
            return Err(raised);
        }
        Ok(value)
    }

    /// Removes the frames that an exception ends, up to the innermost entry frame, and
    /// adds them to its traceback. A request to stop leaves the frames there.
    ///
    /// `next` is the position after the instruction that failed.
    #[cold]
    #[inline(never)]
    fn unwind(&mut self, mut raised: Raised, next: *const Instruction) -> Raised {
        let Raised::Error(error) = &mut raised else {
            return raised;
        };
        let mut next = Some(next);
        let mut places = Vec::new();
        while let Some(frame) = self.interpreter.pop_frame() {
            let code = frame.code();
            places.push(TraceEntry {
                file: code.file.as_ref().to_owned(),
                // Only the innermost frame has an outdated position.
                line: code.line_before(next.take().unwrap_or(frame.next)),
                function: code.name.clone(),
            });
            // `try` belongs here: if this function has a handler for the
            // instruction that failed, keep the frame and continue the main loop at the handler.
            // The loop must then read `sites` again from the code of this frame, like `next` and
            // `registers`. A direct call of a native function does not store `frame.next`. So
            // while such a function runs, only the local variable of the loop has the position.
            if frame.kind == FrameKind::Entry {
                break;
            }
        }
        // The error may come from another main loop, which has added its own places.
        error.traceback.splice(..0, places.into_iter().rev());
        raised
    }

    /// Evaluates an operator with two operands that has no short way for these.
    #[inline(never)]
    fn slow_operator(&mut self, op: Op, left: Value, right: Value) -> Result<Value, Raised> {
        check_set(left)?;
        check_set(right)?;
        let operator = match op {
            Op::Add | Op::InPlaceAdd => {
                // Programs often build text like this.
                if let Some(first) = self.heap.str_exact(left)
                    && let Some(second) = self.heap.str_exact(right)
                {
                    return str::concat(self, (left, first), (right, second));
                }
                if let Some(result) = numbers::add(left, right) {
                    return Ok(result);
                }
                Operator::Add
            }
            Op::Sub | Op::InPlaceSub => {
                if let Some(result) = numbers::sub(left, right) {
                    return Ok(result);
                }
                Operator::Sub
            }
            Op::Mul | Op::InPlaceMul => {
                if let Some(result) = numbers::mul(left, right) {
                    return Ok(result);
                }
                Operator::Mul
            }
            Op::TrueDiv | Op::InPlaceTrueDiv => Operator::TrueDiv,
            Op::FloorDiv | Op::InPlaceFloorDiv => {
                if let Some(result) = numbers::floor_div(left, right) {
                    return Ok(result);
                }
                Operator::FloorDiv
            }
            Op::Mod | Op::InPlaceMod => {
                if let Some(result) = numbers::modulo(left, right) {
                    return Ok(result);
                }
                Operator::Mod
            }
            Op::Pow | Op::InPlacePow => {
                if let Some(result) = small::pow(left, right) {
                    return Ok(result);
                }
                Operator::Pow
            }
            Op::MatMul | Op::InPlaceMatMul => Operator::MatMul,
            Op::LShift | Op::InPlaceLShift => Operator::LShift,
            Op::RShift | Op::InPlaceRShift => Operator::RShift,
            Op::And | Op::InPlaceAnd => Operator::And,
            Op::Or | Op::InPlaceOr => Operator::Or,
            Op::Xor | Op::InPlaceXor => Operator::Xor,
            _ => return Err(unknown_instruction()),
        };
        let is_in_place = matches!(
            op,
            Op::InPlaceAdd
                | Op::InPlaceSub
                | Op::InPlaceMul
                | Op::InPlaceTrueDiv
                | Op::InPlaceFloorDiv
                | Op::InPlaceMod
                | Op::InPlacePow
                | Op::InPlaceMatMul
                | Op::InPlaceLShift
                | Op::InPlaceRShift
                | Op::InPlaceAnd
                | Op::InPlaceOr
                | Op::InPlaceXor
        );
        if is_in_place {
            return self.in_place_in_registers(operator, left, right);
        }
        self.binary_in_registers(operator, left, right)
    }

    #[inline(never)]
    fn slow_comparison(&mut self, instruction: Instruction) -> Result<Value, Raised> {
        let (left, right) = self.operands(instruction)?;
        let (op, float_test): (Comparison, fn(&f64, &f64) -> bool) = match instruction.op {
            Op::Eq => (Comparison::Eq, f64::eq),
            Op::Ne => (Comparison::Ne, f64::ne),
            Op::Lt => (Comparison::Lt, f64::lt),
            Op::Le => (Comparison::Le, f64::le),
            Op::Gt => (Comparison::Gt, f64::gt),
            Op::Ge => (Comparison::Ge, f64::ge),
            _ => return Err(unknown_instruction()),
        };
        if let Some(result) = numbers::compare(left, right, float_test) {
            return Ok(result);
        }
        self.compare_in_registers(op, left, right)
    }

    /// `in` and `not in`
    #[inline(never)]
    fn membership(&mut self, instruction: Instruction) -> Result<Value, Raised> {
        let (item, container) = self.operands(instruction)?;
        let is_there = self.contains_in_registers(container, item)?;
        Ok(Value::bool(
            is_there.as_bool() == (instruction.op == Op::In),
        ))
    }

    #[inline(never)]
    fn slow_unary(&mut self, instruction: Instruction) -> Result<Value, Raised> {
        let value = self.interpreter.local(instruction.b);
        let op = match instruction.op {
            Op::Neg => UnaryOperator::Neg,
            Op::Pos => UnaryOperator::Pos,
            Op::Invert => UnaryOperator::Invert,
            _ => return Err(unknown_instruction()),
        };
        self.unary_in_registers(op, value)
    }

    #[inline(never)]
    fn slow_truth(&mut self, value: Value) -> Result<Value, Raised> {
        self.truth_in_registers(value).map(Truth::into_value)
    }

    /// Returns the registers `b` and `c`. `==` would give a result for unset ones.
    fn operands(&self, instruction: Instruction) -> Result<(Value, Value), Raised> {
        let left = self.interpreter.local(instruction.b);
        let right = self.interpreter.local(instruction.c);
        check_set(left)?;
        check_set(right)?;
        Ok((left, right))
    }

    /// Returns the code of a Python function if a call with `count` arguments needs
    /// nothing but a frame.
    #[inline]
    fn plain_code(&self, callee: Value, count: usize) -> Option<*const Code> {
        let function = self.heap.get_exact::<Function>(callee)?;
        let index = function.code.0 as usize;
        // SAFETY: The code exists by rule 1, see `CodeId`.
        let code: &Code = unsafe { self.interpreter.codes.get_unchecked(index) };
        (code.plain_count as usize == count).then_some(ptr::from_ref(code))
    }

    /// Creates an object if `callee` is a class that needs only that and a frame for its
    /// `__init__`. Returns it together with the code of `__init__`, in two registers. The
    /// object must get the place of the class, before the arguments.
    ///
    /// For `str(number)`, this returns the finished text without any code. In all other cases,
    /// and for all errors, it returns no object either.
    #[inline(never)]
    fn new_instance(&self, callee: Value, first: usize, count: usize) -> (Value, *const Code) {
        let Some(id) = self.heap.get_exact::<Type>(callee).map(|class| class.id) else {
            return (Value::UNSET, ptr::null());
        };
        if is_built_in(id) {
            let is_text = id == TypeId::STR && count == 1;
            let argument =
                is_text.then(|| self.interpreter.register(self.interpreter.base() + first));
            let number = argument.and_then(Value::as_small_int);
            let text = number.and_then(|number| str::from_small_int(self, number).ok());
            return (text.unwrap_or(Value::UNSET), ptr::null());
        }
        let class = self.type_object(id);
        if !class.flags.has_default_new() {
            return (Value::UNSET, ptr::null());
        }
        let init = class.special(Special::Init);
        let Some(code) = self.plain_code(init, count + 1) else {
            return (Value::UNSET, ptr::null());
        };
        (self.alloc_as(Instance {}, id), code)
    }

    /// Calls any value with the `count` registers of the running function from `first` on.
    /// See [`Vm::begin_call`] about the result.
    #[inline(never)]
    fn begin_local_call(
        &mut self,
        callee: Value,
        first: usize,
        count: usize,
        result: u16,
    ) -> Result<Value, Raised> {
        let start = self.interpreter.base() + first;
        let keywords = Keywords::None;
        let given = Given {
            start,
            count,
            keywords,
        };
        self.begin_call(callee, given, result)
    }

    /// `CallKeywords`. `constant` is the position of the tuple with the names.
    #[inline(never)]
    fn begin_keyword_call(&mut self, call: Instruction, constant: usize) -> Result<Value, Raised> {
        let position = self.interpreter.base() + usize::from(call.b);
        let callee = self.interpreter.register(position);
        let names = self.interpreter.constants.get(constant);
        let names = names.copied().unwrap_or(Value::UNSET);
        let keyword_count = self.tuple(names).map_or(0, <[Value]>::len);
        // Loading has checked that there are not more names than arguments.
        let count = usize::from(call.c).saturating_sub(keyword_count);
        let start = position + 1;
        let first = start + count;
        let given = Given {
            start,
            count,
            keywords: Keywords::Named { names, first },
        };
        self.begin_call(callee, given, call.a)
    }

    /// The error for `StoreCell` in a damaged file.
    #[cold]
    #[inline(never)]
    fn no_store(&self, instruction: Instruction) -> Raised {
        if self.interpreter.local(instruction.b) == Value::UNSET {
            return Raised::unset();
        }
        self.no_cell_value(instruction.a)
    }

    /// The error for a global that has no value, not even a built-in one.
    #[cold]
    #[inline(never)]
    fn missing_global(&self, slot: usize) -> Raised {
        let name = self.interpreter.built_ins.entry(slot);
        let name = name.map_or("", |(name, _)| self.symbol_name(name));
        // Without its own `__doc__`, a program sees that of the built-in functions.
        if is_missing_built_in(name) || name == "__doc__" {
            // CPython would find it, so a `NameError` would be wrong.
            return Raised::new(
                ErrorKind::NotImplementedError,
                format!("the built-in name '{name}' is not supported yet"),
            );
        }
        Raised::new(
            ErrorKind::NameError,
            format!("name '{name}' is not defined"),
        )
    }

    #[cold]
    #[inline(never)]
    pub(super) fn unbound_local(&self, local: u16) -> Raised {
        let code = self.interpreter.frames.last().map(Frame::code);
        let name = code
            .and_then(|code| code.locals.get(usize::from(local)))
            .map_or("", String::as_str);
        Raised::new(
            ErrorKind::UnboundLocalError,
            format!(
                "cannot access local variable '{name}' where it is not associated with a value"
            ),
        )
    }
}

#[cfg(all(not(debug_assertions), not(miri)))]
#[inline]
fn run_threaded(
    vm: &mut Vm,
    next: *const Instruction,
    registers: *mut Value,
    sites: *const Site,
    error: *mut Option<Raised>,
) -> Value {
    dispatch(vm, next, registers, sites, Table(HANDLERS.as_ptr()), error)
}

#[cfg(any(debug_assertions, miri))]
fn run_threaded(
    vm: &mut Vm,
    mut next: *const Instruction,
    mut registers: *mut Value,
    mut sites: *const Site,
    error: *mut Option<Raised>,
) -> Value {
    let table = Table(HANDLERS.as_ptr());
    loop {
        // SAFETY: `next` points to an instruction by rules 1 and 5.
        let op = unsafe { (*next).op as usize };
        // SAFETY: `op < HANDLER_COUNT`.
        let handler = unsafe { *table.0.add(op) };
        match handler(vm, next, registers, sites, table, error) {
            Step::Next {
                next: n,
                registers: r,
                sites: s,
            } => {
                next = n;
                registers = r;
                sites = s;
            }
            Step::Done(value) => return value,
        }
    }
}
