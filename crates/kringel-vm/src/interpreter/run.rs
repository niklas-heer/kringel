//! The main loop, and what it does when a program ends early.
//!
//! Each bytecode operation is written once as a handler and mapped once in [`dispatch_ops!`].
//! When `cfg(kringel_tail_calls)` is active, every handler sits in [`HANDLERS`] and ends with a
//! sibling tail call to the next handler so each operation gets its own indirect branch instead
//! of routing all instructions through one shared jump. Otherwise, [`run_switch`] runs a single
//! `loop { match op { ... } }` that inlines the hot handlers directly and keeps cold or large
//! handlers out of line, so deep loops never grow the Rust call stack.
//!
//! `crates/kringel-vm/build.rs` sets `kringel_tail_calls` only when targeting `aarch64` or
//! `x86_64` (excluding Windows), `OPT_LEVEL` is `2`, `3`, `s` or `z`, debug assertions,
//! Miri and sanitizers are all off, and `CARGO_ENCODED_RUSTFLAGS` does not contain
//! `opt-level` or `no-prepopulate-passes`. `OPT_LEVEL` `0` and `1` stay on the single-switch
//! loop because `opt-level = 1` with `lto = "fat"` missed sibling tail calls. A host program
//! can force the single-switch loop on any target by compiling with `--cfg kringel_no_tail_calls`.
//!
//! With fat or thin LTO, a host crate's own `opt-level = 0` can still override this crate's
//! optimization level and drop tail calls without `build.rs` seeing it. [`verify_tail_calls`]
//! therefore runs a short stack-growth check once per process on the first engine creation
//! and panics early instead of letting a later loop overflow the host stack.
//!
//! # How to write a handler
//!
//! - Keep every value with a destructor (`Drop`) out of scope before the final tail call.
//!   Running a destructor after the call blocks sibling tail-call optimization.
//! - Keep no borrowed or address-taken local variable live across the final tail call. If a
//!   handler needs a stack probe or a temporary buffer, put it in a `#[inline(never)]` helper.
//! - Mark helpers that receive [`State`] (`State` methods) `#[inline(always)]` so LLVM never
//!   passes `State` (40 bytes with tail calls, 32 without) on the stack and can keep its fields
//!   in registers in [`run_switch`].
//! - Change `st` in place through `&mut self` / `&mut State`. Without tail calls, [`State`] is
//!   not `Copy` so any helper that takes `State` by value fails to compile instead of silently
//!   losing updates before `st.next(vm)`.
//! - Never pass [`Value::UNSET`] to `dispatch::done`: without tail calls `Value::UNSET` means
//!   "continue the loop" (`dispatch::next`), so returning it after a frame ends would keep
//!   running. After writing `*st.error = Some(...)`, return `dispatch::done_error()`.
//! - Keep `st.tail` transitions acyclic: without tail calls, `st.tail` is a real Rust call,
//!   not a jump. Only `st.next(vm)` returns to [`run_switch`].
//! - For `yield` (step 3), store `frame.next` before pausing the frame, then leave through
//!   `dispatch::done` with a non-`UNSET` `Value` (or `dispatch::done_error()` on failure).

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
#![allow(
    clippy::inline_always,
    reason = "State holds 40 bytes of pointers with tail calls (32 without); outlining any State \
              helper or dispatch call passes State on the stack and prevents LLVM sibling \
              tail-call optimization or register promotion in run_switch"
)]

use std::ptr;

use kringel_bytecode::{Instruction, Op, VerifiedProgram, is_missing_built_in};

use super::arguments::Given;
use super::instructions::unknown_instruction;
use super::items::check_set;
use super::load::StartError;
use super::unwind::Transfer;
use super::{Code, Frame, FrameKind, LinkedInstruction, ResumeResult, Site, numbers};
use crate::builtins::BUILT_INS;
use crate::error::{ErrorKind, Raised, RunError};
use crate::heap::{
    BoundMethod, CellObject, Dict, Function, Instance, IteratorObject, IteratorState, List,
    NativeFunction, NativeKind, Type, TypeId,
};
use crate::int::small;
use crate::native::{Args, Keywords};
use crate::types::{Comparison, Operator, Special, UnaryOperator, dict, is_built_in, list, str};
use crate::value::{Truth, Value};
use crate::vm::Vm;

/// Running programs.
impl Vm {
    pub fn run(&mut self, program: &VerifiedProgram) -> Result<(), RunError> {
        self.run_in(Value::UNSET, program)
    }

    pub(crate) fn run_in(
        &mut self,
        module: Value,
        program: &VerifiedProgram,
    ) -> Result<(), RunError> {
        self.with_entry(|vm| {
            let result = match vm.start_in(module, program) {
                Ok(()) => vm.execute(),
                Err(StartError::Limit(limit)) => return Err(RunError::Limit(limit)),
                Err(StartError::Raised(error)) => Err(error),
            };
            vm.finish(result.map(|_| ()))
        })
    }

    #[cfg(test)]
    pub(super) fn start(&mut self, program: &VerifiedProgram) -> Result<(), StartError> {
        self.start_in(Value::UNSET, program)
    }

    /// Loads a program and adds a frame for its module body.
    fn start_in(&mut self, module: Value, program: &VerifiedProgram) -> Result<(), StartError> {
        if self.interpreter.depth() >= self.recursion_limit() {
            return Err(Raised::recursion_error().into());
        }
        let index = self.load(module, program)?;
        Ok(self.interpreter.push_module(index)?)
    }

    /// Finishes an entry without letting a concurrent stop hide an exception.
    pub(crate) fn finish<T>(&mut self, result: Result<T, Raised>) -> Result<T, RunError> {
        // Leave the stop visible until the error chain has been copied.
        // Formatting a user exception must not restart Python after a stop.
        let result = result.map_err(|error| self.run_error(error));
        if self.poll_stop() || matches!(result, Err(RunError::Stopped)) {
            self.abandon_after_stop();
            return result.and(Err(RunError::Stopped));
        }
        let cleanup = self.drain_finalizers();
        let value = result?;
        cleanup?;
        Ok(value)
    }

    /// Handles all requests, and returns whether the program must stop.
    #[cold]
    #[inline(never)]
    fn handle_interrupts(&mut self, next: *const LinkedInstruction) -> bool {
        self.set_next(next);
        self.maybe_collect();
        if self.poll_stop() {
            return true;
        }
        self.drain_finalizers().is_err() || self.poll_stop()
    }

    fn set_next(&mut self, next: *const LinkedInstruction) {
        if let Some(frame) = self.interpreter.frames.last_mut() {
            frame.next = next;
        }
    }

    /// Returns the first register of the innermost frame. Valid until the stack moves.
    ///
    /// # Safety
    ///
    /// At least one frame must be active on `self.interpreter.frames`.
    #[inline]
    unsafe fn current_registers(&mut self) -> *mut Value {
        // SAFETY: Caller guarantees `frames` is non-empty, and `base` stays inside `stack`
        // by rule 3.
        let base = unsafe { self.interpreter.frames.last().unwrap_unchecked().base };
        // SAFETY: The position is inside `stack` by rule 3.
        unsafe { self.interpreter.stack.as_mut_ptr().add(base) }
    }
}

/// Breaks the recursive type alias between [`Handler`] and the dispatch table.
#[cfg(kringel_tail_calls)]
#[derive(Clone, Copy)]
#[repr(transparent)]
struct Table(*const Handler);

/// Every handler receives the six live pointers as separate arguments so all of them stay in
/// registers on arm64 (`x0..x5`) and x86-64 System V (`rdi..r9`).
#[cfg(kringel_tail_calls)]
type Handler = fn(
    &mut Vm,
    *const LinkedInstruction,
    *mut Value,
    *const Site,
    Table,
    *mut Option<Raised>,
) -> dispatch::Step;

#[cfg(not(kringel_tail_calls))]
type Handler = fn(&mut Vm, &mut State) -> dispatch::Step;

/// Loop pointers grouped inside a handler so the safety rules of `interpreter/mod.rs`
/// (rules 1 to 5) live in one place: `next` points into the current frame's instructions
/// (rules 1 and 5), `registers` to its base in `stack` (rule 3), `sites` to its `Code::sites`
/// (rule 2), `table` to a table of `HANDLER_COUNT` handlers, and `error` to [`Vm::execute`]'s stack slot.
///
/// Without tail calls, `State` is intentionally not `Copy`: handlers mutate it in place behind
/// `&mut State`, so a helper taking `State` by value cannot silently discard updates.
#[cfg_attr(kringel_tail_calls, derive(Clone, Copy))]
struct State {
    next: *const LinkedInstruction,
    registers: *mut Value,
    sites: *const Site,
    #[cfg(kringel_tail_calls)]
    table: Table,
    error: *mut Option<Raised>,
}

impl State {
    #[inline(always)]
    const fn op(&self) -> Op {
        self.ins().op
    }

    #[inline(always)]
    const fn ins(&self) -> Instruction {
        // SAFETY: `next` points to the current instruction by rules 1 and 5.
        unsafe { (*self.next).instruction() }
    }

    #[inline(always)]
    fn get(&self, r: u16) -> Value {
        self.at(usize::from(r))
    }

    #[inline(always)]
    const fn at(&self, r: usize) -> Value {
        // SAFETY: Verified register indexes stay inside the frame (rule 1) and `stack` (rule 3).
        unsafe { *self.registers.add(r) }
    }

    #[inline(always)]
    fn set(&self, r: u16, value: Value) {
        self.set_at(usize::from(r), value);
    }

    #[inline(always)]
    const fn set_at(&self, r: usize, value: Value) {
        // SAFETY: As in `at`.
        unsafe { *self.registers.add(r) = value }
    }

    #[inline(always)]
    fn site(&self, index: u16) -> &Site {
        // SAFETY: Site indexes stay in bounds (rule 1), and `sites` stays valid (rule 2).
        unsafe { &*self.sites.add(usize::from(index)) }
    }

    #[cfg(kringel_tail_calls)]
    #[inline(always)]
    const fn handler(&self, op: usize) -> Handler {
        // SAFETY: Every dispatch table has HANDLER_COUNT entries and every Op fits.
        unsafe { *self.table.0.add(op) }
    }

    #[inline(always)]
    const fn step_by(&mut self, count: usize) {
        // SAFETY: Rule 1 keeps non-terminating steps inside the function.
        self.next = unsafe { self.next.add(count) };
    }

    #[inline(always)]
    fn method_args(&self, ins: Instruction) -> (usize, usize) {
        let m = usize::from(self.at(usize::from(ins.b) + 1) != Value::UNSET);
        (usize::from(ins.b) + 2 - m, usize::from(ins.c) + m)
    }

    #[inline(always)]
    fn reload_registers(&mut self, vm: &mut Vm) {
        // SAFETY: At least one frame is active while the main loop runs.
        self.registers = unsafe { vm.current_registers() };
    }

    #[inline(always)]
    fn next(&self, vm: &mut Vm) -> dispatch::Step {
        // Slow paths reached through tail() continue the same instruction.
        #[cfg(not(kringel_tail_calls))]
        if let Err(error) = vm.charge_step() {
            // SAFETY: As in resume_unwind, execute owns the live error slot.
            unsafe { *self.error = Some(error) };
            return dispatch::done_error();
        }
        dispatch::next(vm, self)
    }

    #[inline(always)]
    fn step_next(&mut self, vm: &mut Vm) -> dispatch::Step {
        self.step_by(1);
        self.next(vm)
    }

    #[inline(always)]
    fn set_next(&mut self, vm: &mut Vm, r: u16, value: Value) -> dispatch::Step {
        self.step_by(1);
        self.set(r, value);
        self.next(vm)
    }

    #[inline(always)]
    fn jump_next(&mut self, vm: &mut Vm, distance: i32) -> dispatch::Step {
        // SAFETY: Rule 1 keeps jump targets inside the function.
        self.next = unsafe { self.next.offset(distance as isize + 1) };
        if distance < 0 && vm.interrupt().is_any_requested() {
            return self.tail(vm, op_interrupt);
        }
        self.next(vm)
    }

    #[inline(always)]
    fn check_interrupts_next(&mut self, vm: &mut Vm) -> dispatch::Step {
        if vm.interrupt().is_any_requested() {
            return self.tail(vm, op_interrupt);
        }
        self.next(vm)
    }

    #[inline(always)]
    fn tail(&mut self, vm: &mut Vm, handler: Handler) -> dispatch::Step {
        dispatch::tail(vm, self, handler)
    }

    #[inline(always)]
    fn fail(&mut self, vm: &mut Vm, raised: Raised) -> dispatch::Step {
        fail_unwind(vm, self, raised)
    }

    #[inline(always)]
    fn finish_delegate(&mut self, vm: &mut Vm, result: u16, step: ResumeResult) -> dispatch::Step {
        if let Err(error) = vm.finish_send(result, step) {
            self.reload_frame(vm);
            let transfer = vm.unwind(error, self.next, false);
            return self.resume_unwind(vm, transfer);
        }
        self.reload_frame(vm);
        self.next(vm)
    }

    #[inline(always)]
    fn save_continuation(&self, vm: &mut Vm) {
        vm.set_next(self.next.wrapping_add(1));
    }

    #[inline(always)]
    fn finish_result(
        &mut self,
        vm: &mut Vm,
        result: Result<Value, Raised>,
        dst: u16,
    ) -> dispatch::Step {
        match result {
            Ok(value) => {
                self.reload_registers(vm);
                self.set_next(vm, dst, value)
            }
            Err(raised) => self.fail(vm, raised),
        }
    }

    #[inline(always)]
    fn finish_call(
        &mut self,
        vm: &mut Vm,
        after: *const LinkedInstruction,
        result: Result<Value, Raised>,
        dst: u16,
    ) -> dispatch::Step {
        let value = match result {
            Ok(value) => value,
            Err(raised) => return self.fail(vm, raised),
        };
        self.reload_registers(vm);
        if value == Value::UNSET {
            if let Some(frame) = vm.interpreter.frames.last() {
                self.next = frame.next;
                self.sites = frame.code().sites.as_ptr();
            }
        } else {
            self.next = after;
            self.set(dst, value);
        }
        self.check_interrupts_next(vm)
    }

    #[inline(always)]
    fn resume_caller(&mut self, vm: &mut Vm, result: u16, value: Value) -> dispatch::Step {
        self.reload_frame(vm);
        self.set(result, value);
        self.next(vm)
    }

    /// Reloads the caller after return or the frame that caught an exception.
    #[inline(always)]
    fn reload_frame(&mut self, vm: &mut Vm) {
        // SAFETY: A non-entry return or a caught exception leaves an active frame.
        let caller = unsafe { vm.interpreter.frames.last().unwrap_unchecked() };
        self.next = caller.next;
        self.sites = caller.code().sites.as_ptr();
        // SAFETY: `caller.base` is inside `stack` by rule 3.
        self.registers = unsafe { vm.interpreter.stack.as_mut_ptr().add(caller.base) };
    }

    #[inline(always)]
    fn enter_plain(
        &mut self,
        vm: &mut Vm,
        result_reg: u16,
        first: usize,
        count: usize,
        code: *const Code,
    ) -> dispatch::Step {
        // SAFETY: The code lives as long as the engine by rule 2.
        let code_ref = unsafe { &*code };
        if (0..count).any(|index| self.at(first + index) == Value::UNSET) {
            return self.tail(vm, fail_unset);
        }
        let depth = vm.interpreter.frames.len();
        if depth >= vm.recursion_limit() {
            return self.tail(vm, fail_recursion);
        }
        if depth == vm.interpreter.frames.capacity() {
            return self.tail(vm, op_call_other);
        }
        // SAFETY: An active frame is running.
        let current = unsafe { vm.interpreter.frames.last_mut().unwrap_unchecked() };
        let base = current.base + first;
        let end = base + usize::from(code_ref.registers);
        if end > vm.interpreter.stack.len() {
            return self.tail(vm, op_call_other);
        }
        // SAFETY: Rule 1 keeps the instruction after a call inside the function.
        current.next = unsafe { self.next.add(1) };
        // SAFETY: `end <= stack.len()`, so the new frame's registers are inside `stack`.
        let registers = unsafe { vm.interpreter.stack.as_mut_ptr().add(base) };
        for index in count..usize::from(code_ref.registers) {
            // A normal write becomes a call to `bzero`, which takes longer than setting the few
            // registers that most functions have.
            // SAFETY: `index < code_ref.registers` and `base + code_ref.registers <= stack.len()`.
            unsafe { registers.add(index).write_volatile(Value::UNSET) };
        }
        self.next = code_ref.instructions.as_ptr();
        self.registers = registers;
        self.sites = code_ref.sites.as_ptr();
        // SAFETY: `depth < frames.capacity()` was checked above.
        unsafe {
            vm.interpreter.frames.as_mut_ptr().add(depth).write(Frame {
                next: self.next,
                exc_base: vm.interpreter.exception_depth(),
                code,
                base,
                result: result_reg,
                kind: FrameKind::Call,
            });
            vm.interpreter.frames.set_len(depth + 1);
        }
        self.check_interrupts_next(vm)
    }

    /// Pushes a frame directly for a cached `@property` getter (`value == None`,
    /// `FrameKind::Call`) or setter (`value == Some(v)`, `FrameKind::Discard`).
    #[inline(always)]
    fn enter_property(
        &mut self,
        vm: &mut Vm,
        result_reg: u16,
        object: Value,
        value: Option<Value>,
        accessor: Value,
    ) -> dispatch::Step {
        let count = 1 + usize::from(value.is_some());
        if let Some(code) = vm.plain_code(accessor, count) {
            // SAFETY: The code lives as long as the engine by rule 2.
            let code_ref = unsafe { &*code };
            if vm.interpreter.frames.len() >= vm.recursion_limit() {
                return self.tail(vm, fail_recursion);
            }
            let base = vm.interpreter.end_of_running_frame();
            let end = base + usize::from(code_ref.registers);
            if let Err(error) = vm.interpreter.reserve_frame() {
                return self.fail(vm, error);
            }
            if let Err(error) = vm.interpreter.make_room(end) {
                return self.fail(vm, error);
            }
            // SAFETY: An active frame is running.
            let current = unsafe { vm.interpreter.frames.last_mut().unwrap_unchecked() };
            // SAFETY: Rule 1 keeps the instruction after `GetAttr`/`SetAttr` inside the function.
            current.next = unsafe { self.next.add(1) };
            // SAFETY: `end <= stack.len()`, so the new frame's registers are inside `stack`.
            let registers = unsafe { vm.interpreter.stack.as_mut_ptr().add(base) };
            // SAFETY: `code_ref.registers >= count` because `plain_count == count`.
            unsafe {
                registers.write(object);
                if let Some(value) = value {
                    registers.add(1).write(value);
                }
            }
            for index in count..usize::from(code_ref.registers) {
                // SAFETY: `index < code_ref.registers` and `base + code_ref.registers <= stack.len()`.
                unsafe { registers.add(index).write_volatile(Value::UNSET) };
            }
            self.next = code_ref.instructions.as_ptr();
            self.registers = registers;
            self.sites = code_ref.sites.as_ptr();
            let kind = if value.is_some() {
                FrameKind::Discard
            } else {
                FrameKind::Call
            };
            vm.interpreter.frames.push(Frame {
                next: self.next,
                exc_base: vm.interpreter.exception_depth(),
                code,
                base,
                result: result_reg,
                kind,
            });
            return self.check_interrupts_next(vm);
        }
        // SAFETY: Rule 1 keeps the instruction after `GetAttr`/`SetAttr` inside the function.
        let after = unsafe { self.next.add(1) };
        vm.set_next(after);
        let result = vm.begin_property_call(accessor, object, value, result_reg);
        if value.is_some() && matches!(result, Ok(v) if v != Value::UNSET) {
            // A generator setter returns immediately. No caller register is its destination.
            self.reload_frame(vm);
            return self.check_interrupts_next(vm);
        }
        self.finish_call(vm, after, result, result_reg)
    }
}

/// Maps every [`Op`] to its handler in one place so both the tail-call table and the
/// single-switch fallback loop stay exhaustive and identical.
macro_rules! dispatch_ops {
    ($op:expr, $emit:ident) => {
        match $op {
            Op::LoadConst => $emit!(op_load_const),
            Op::LoadInt => $emit!(op_load_int),
            Op::LoadSpecial => $emit!(op_load_special),
            Op::Move => $emit!(op_move),
            Op::LoadGlobal => $emit!(op_load_global),
            Op::StoreGlobal => $emit!(op_store_global),
            Op::CheckLocal => $emit!(op_check_local),
            Op::Add | Op::InPlaceAdd => $emit!(op_add),
            Op::Sub | Op::InPlaceSub => $emit!(op_sub),
            Op::Mul | Op::InPlaceMul => $emit!(op_mul),
            Op::FloorDiv | Op::InPlaceFloorDiv => $emit!(op_floor_div),
            Op::Mod | Op::InPlaceMod => $emit!(op_mod),
            Op::Eq => $emit!(op_eq),
            Op::Ne => $emit!(op_ne),
            Op::Lt => $emit!(op_lt),
            Op::Le => $emit!(op_le),
            Op::Gt => $emit!(op_gt),
            Op::Ge => $emit!(op_ge),
            Op::Is => $emit!(op_is),
            Op::IsNot => $emit!(op_is_not),
            Op::Neg => $emit!(op_neg),
            Op::Not => $emit!(op_not),
            Op::Jump => $emit!(op_jump),
            Op::JumpIfFalse => $emit!(op_jump_if_false),
            Op::JumpIfTrue => $emit!(op_jump_if_true),
            Op::JumpIfSet => $emit!(op_jump_if_set),
            Op::Call => $emit!(op_call),
            Op::CallMethod => $emit!(op_call_method),
            Op::Return => $emit!(op_return),
            Op::ForIter => $emit!(op_for_iter),
            Op::Yield => $emit!(op_yield),
            Op::Send => $emit!(op_send),
            Op::GetItem => $emit!(op_get_item),
            Op::SetItem => $emit!(op_set_item),
            Op::GetAttr => $emit!(op_get_attr),
            Op::SetAttr => $emit!(op_set_attr),
            Op::LoadMethod => $emit!(op_load_method),
            Op::LoadCell => $emit!(op_load_cell),
            Op::StoreCell => $emit!(op_store_cell),
            Op::BuildList | Op::BuildTuple | Op::BuildSlice => $emit!(op_build),
            Op::ListAppend => $emit!(op_list_append),
            // Operations handled in `op_other` (plus `KeywordNames`, which `verify.rs` forbids
            // jumping to and `CallKeywords` always skips). Listed by name so a new `Op` fails to
            // compile here until assigned a handler.
            Op::TrueDiv
            | Op::InPlaceTrueDiv
            | Op::Pow
            | Op::InPlacePow
            | Op::MatMul
            | Op::InPlaceMatMul
            | Op::LShift
            | Op::InPlaceLShift
            | Op::RShift
            | Op::InPlaceRShift
            | Op::And
            | Op::InPlaceAnd
            | Op::Or
            | Op::InPlaceOr
            | Op::Xor
            | Op::InPlaceXor
            | Op::In
            | Op::NotIn
            | Op::Pos
            | Op::Invert
            | Op::CallKeywords
            | Op::KeywordNames
            | Op::CallSpread
            | Op::GetIter
            | Op::Unpack
            | Op::DeleteLocal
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
            | Op::GetLen
            | Op::MatchSequence
            | Op::MatchMapping
            | Op::MatchKeys
            | Op::MatchClass
            | Op::RaiseAssertion => $emit!(op_other),
            Op::Raise
            | Op::PushNoExc
            | Op::Reraise
            | Op::PopExc
            | Op::CheckExc
            | Op::BindSpecial
            | Op::ExcInfo
            | Op::Delegate
            | Op::Import
            | Op::ImportFrom => $emit!(op_other),
        }
    };
}

/// The single compile-time switch between tail-call dispatch and the single-switch loop.
#[cfg(kringel_tail_calls)]
mod dispatch {
    use super::{HANDLERS, Handler, State, Table, Value, Vm};
    pub(super) type Step = Value;

    #[inline(always)]
    pub(super) fn table(vm: &Vm) -> Table {
        // Select once per entry. Unlimited programs keep their direct dispatch.
        static METERED: [Handler; super::HANDLER_COUNT] = [super::op_meter; super::HANDLER_COUNT];
        Table(if vm.has_step_budget() {
            METERED.as_ptr()
        } else {
            HANDLERS.as_ptr()
        })
    }

    #[inline(always)]
    pub(super) fn next(vm: &mut Vm, st: &State) -> Step {
        let st = *st;
        let handler = st.handler(st.op() as usize);
        handler(vm, st.next, st.registers, st.sites, st.table, st.error)
    }

    #[allow(
        clippy::needless_pass_by_ref_mut,
        reason = "the single-switch counterpart updates State in place"
    )]
    #[inline(always)]
    pub(super) fn tail(vm: &mut Vm, st: &mut State, handler: Handler) -> Step {
        let st = *st;
        handler(vm, st.next, st.registers, st.sites, st.table, st.error)
    }

    #[inline(always)]
    pub(super) const fn done(value: Value) -> Step {
        value
    }

    #[inline(always)]
    pub(super) const fn done_error() -> Step {
        Value::UNSET
    }

    #[inline]
    pub(super) fn run(vm: &mut Vm, st: &State) -> Value {
        next(vm, st)
    }
}

#[cfg(not(kringel_tail_calls))]
mod dispatch {
    use super::{Handler, State, Value, Vm, run_switch};

    /// `Value::UNSET` continues the loop; any other value ends [`run`]. Using one 8-byte
    /// register avoids stack-returned structs (`sret`) on all 64-bit ABIs including Windows.
    pub(super) type Step = Value;

    #[allow(
        clippy::missing_const_for_fn,
        reason = "the tail-call counterpart calls the next handler and cannot be const"
    )]
    #[inline(always)]
    pub(super) fn next(_vm: &mut Vm, _st: &State) -> Step {
        Value::UNSET
    }

    #[inline(always)]
    pub(super) fn tail(vm: &mut Vm, st: &mut State, handler: Handler) -> Step {
        #[cfg(kringel_inline_switch)]
        {
            // Copying through a local keeps `run_switch`'s scalar pointers in registers along
            // fast paths even when a cold branch calls an outlined handler.
            let mut local = State {
                next: st.next,
                registers: st.registers,
                sites: st.sites,
                error: st.error,
            };
            let step = handler(vm, &mut local);
            st.next = local.next;
            st.registers = local.registers;
            st.sites = local.sites;
            step
        }
        #[cfg(not(kringel_inline_switch))]
        handler(vm, st)
    }

    #[inline(always)]
    pub(super) fn done(value: Value) -> Step {
        debug_assert_ne!(value, Value::UNSET);
        value
    }

    #[inline(always)]
    pub(super) const fn done_error() -> Step {
        // Any non-`UNSET` sentinel ends the loop; `Vm::execute` reads `*error` first.
        Value::NONE
    }

    #[inline]
    pub(super) fn run(vm: &mut Vm, st: &State) -> Value {
        run_switch(vm, st)
    }
}

#[cfg(kringel_inline_switch)]
#[allow(
    clippy::too_many_lines,
    reason = "one match loop keeps instruction state in registers when tail calls are off"
)]
#[inline(never)]
fn run_switch(vm: &mut Vm, st: &State) -> Value {
    let (mut next, mut registers, mut sites, error) = (st.next, st.registers, st.sites, st.error);
    macro_rules! step {
        ($handler:ident) => {{
            let mut local = State {
                next,
                registers,
                sites,
                error,
            };
            let value = $handler(vm, &mut local);
            if value != Value::UNSET {
                return value;
            }
            (next, registers, sites) = (local.next, local.registers, local.sites);
        }};
    }
    loop {
        let op = State {
            next,
            registers,
            sites,
            error,
        }
        .op();
        dispatch_ops!(op, step);
    }
}

/// Unoptimized, debug, sanitizer, and Miri builds keep one `State` on the stack so nested
/// Rust/Python calls preserve recursion depth instead of allocating one `State` per arm.
#[cfg(all(not(kringel_tail_calls), not(kringel_inline_switch)))]
#[inline(never)]
fn run_switch(vm: &mut Vm, st: &State) -> Value {
    macro_rules! pick {
        ($handler:ident) => {
            $handler as Handler
        };
    }
    let mut st = State {
        next: st.next,
        registers: st.registers,
        sites: st.sites,
        error: st.error,
    };
    loop {
        let handler = dispatch_ops!(st.op(), pick);
        let value = handler(vm, &mut st);
        if value != Value::UNSET {
            return value;
        }
    }
}

#[cfg(kringel_tail_calls)]
const HANDLER_COUNT: usize = Op::ALL.len();

#[cfg(kringel_tail_calls)]
#[allow(
    clippy::indexing_slicing,
    reason = "compile-time table build indexed by Op::ALL discriminants"
)]
static HANDLERS: [Handler; HANDLER_COUNT] = {
    macro_rules! handler_ptr {
        ($handler:ident) => {
            $handler as Handler
        };
    }
    let mut table = [op_other as Handler; HANDLER_COUNT];
    let mut index = 0;
    while index < HANDLER_COUNT {
        let op = Op::ALL[index];
        table[op as usize] = dispatch_ops!(op, handler_ptr);
        index += 1;
    }
    table
};

/// Position of built-in `len` in [`BUILT_INS`], located at compile time so reordering
/// [`BUILT_INS`] stays safe while the runtime comparison reads the single `static` slice.
#[allow(
    clippy::indexing_slicing,
    reason = "compile-time scan over BUILT_INS with explicit bounds checks"
)]
const LEN_INDEX: usize = {
    let mut index = 0;
    let mut found = usize::MAX;
    while index < BUILT_INS.len() {
        let name = BUILT_INS[index].name.as_bytes();
        if name.len() == 3 && name[0] == b'l' && name[1] == b'e' && name[2] == b'n' {
            found = index;
            break;
        }
        index += 1;
    }
    assert!(found != usize::MAX, "built-in len must exist");
    found
};

#[cfg(test)]
pub(super) mod fast_path_hits {
    use std::cell::Cell;

    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub(in crate::interpreter) struct Counts {
        pub len: usize,
        pub list_append: usize,
        pub dict_get: usize,
    }

    thread_local! {
        static COUNTS: Cell<Counts> = const {
            Cell::new(Counts {
                len: 0,
                list_append: 0,
                dict_get: 0,
            })
        };
    }

    pub(in crate::interpreter) fn reset() {
        COUNTS.set(Counts::default());
    }

    pub(in crate::interpreter) fn snapshot() -> Counts {
        COUNTS.get()
    }

    pub(super) fn record_len() {
        COUNTS.update(|mut c| {
            c.len += 1;
            c
        });
    }

    pub(super) fn record_list_append() {
        COUNTS.update(|mut c| {
            c.list_append += 1;
            c
        });
    }

    pub(super) fn record_dict_get() {
        COUNTS.update(|mut c| {
            c.dict_get += 1;
            c
        });
    }
}

/// Defines one bytecode handler with the active dispatch signature.
#[cfg(kringel_tail_calls)]
macro_rules! def_handler {
    ($(#[$meta:meta])* fn $name:ident($vm:ident, $st:ident) $body:block) => {
        $(#[$meta])*
        fn $name(
            $vm: &mut Vm,
            next: *const LinkedInstruction,
            registers: *mut Value,
            sites: *const Site,
            table: Table,
            error: *mut Option<Raised>,
        ) -> dispatch::Step {
            #[allow(unused_mut, reason = "one macro covers mutating and non-mutating handlers")]
            let mut $st = State { next, registers, sites, table, error };
            $body
        }
    };
}

#[cfg(not(kringel_tail_calls))]
macro_rules! def_handler {
    ($(#[$meta:meta])* fn $name:ident($vm:ident, $st:ident) $body:block) => {
        $(#[$meta])*
        fn $name($vm: &mut Vm, $st: &mut State) -> dispatch::Step $body
    };
}

/// Hot handlers: inlined into `run_switch` in optimized fallback builds, separate functions
/// with tail calls or in debug/unoptimized builds.
macro_rules! handlers {
    ($($(#[$meta:meta])* fn $name:ident($vm:ident, $st:ident) $body:block)*) => {
        $(def_handler! {
            $(#[$meta])*
            #[cfg_attr(kringel_inline_switch, inline(always))]
            fn $name($vm, $st) $body
        })*
    };
}

/// Split fast-path handlers: kept `#[inline(never)]` with tail calls so hot callers stay leaf
/// functions, but inlined into `run_switch` in optimized fallback builds.
macro_rules! split_handlers {
    ($($(#[$meta:meta])* fn $name:ident($vm:ident, $st:ident) $body:block)*) => {
        $(def_handler! {
            $(#[$meta])*
            #[cfg_attr(kringel_tail_calls, inline(never))]
            #[cfg_attr(kringel_inline_switch, inline(always))]
            fn $name($vm, $st) $body
        })*
    };
}

/// Outlined handlers: stay `#[inline(never)]` in both dispatch modes.
macro_rules! outlined_handlers {
    ($($(#[$meta:meta])* fn $name:ident($vm:ident, $st:ident) $body:block)*) => {
        $(def_handler! { $(#[$meta])* #[inline(never)] fn $name($vm, $st) $body })*
    };
}

// The metered table passes each instruction through this handler once.
// Internal continuations use tail() and bypass the table.
#[cfg(kringel_tail_calls)]
def_handler! {
    #[inline(never)]
    #[allow(clippy::indexing_slicing, reason = "HANDLERS has one entry for every Op")]
    fn op_meter(vm, st) {
        if let Err(error) = vm.charge_step() {
            // SAFETY: execute owns the live error slot throughout dispatch.
            unsafe { *st.error = Some(error) };
            return dispatch::done_error();
        }
        let handler = HANDLERS[st.op() as usize];
        st.tail(vm, handler)
    }
}

macro_rules! define_binary_op {
    ($($name:ident => $small:path),+ $(,)?) => {
        handlers! {
            $(fn $name(vm, st) {
                let ins = st.ins();
                if let Some(value) = $small(st.get(ins.b), st.get(ins.c)) {
                    return st.set_next(vm, ins.a, value);
                }
                st.tail(vm, op_slow_binary)
            })+
        }
    };
}

macro_rules! define_cmp_op {
    ($($name:ident => $cmp:path),+ $(,)?) => {
        handlers! {
            $(fn $name(vm, st) {
                let ins = st.ins();
                if let Some(value) = small::compare(st.get(ins.b), st.get(ins.c), $cmp) {
                    return st.set_next(vm, ins.a, value);
                }
                st.tail(vm, op_slow_cmp)
            })+
        }
    };
}

#[inline(always)]
fn fail_unwind(vm: &mut Vm, st: &mut State, error: Raised) -> dispatch::Step {
    let transfer = vm.unwind(error, st.next.wrapping_add(1), false);
    st.resume_unwind(vm, transfer)
}

impl State {
    // The cold search must return before dispatch. Otherwise each catch can leave
    // a Rust frame on the stack, even in a loop with no Python calls.
    #[inline(always)]
    fn resume_unwind(&mut self, vm: &mut Vm, transfer: Transfer) -> dispatch::Step {
        match transfer {
            Transfer::Caught => {
                self.reload_frame(vm);
                self.check_interrupts_next(vm)
            }
            Transfer::Escaped(error) => {
                // SAFETY: `error` points to `Vm::execute`'s local slot.
                unsafe { *self.error = Some(error) };
                dispatch::done_error()
            }
        }
    }
}

#[inline]
fn fast_len(vm: &Vm, value: Value) -> Option<Value> {
    let n = if let Some(l) = vm.heap.get_exact::<List>(value) {
        l.items.len()
    } else if let Some(s) = vm.heap.str_exact(value) {
        s.char_len()
    } else if let Some(t) = vm.heap.tuple_exact(value) {
        t.len()
    } else {
        vm.heap.get_exact::<Dict>(value)?.table.len()
    };
    Value::small_int(i64::try_from(n).ok()?)
}

define_binary_op! {
    op_add => small::add,
    op_sub => small::sub,
    op_mul => small::mul,
    op_floor_div => small::floor_div,
    op_mod => small::modulo,
}
define_cmp_op! {
    op_eq => i64::eq,
    op_ne => i64::ne,
    op_lt => i64::lt,
    op_le => i64::le,
    op_gt => i64::gt,
    op_ge => i64::ge,
}

macro_rules! result_handlers {
    (
        $group:ident {
            $($(#[$meta:meta])* fn $name:ident($vm:ident, $st:ident, $ins:ident) => $expr:expr;)*
        }
    ) => {
        $group! {
            $($(#[$meta])* fn $name($vm, $st) {
                let $ins = $st.ins();
                $st.save_continuation($vm);
                let res = $expr;
                $st.finish_result($vm, res, $ins.a)
            })*
        }
    };
}

result_handlers!(outlined_handlers {
    #[cold]
    fn op_slow_binary(vm, st, ins) => vm.slow_operator(ins.op, st.get(ins.b), st.get(ins.c));
    #[cold]
    fn op_slow_cmp(vm, st, ins) => vm.slow_comparison(ins);
    #[cold]
    fn op_get_item_other(vm, st, ins) => vm.other_item(st.get(ins.b), st.get(ins.c));
});

outlined_handlers! {
    #[cold]
    fn op_get_attr_other(vm, st) {
        let ins = st.ins();
        let (object, site) = (st.get(ins.b), st.site(ins.c));
        let getter = vm.cached_property(object, site);
        let getter = if getter == Value::UNSET {
            let value = vm.cached_other_attribute(object, site);
            if value != Value::UNSET {
                return st.set_next(vm, ins.a, value);
            }
            st.save_continuation(vm);
            match vm.load_attribute(object, site) {
                Ok(Value::UNSET) => site.value.get(),
                result => return st.finish_result(vm, result, ins.a),
            }
        } else {
            getter
        };
        st.enter_property(vm, ins.a, object, None, getter)
    }

    #[cold]
    fn op_set_attr_other(vm, st) {
        let ins = st.ins();
        let (object, value, site) = (st.get(ins.a), st.get(ins.b), st.site(ins.c));
        let setter = if value == Value::UNSET {
            Value::UNSET
        } else {
            vm.cached_property(object, site)
        };
        let setter = if setter == Value::UNSET {
            st.save_continuation(vm);
            match vm.store_attribute(object, value, site) {
                Ok(Value::UNSET) => site.value.get(),
                result => return st.finish_result(vm, result, ins.a),
            }
        } else {
            setter
        };
        st.enter_property(vm, 0, object, Some(value), setter)
    }
}

result_handlers!(split_handlers {
    fn op_set_item_other(vm, st, ins) => {
        vm.set_other_item(st.get(ins.a), st.get(ins.b), st.get(ins.c))
    };
});

result_handlers!(handlers {
    fn op_build(vm, st, ins) => vm.build(ins);
});

outlined_handlers! {
    #[cold]
    fn fail_unset(vm, st) { st.fail(vm, Raised::unset()) }
    #[cold]
    fn fail_recursion(vm, st) { st.fail(vm, Raised::recursion_error()) }
    #[cold]
    fn fail_missing_global(vm, st) {
        let r = vm.missing_global(st.ins().value() as usize);
        st.fail(vm, r)
    }
    #[cold]
    fn fail_unbound_local(vm, st) {
        let r = vm.unbound_local(st.ins().a);
        st.fail(vm, r)
    }

    #[cold]
    fn fail_wrong_init(vm, st) {
        let value = st.get(st.ins().a);
        let error = vm.wrong_init_result(value);
        vm.interpreter.pop_frame();
        st.reload_frame(vm);
        let transfer = vm.unwind(error, st.next, false);
        st.resume_unwind(vm, transfer)
    }

    #[cold]
    fn op_interrupt(vm, st) {
        if vm.handle_interrupts(st.next) {
            // SAFETY: `error` points to `Vm::execute`'s local slot.
            unsafe { *st.error = Some(Raised::Stopped) };
            return dispatch::done_error();
        }
        st.reload_frame(vm);
        st.next(vm)
    }
}

handlers! {

    fn op_load_const(vm, st) {
        let ins = st.ins();
        // SAFETY: Constant index is in bounds by rule 1.
        let value = unsafe { *vm.interpreter.constants.get_unchecked(ins.value() as usize) };
        st.set_next(vm, ins.a, value)
    }

    fn op_load_int(vm, st) {
        let ins = st.ins();
        st.set_next(vm, ins.a, Value::from_i32(ins.value()))
    }
    fn op_is(vm, st) {
        let ins = st.ins();
        st.set_next(vm, ins.a, Value::bool(st.get(ins.b) == st.get(ins.c)))
    }
    fn op_is_not(vm, st) {
        let ins = st.ins();
        st.set_next(vm, ins.a, Value::bool(st.get(ins.b) != st.get(ins.c)))
    }
    fn op_jump(vm, st) { st.jump_next(vm, st.ins().value()) }

    fn op_load_special(vm, st) {
        let ins = st.ins();
        let v = match ins.value() {
            0 => Value::NONE, 1 => Value::FALSE, 2 => Value::TRUE, 3 => Value::ELLIPSIS,
            _ => Value::NOT_IMPLEMENTED,
        };
        st.set_next(vm, ins.a, v)
    }
    fn op_move(vm, st) {
        let ins = st.ins();
        let v = st.get(ins.b);
        if v == Value::UNSET { return st.tail(vm, fail_unset); }
        st.set_next(vm, ins.a, v)
    }
    fn op_load_global(vm, st) {
        let ins = st.ins();
        // SAFETY: Global slot is in bounds by rule 1; reading through `globals` stays valid
        // once an engine can load new code.
        let v = unsafe { *vm.interpreter.globals.get_unchecked(ins.value() as usize) };
        if v == Value::UNSET { return st.tail(vm, fail_missing_global); }
        st.set_next(vm, ins.a, v)
    }
    fn op_store_global(vm, st) {
        let ins = st.ins();
        let v = st.get(ins.a);
        if v == Value::UNSET { return st.tail(vm, fail_unset); }
        let slot = ins.value() as usize;
        // SAFETY: Global and `is_own` slots exist by rules 1 and 2.
        unsafe {
            *vm.interpreter.globals.get_unchecked_mut(slot) = v;
            *vm.interpreter.is_own.get_unchecked_mut(slot) = true;
        }
        st.step_next(vm)
    }
    fn op_check_local(vm, st) {
        if st.get(st.ins().a) == Value::UNSET { return st.tail(vm, fail_unbound_local); }
        st.step_next(vm)
    }
    fn op_neg(vm, st) {
        let ins = st.ins();
        if let Some(v) = small::negate(st.get(ins.b)) { return st.set_next(vm, ins.a, v); }
        st.tail(vm, op_other)
    }
    fn op_not(vm, st) {
        let ins = st.ins();
        let v = match st.get(ins.b) {
            Value::TRUE => Value::FALSE,
            Value::FALSE | Value::NONE => Value::TRUE,
            _ => return st.tail(vm, op_other),
        };
        st.set_next(vm, ins.a, v)
    }
    fn op_jump_if_false(vm, st) {
        let ins = st.ins();
        match st.get(ins.a) {
            Value::TRUE => st.step_next(vm),
            Value::FALSE | Value::NONE => st.jump_next(vm, ins.value()),
            _ => st.tail(vm, op_other),
        }
    }
    fn op_jump_if_true(vm, st) {
        let ins = st.ins();
        match st.get(ins.a) {
            Value::TRUE => st.jump_next(vm, ins.value()),
            Value::FALSE | Value::NONE => st.step_next(vm),
            _ => st.tail(vm, op_other),
        }
    }
    fn op_jump_if_set(vm, st) {
        let ins = st.ins();
        if st.get(ins.a) != Value::UNSET { return st.jump_next(vm, ins.value()); }
        st.step_next(vm)
    }
    fn op_call(vm, st) {
        let ins = st.ins();
        let (first, count) = (usize::from(ins.b) + 1, usize::from(ins.c));
        if let Some(code) = vm.plain_code(st.get(ins.b), count) {
            return st.enter_plain(vm, ins.a, first, count, code);
        }
        st.tail(vm, op_call_fast)
    }
    fn op_call_method(vm, st) {
        let ins = st.ins();
        let (first, count) = st.method_args(ins);
        if let Some(code) = vm.plain_code(st.get(ins.b), count) {
            return st.enter_plain(vm, ins.a, first, count, code);
        }
        st.tail(vm, op_call_method_fast)
    }
}

split_handlers! {
    /// Frame-free fast path for `len(x)` on exact built-in containers.
    #[allow(
        clippy::indexing_slicing,
        reason = "LEN_INDEX is verified in bounds of BUILT_INS at compile time"
    )]
    fn op_call_fast(vm, st) {
        let ins = st.ins();
        if ins.c == 1
            && let Some(native) = vm.heap.get::<NativeFunction>(st.get(ins.b))
            && ptr::eq(native.function, &raw const BUILT_INS[LEN_INDEX])
            && let Some(length) = fast_len(vm, st.at(usize::from(ins.b) + 1))
        {
            #[cfg(test)]
            fast_path_hits::record_len();
            return st.set_next(vm, ins.a, length);
        }
        st.tail(vm, op_call_other)
    }
    /// Frame-free fast path for `list.append(x)` and slim handoff for `dict.get`.
    fn op_call_method_fast(vm, st) {
        let ins = st.ins();
        let (first, count) = st.method_args(ins);
        if count >= 2
            && let Some(function) = vm.heap.get::<NativeFunction>(st.get(ins.b)).map(|n| n.function)
        {
            if count == 2 && ptr::eq(function, &raw const list::APPEND)
                && vm.push_to_list(st.at(first), st.at(first + 1))
            {
                #[cfg(test)]
                fast_path_hits::record_list_append();
                return st.set_next(vm, ins.a, Value::NONE);
            }
            if count <= 3 && ptr::eq(function, &raw const dict::GET) {
                return st.tail(vm, op_call_dict_get);
            }
        }
        st.tail(vm, op_call_other)
    }
    /// Slim handler for `dict.get` so it does not pay `op_call_other`'s register spills.
    fn op_call_dict_get(vm, st) {
        let ins = st.ins();
        let (first, count) = st.method_args(ins);
        let default = if count == 3 { st.at(first + 2) } else { Value::NONE };
        if default != Value::UNSET {
            let v = vm.get_from_dict(st.at(first), st.at(first + 1), default);
            if v != Value::UNSET {
                #[cfg(test)]
                fast_path_hits::record_dict_get();
                return st.set_next(vm, ins.a, v);
            }
        }
        st.tail(vm, op_call_other)
    }
    /// Returns from `__init__`, a `@property` setter (`FrameKind::Discard`), or an entry frame.
    fn op_return_other(vm, st) {
        let value = st.get(st.ins().a);
        // SAFETY: Caller verified `frames.last()` is not `FrameKind::Call`.
        let kind = unsafe { vm.interpreter.frames.last().unwrap_unchecked().kind };
        if kind == FrameKind::Init {
            if value != Value::NONE { return st.tail(vm, fail_wrong_init); }
            let object = vm.interpreter.new_objects.last().copied().unwrap_or(Value::NONE);
            // SAFETY: An Init frame is active.
            let frame = unsafe { vm.interpreter.pop_frame().unwrap_unchecked() };
            return st.resume_caller(vm, frame.result, object);
        }
        let popped = vm.interpreter.pop_frame();
        if kind.is_generator() {
            vm.release_running();
            if kind == FrameKind::Delegate {
                let Some(frame) = popped else { return st.tail(vm, fail_unset); };
                return st.finish_delegate(vm, frame.result, ResumeResult::Returned(value));
            }
            if kind == FrameKind::Generator {
                st.reload_frame(vm);
                return st.next(vm);
            }
        }
        if kind == FrameKind::Discard {
            st.reload_frame(vm);
            return st.next(vm);
        }
        dispatch::done(value)
    }
    fn op_send(vm, st) {
        let ins = st.ins();
        st.save_continuation(vm);
        if let Err(error) = vm.send_delegate(ins, st.get(ins.b), st.get(ins.c)) {
            return st.fail(vm, error);
        }
        st.reload_frame(vm);
        st.check_interrupts_next(vm)
    }
    fn op_yield(vm, st) {
        let ins = st.ins();
        let value = st.get(ins.a);
        if value == Value::UNSET { return st.tail(vm, fail_unset); }
        let frame = match vm.suspend_generator(st.next.wrapping_add(1), ins.b) {
            Ok(frame) => frame,
            Err(error) => return st.fail(vm, error),
        };
        if frame.kind.is_entry() {
            return dispatch::done(value);
        }
        if frame.kind == FrameKind::Delegate {
            return st.finish_delegate(vm, frame.result, ResumeResult::Yielded(value));
        }
        st.reload_frame(vm);
        st.set(frame.result, value);
        st.step_next(vm)
    }
    fn op_for_iter_other(vm, st) {
        let ins = st.ins();
        let iter = st.get(ins.b);
        if let Some(item) = vm.next_known(iter) {
            st.step_by(2);
            st.set(ins.a, item);
            return st.next(vm);
        }
        st.save_continuation(vm);
        if vm.type_of(iter) == TypeId::GENERATOR {
            match vm.enter_generator_loop(iter, ins.a) {
                Ok(true) => {
                    st.reload_frame(vm);
                    return st.check_interrupts_next(vm);
                }
                Ok(false) => return st.step_next(vm),
                Err(error) => return st.fail(vm, error),
            }
        }
        let item = match vm.next_other(iter) {
            Ok(item) => item,
            Err(raised) => return st.fail(vm, raised),
        };
        st.reload_registers(vm);
        if item == Value::UNSET { return st.step_next(vm); }
        st.step_by(2);
        st.set(ins.a, item);
        st.next(vm)
    }
}

outlined_handlers! {
    /// Handles `Call` and `CallMethod` when no fast path applies, or when the stack or
    /// frame vector must grow.
    #[allow(clippy::too_many_lines)]
    fn op_call_other(vm, st) {
        let ins = st.ins();
        let (a, b, c) = (ins.a, ins.b, ins.c);
        let callee = st.get(b);
        let (mut first, mut count) = if ins.op == Op::CallMethod {
            st.method_args(ins)
        } else {
            (usize::from(b) + 1, usize::from(c))
        };
        if let Some(native) = vm.heap.get::<NativeFunction>(callee) {
            let (function, kind) = (native.function, native.kind);
            let has_unset = (0..count).any(|index| st.at(first + index) == Value::UNSET);
            let parameters = &function.parameters;
            let named = parameters.positional.len();
            let receiver_ok = match kind {
                NativeKind::Method(id) => {
                    count > 0 && {
                        let actual = vm.type_of(st.at(first));
                        actual == id || id == TypeId::OBJECT
                    }
                }
                _ => true,
            };
            let fits = !has_unset
                && receiver_ok
                && count >= usize::from(parameters.required)
                && (count <= named || parameters.rest);
            st.save_continuation(vm);
            let result = if fits {
                vm.can_collect(&[]);
                // SAFETY: An active frame is running.
                let base = unsafe { vm.interpreter.frames.last().unwrap_unchecked().base };
                (function.code)(vm, Args::direct(base + first, count, named))
            } else {
                vm.call_built_in(function, kind, first, count)
            };
            let value = match result {
                Ok(value) => value,
                Err(raised) => return st.fail(vm, raised),
            };
            st.step_by(1);
            st.reload_registers(vm);
            st.set(a, value);
            return st.check_interrupts_next(vm);
        }
        if let Some((function, receiver)) = vm.local_function_target(callee) {
            if (0..count).any(|index| st.at(first + index) == Value::UNSET) {
                return st.fail(vm, Raised::unset());
            }
            if vm.interpreter.frames.len() >= vm.recursion_limit() {
                return st.fail(vm, Raised::recursion_error());
            }
            if receiver != Value::UNSET {
                first -= 1;
                st.set_at(first, receiver);
                count += 1;
            }
            // SAFETY: Rule 1 keeps the instruction after a call inside the function.
            let after = unsafe { st.next.add(1) };
            // SAFETY: An active frame is running.
            let current = unsafe { vm.interpreter.frames.last_mut().unwrap_unchecked() };
            let start = current.base + first;
            current.next = after;
            let result = vm.push_local_function(function, start, count, a);
            return st.finish_call(vm, after, result, a);
        }
        let (new_object, init_code) = match vm.new_instance(callee, first, count) {
            Ok(pair) => pair,
            Err(error) => return st.fail(vm, error),
        };
        if init_code.is_null() {
            if new_object != Value::UNSET {
                return st.set_next(vm, a, new_object);
            }
            // SAFETY: Rule 1 keeps the instruction after a call inside the function.
            let after = unsafe { st.next.add(1) };
            vm.set_next(after);
            let result = vm.begin_local_call(callee, first, count, a);
            return st.finish_call(vm, after, result, a);
        }
        // A method call can leave the receiver slot unset. Only validate the
        // actual arguments before taking that slot for the new instance.
        // SAFETY: The code lives as long as the engine by rule 2.
        let code = unsafe { &*init_code };
        if (0..count).any(|index| st.at(first + index) == Value::UNSET) {
            return st.fail(vm, Raised::unset());
        }
        if vm.interpreter.frames.len() >= vm.recursion_limit() {
            return st.fail(vm, Raised::recursion_error());
        }
        first -= 1;
        count += 1;
        if let Err(error) = vm.interpreter.reserve_init() { return st.fail(vm, error); }
        if let Err(error) = vm.interpreter.reserve_frame() { return st.fail(vm, error); }
        // SAFETY: An active frame is running.
        let current = unsafe { vm.interpreter.frames.last_mut().unwrap_unchecked() };
        let base = current.base + first;
        let end = base + usize::from(code.registers);
        if let Err(error) = vm.interpreter.make_room(end) { return st.fail(vm, error); }
        vm.set_next(st.next.wrapping_add(1));
        // SAFETY: `end <= stack.len()`, so the new frame's registers are inside `stack`.
        st.registers = unsafe { vm.interpreter.stack.as_mut_ptr().add(base) };
        for index in count..usize::from(code.registers) {
            // SAFETY: As in `enter_plain`.
            unsafe { st.registers.add(index).write_volatile(Value::UNSET) };
        }
        st.next = code.instructions.as_ptr();
        st.sites = code.sites.as_ptr();
        st.set_at(0, new_object);
        vm.interpreter.new_objects.push(new_object);
        vm.interpreter.frames.push(Frame { next: st.next, code, base, exc_base: vm.interpreter.exception_depth(), result: a, kind: FrameKind::Init });
        st.check_interrupts_next(vm)
    }
}

handlers! {
    fn op_return(vm, st) {
        let value = st.get(st.ins().a);
        if value == Value::UNSET { return st.tail(vm, fail_unset); }
        // SAFETY: An active frame is always on `frames`.
        let kind = unsafe { vm.interpreter.frames.last().unwrap_unchecked().kind };
        if kind != FrameKind::Call { return st.tail(vm, op_return_other); }
        // SAFETY: Checked `frames` is non-empty above.
        let frame = unsafe { vm.interpreter.frames.pop().unwrap_unchecked() };
        vm.interpreter.forget_mappings();
        vm.interpreter.handled.truncate(frame.exc_base as usize);
        st.resume_caller(vm, frame.result, value)
    }
    fn op_for_iter(vm, st) {
        let ins = st.ins();
        if vm.step_limit.is_none()
            && let Some(iter) = vm.heap.get_mut::<IteratorObject>(st.get(ins.b))
            && let IteratorState::Range { next, step, remaining } = &mut iter.state
            && let Some(item) = Value::small_int(*next)
            && let Some(left) = remaining.checked_sub(1)
        {
            *remaining = left;
            *next = next.wrapping_add(*step);
            st.step_by(2);
            st.set(ins.a, item);
            return st.next(vm);
        }
        st.tail(vm, op_for_iter_other)
    }
    fn op_get_item(vm, st) {
        let ins = st.ins();
        if let Some(v) = vm.list_item(st.get(ins.b), st.get(ins.c)) {
            return st.set_next(vm, ins.a, v);
        }
        st.tail(vm, op_get_item_other)
    }
    fn op_set_item(vm, st) {
        let ins = st.ins();
        if vm.set_list_item(st.get(ins.a), st.get(ins.b), st.get(ins.c)) {
            return st.step_next(vm);
        }
        st.tail(vm, op_set_item_other)
    }
    fn op_get_attr(vm, st) {
        let ins = st.ins();
        let v = vm.cached_attribute(st.get(ins.b), st.site(ins.c));
        if v != Value::UNSET { return st.set_next(vm, ins.a, v); }
        st.tail(vm, op_get_attr_other)
    }
    fn op_set_attr(vm, st) {
        let ins = st.ins();
        if vm.set_cached_attribute(st.get(ins.a), st.get(ins.b), st.site(ins.c)) {
            return st.step_next(vm);
        }
        st.tail(vm, op_set_attr_other)
    }
}

outlined_handlers! {
    #[cold]
    fn op_load_method_other(vm, st) {
        let ins = st.ins();
        let (object, site) = (st.get(ins.b), st.site(ins.c));
        if let Some((function, receiver)) = vm.cached_other_method(object, site) {
            st.step_by(1);
            let dst = usize::from(ins.a);
            st.set_at(dst, function);
            st.set_at(dst + 1, receiver);
            return st.next(vm);
        }
        st.save_continuation(vm);
        if let Err(raised) = vm.load_method(object, site, ins.a) {
            return st.fail(vm, raised);
        }
        st.reload_registers(vm);
        st.step_next(vm)
    }
}

handlers! {
    fn op_load_method(vm, st) {
        let ins = st.ins();
        let object = st.get(ins.b);
        let function = vm.cached_method(object, st.site(ins.c));
        if function != Value::UNSET {
            st.step_by(1);
            let dst = usize::from(ins.a);
            st.set_at(dst, function);
            st.set_at(dst + 1, object);
            return st.next(vm);
        }
        st.tail(vm, op_load_method_other)
    }
    fn op_load_cell(vm, st) {
        let ins = st.ins();
        let v = vm.heap.get::<CellObject>(st.get(ins.b)).map_or(Value::UNSET, |c| c.value);
        if v == Value::UNSET { return st.tail(vm, op_other); }
        st.set_next(vm, ins.a, v)
    }
    fn op_store_cell(vm, st) {
        let ins = st.ins();
        let value = st.get(ins.b);
        if let Some(cell) = vm.heap.get_mut::<CellObject>(st.get(ins.a)) && value != Value::UNSET {
            cell.value = value;
            return st.step_next(vm);
        }
        st.tail(vm, op_other)
    }
    fn op_list_append(vm, st) {
        let ins = st.ins();
        if vm.push_to_list(st.get(ins.a), st.get(ins.b)) { return st.step_next(vm); }
        st.tail(vm, op_other)
    }
}

outlined_handlers! {
    /// Runs one remaining or slow-path instruction, then continues via [`State::next`].
    #[allow(clippy::too_many_lines)]
    fn op_other(vm, st) {
        macro_rules! check {
            ($r:expr) => { match $r { Ok(v) => v, Err(e) => return st.fail(vm, e) } };
        }
        macro_rules! truth {
            ($r:expr) => {
                match st.get($r) {
                    Value::TRUE => true,
                    Value::FALSE | Value::NONE => false,
                    v => {
                        let t = check!(vm.slow_truth(v));
                        st.reload_registers(vm);
                        t == Value::TRUE
                    }
                }
            };
        }

        let ins = st.ins();
        if matches!(ins.op, Op::TrueDiv | Op::InPlaceTrueDiv)
            && let Some(value) = numbers::true_div(st.get(ins.b), st.get(ins.c)) {
            return st.set_next(vm, ins.a, value);
        }
        if ins.op != Op::CallKeywords {
            st.save_continuation(vm);
        }
        let result = match ins.op {
            Op::Raise | Op::Reraise => {
                let reraised = ins.b == 0;
                let exc = if reraised {
                    check!(vm.reraise(ins.op == Op::Reraise))
                } else {
                    let cause = (ins.b == 2).then(|| st.at(usize::from(ins.a) + 1));
                    check!(vm.explicit_raise(st.get(ins.a), cause))
                };
                let error = vm.raise_object(exc);
                let transfer = vm.unwind(error, st.next.wrapping_add(1), reraised);
                return st.resume_unwind(vm, transfer);
            }
            Op::PopExc => {
                check!(vm.interpreter.pop_exception());
                return st.step_next(vm);
            }
            Op::PushNoExc => {
                check!(vm.interpreter.push_exception(Value::NONE));
                return st.step_next(vm);
            }
            Op::BindSpecial => vm.bind_context_method(st.get(ins.b), ins.c),
            Op::ExcInfo => {
                let info = check!(vm.exception_info(st.get(ins.b)));
                for (offset, value) in info.into_iter().enumerate() {
                    st.set_at(usize::from(ins.a) + offset, value);
                }
                return st.step_next(vm);
            }
            Op::CheckExc => vm.check_exception(st.get(ins.b), st.get(ins.c)),
            Op::TrueDiv | Op::InPlaceTrueDiv
            | Op::Pow | Op::InPlacePow | Op::MatMul | Op::LShift | Op::RShift | Op::And | Op::Or
            | Op::Xor | Op::InPlaceMatMul | Op::InPlaceLShift | Op::InPlaceRShift
            | Op::InPlaceAnd | Op::InPlaceOr | Op::InPlaceXor => {
                vm.slow_operator(ins.op, st.get(ins.b), st.get(ins.c))
            }
            Op::In | Op::NotIn => vm.membership(ins),
            Op::Neg | Op::Pos | Op::Invert => vm.slow_unary(ins),
            Op::Not => {
                let t = truth!(ins.b);
                return st.set_next(vm, ins.a, Value::bool(!t));
            }
            Op::JumpIfFalse => {
                if truth!(ins.a) {
                    return st.step_next(vm);
                }
                return st.jump_next(vm, ins.value());
            }
            Op::JumpIfTrue => {
                if truth!(ins.a) {
                    return st.jump_next(vm, ins.value());
                }
                return st.step_next(vm);
            }
            Op::CallKeywords => {
                // SAFETY: `KeywordNames` follows `CallKeywords`, and is not last by rule 1.
                let after = unsafe { st.next.add(2) };
                // SAFETY: `KeywordNames` follows `CallKeywords` by rule 1.
                let names = unsafe { (*st.next.add(1)).instruction().value() as usize };
                vm.set_next(after);
                let result = vm.begin_keyword_call(ins, names);
                return st.finish_call(vm, after, result, ins.a);
            }
            Op::CallSpread => {
                // SAFETY: Rule 1 keeps the instruction after a call inside the function.
                let after = unsafe { st.next.add(1) };
                vm.set_next(after);
                let result = vm.begin_spread(ins);
                return st.finish_call(vm, after, result, ins.a);
            }
            Op::GetIter => vm.get_iter(st.get(ins.b)),
            Op::Delegate => vm.prepare_delegate(st.get(ins.b), ins.c),
            Op::LoadCell => return st.fail(vm, vm.no_cell_value(ins.b)),
            Op::StoreCell => return st.fail(vm, vm.no_store(ins)),
            Op::Unpack => {
                check!(vm.unpack(ins));
                st.reload_registers(vm);
                return st.step_next(vm);
            }
            Op::ListAppend => {
                check!(vm.append_to_list(st.get(ins.a), st.get(ins.b)));
                return st.step_next(vm);
            }
            Op::DeleteLocal | Op::DeleteGlobal | Op::MakeFunction | Op::MakeCell | Op::DeleteCell
            | Op::DeleteItem | Op::DeleteAttr | Op::UnpackRest | Op::BuildSet | Op::BuildDict
            | Op::BuildString | Op::SetAdd | Op::DictSet | Op::ListExtend | Op::SetUpdate
            | Op::DictUpdate | Op::KeywordsUpdate | Op::ListToTuple | Op::FormatValue
            | Op::SetDefaults | Op::SetKeywordDefaults | Op::SetAnnotations | Op::SetClosure
            | Op::MakeClass | Op::LoadNamespace | Op::StoreNamespace | Op::DeleteNamespace
            | Op::GetLen | Op::MatchSequence | Op::MatchMapping | Op::MatchKeys | Op::MatchClass
            | Op::Import | Op::ImportFrom | Op::RaiseAssertion => {
                check!(vm.execute_other(ins));
                st.reload_registers(vm);
                return st.step_next(vm);
            }
            // Dedicated handlers never tail into `op_other`, and `verify.rs` forbids jumping to
            // `KeywordNames`. Listed by name so adding a new `Op` fails to compile here too.
            Op::LoadConst | Op::LoadInt | Op::LoadSpecial | Op::Move | Op::LoadGlobal
            | Op::StoreGlobal | Op::CheckLocal | Op::Add | Op::InPlaceAdd | Op::Sub
            | Op::InPlaceSub | Op::Mul | Op::InPlaceMul | Op::FloorDiv | Op::InPlaceFloorDiv
            | Op::Mod | Op::InPlaceMod | Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge
            | Op::Is | Op::IsNot | Op::Jump | Op::JumpIfSet | Op::Call | Op::CallMethod
            | Op::Return | Op::ForIter | Op::GetItem | Op::SetItem | Op::GetAttr | Op::SetAttr
            | Op::LoadMethod | Op::BuildList | Op::BuildTuple | Op::BuildSlice
            | Op::KeywordNames | Op::Yield | Op::Send => Err(unknown_instruction()),
        };
        st.finish_result(vm, result, ins.a)
    }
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
        let next = frame.next;
        let sites = frame.code().sites.as_ptr();
        // The switch loop enters its first instruction without State::next.
        #[cfg(not(kringel_tail_calls))]
        self.charge_step()?;
        // SAFETY: Checked `frames.last()` above.
        let registers = unsafe { self.current_registers() };
        let mut error: Option<Raised> = None;
        let state = State {
            next,
            registers,
            sites,
            #[cfg(kringel_tail_calls)]
            table: dispatch::table(self),
            error: &raw mut error,
        };
        let value = dispatch::run(self, &state);
        if let Some(raised) = error {
            return Err(raised);
        }
        Ok(value)
    }

    /// Evaluates an operator with two operands that has no short way for these.
    #[inline(never)]
    fn slow_operator(&mut self, op: Op, left: Value, right: Value) -> Result<Value, Raised> {
        check_set(left)?;
        check_set(right)?;
        let (operator, fast) = match op {
            Op::Add | Op::InPlaceAdd => {
                // Programs often build text like this.
                if let Some(first) = self.heap.str_exact(left)
                    && let Some(second) = self.heap.str_exact(right)
                {
                    return str::concat(self, (left, first), (right, second));
                }
                (Operator::Add, numbers::add(left, right))
            }
            Op::Sub | Op::InPlaceSub => (Operator::Sub, numbers::sub(left, right)),
            Op::Mul | Op::InPlaceMul => (Operator::Mul, numbers::mul(left, right)),
            Op::TrueDiv | Op::InPlaceTrueDiv => (Operator::TrueDiv, None),
            Op::FloorDiv | Op::InPlaceFloorDiv => {
                (Operator::FloorDiv, numbers::floor_div(left, right))
            }
            Op::Mod | Op::InPlaceMod => (Operator::Mod, numbers::modulo(left, right)),
            Op::Pow | Op::InPlacePow => (Operator::Pow, small::pow(left, right)),
            Op::MatMul | Op::InPlaceMatMul => (Operator::MatMul, None),
            Op::LShift | Op::InPlaceLShift => (Operator::LShift, None),
            Op::RShift | Op::InPlaceRShift => (Operator::RShift, None),
            Op::And | Op::InPlaceAnd => (Operator::And, None),
            Op::Or | Op::InPlaceOr => (Operator::Or, None),
            Op::Xor | Op::InPlaceXor => (Operator::Xor, None),
            _ => return Err(unknown_instruction()),
        };
        if let Some(result) = fast {
            return Ok(result);
        }
        if matches!(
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
        ) {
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
        let op = match instruction.op {
            Op::Neg => UnaryOperator::Neg,
            Op::Pos => UnaryOperator::Pos,
            Op::Invert => UnaryOperator::Invert,
            _ => return Err(unknown_instruction()),
        };
        self.unary_in_registers(op, self.interpreter.local(instruction.b))
    }

    #[inline(never)]
    fn slow_truth(&mut self, value: Value) -> Result<Value, Raised> {
        self.truth_in_registers(value).map(Truth::into_value)
    }

    /// Returns the registers `b` and `c`. `==` would give a result for unset ones.
    fn operands(&self, instruction: Instruction) -> Result<(Value, Value), Raised> {
        let (left, right) = (
            self.interpreter.local(instruction.b),
            self.interpreter.local(instruction.c),
        );
        check_set(left)?;
        check_set(right)?;
        Ok((left, right))
    }

    /// Returns the code of a Python function if a call with `count` arguments needs
    /// nothing but a frame.
    #[inline]
    fn plain_code(&self, callee: Value, count: usize) -> Option<*const Code> {
        let function = self.heap.get_exact::<Function>(callee)?;
        // SAFETY: The code exists by rule 1, see `CodeId`.
        let code: &Code = unsafe {
            self.interpreter
                .codes
                .get_unchecked(function.code.0 as usize)
        };
        (code.plain_count as usize == count).then_some(ptr::from_ref(code))
    }

    /// Returns `(function, receiver)` if `callee` is an exact Python `Function` (with
    /// `receiver == Value::UNSET`) or a `BoundMethod` wrapping an exact Python `Function`.
    #[inline]
    fn local_function_target(&self, callee: Value) -> Option<(Value, Value)> {
        if self.heap.get_exact::<Function>(callee).is_some() {
            return Some((callee, Value::UNSET));
        }
        let method = self.heap.get::<BoundMethod>(callee)?;
        self.heap
            .get_exact::<Function>(method.function)
            .is_some()
            .then_some((method.function, method.receiver))
    }

    /// Creates an object if `callee` is a class that needs only that and a frame for its
    /// `__init__`. Returns it together with the code of `__init__`, in two registers. For
    /// `str(number)`, returns the finished text without any code.
    #[inline(never)]
    fn new_instance(
        &self,
        callee: Value,
        first: usize,
        count: usize,
    ) -> Result<(Value, *const Code), Raised> {
        let Some(id) = self.heap.get_exact::<Type>(callee).map(|class| class.id) else {
            return Ok((Value::UNSET, ptr::null()));
        };
        if is_built_in(id) {
            let text = (id == TypeId::STR && count == 1)
                .then(|| self.interpreter.register(self.interpreter.base() + first))
                .and_then(Value::as_small_int)
                .map(|number| str::from_small_int(self, number))
                .transpose()?;
            return Ok((text.unwrap_or(Value::UNSET), ptr::null()));
        }
        let class = self.type_object(id);
        if !class.flags.has_default_new() {
            return Ok((Value::UNSET, ptr::null()));
        }
        let Some(code) = self.plain_code(class.special(Special::Init), count + 1) else {
            return Ok((Value::UNSET, ptr::null()));
        };
        Ok((self.try_alloc_as(Instance {}, id)?, code))
    }

    /// Calls any value with the `count` registers of the running function from `first` on.
    #[inline(never)]
    fn begin_local_call(
        &mut self,
        callee: Value,
        first: usize,
        count: usize,
        result: u16,
    ) -> Result<Value, Raised> {
        let given = Given {
            start: self.interpreter.base() + first,
            count,
            keywords: Keywords::None,
        };
        self.begin_call(callee, given, result)
    }

    /// `CallKeywords`. `constant` is the position of the tuple with the names.
    #[inline(never)]
    fn begin_keyword_call(&mut self, call: Instruction, constant: usize) -> Result<Value, Raised> {
        let position = self.interpreter.base() + usize::from(call.b);
        let callee = self.interpreter.register(position);
        let names = self
            .interpreter
            .constants
            .get(constant)
            .copied()
            .unwrap_or(Value::UNSET);
        let keyword_count = self.tuple(names).map_or(0, <[Value]>::len);
        // Loading has checked that there are not more names than arguments.
        let count = usize::from(call.c).saturating_sub(keyword_count);
        let start = position + 1;
        let given = Given {
            start,
            count,
            keywords: Keywords::Named {
                names,
                first: start + count,
            },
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
        self.missing_name(name)
    }

    #[cold]
    pub(super) fn missing_name(&self, name: &str) -> Raised {
        // Without its own `__doc__`, a program sees that of the built-in functions.
        if is_missing_built_in(name) || name == "__doc__" {
            // CPython would find it, so a `NameError` would be wrong.
            return Raised::new(
                ErrorKind::NotImplementedError,
                format!("the built-in name '{name}' is not supported yet"),
            );
        }
        self.lookup_error(name, None, &format!("name '{name}' is not defined"))
    }

    #[cold]
    #[inline(never)]
    pub(super) fn unbound_local(&self, local: u16) -> Raised {
        let code = self.interpreter.frames.last().map(Frame::code);
        let name = code
            .and_then(|code| code.locals.get(usize::from(local)))
            .map_or("", |local| kringel_bytecode::local_name(local));
        Raised::new(
            ErrorKind::UnboundLocalError,
            format!(
                "cannot access local variable '{name}' where it is not associated with a value"
            ),
        )
    }
}

/// Checks once per process that the compiled binary actually emits sibling tail calls.
///
/// With LTO, a host crate compiled at `opt-level = 0` overrides `kringel-vm`'s optimization
/// level even though `build.rs` only saw `kringel-vm`'s `OPT_LEVEL`. This check runs a small
/// loop covering fast handlers, a slow binary handler, `op_other`, a plain call, and a return,
/// bails out as soon as stack drift reaches 16 KiB (safe on a 256 KiB stack), and panics if
/// tail calls are missing.
#[cfg(kringel_tail_calls)]
pub fn verify_tail_calls() {
    use std::sync::OnceLock;

    static WORKING: OnceLock<bool> = OnceLock::new();
    assert!(
        *WORKING.get_or_init(check_tail_calls),
        "Kringel was built with tail-call dispatch, but the compiler did not emit tail calls \
         (for example, a host crate built without optimization and with LTO). Prefer building \
         the host with opt-level = 1 or more; as a fallback that uses more Rust stack without \
         optimization, pass --cfg kringel_no_tail_calls."
    );
}

#[cfg(not(kringel_tail_calls))]
pub const fn verify_tail_calls() {}

#[cfg(kringel_tail_calls)]
#[inline(never)]
fn probe_stack_address() -> usize {
    let marker = 0_u8;
    ptr::from_ref(std::hint::black_box(&marker)).addr()
}

/// Probe handler used only during [`check_tail_calls`].
///
/// `ins.a` stores the baseline stack address (masked to 46 bits), `ins.b` holds the round
/// counter, and `ins.c` is `0` inside the loop and `1` after the loop ends.
#[cfg(kringel_tail_calls)]
#[inline(never)]
fn op_probe(
    vm: &mut Vm,
    next: *const LinkedInstruction,
    registers: *mut Value,
    sites: *const Site,
    table: Table,
    error: *mut Option<Raised>,
) -> dispatch::Step {
    const MASK: usize = (1 << 46) - 1;
    const EARLY_BAIL_BYTES: usize = 16 * 1024;
    const FINAL_LIMIT_BYTES: usize = 4096;

    let mut st = State {
        next,
        registers,
        sites,
        table,
        error,
    };
    let ins = st.ins();
    let sp = probe_stack_address() & MASK;
    let baseline = st.get(ins.a);
    if ins.c != 0 {
        let Some(start) = baseline
            .as_small_int()
            .and_then(|v| usize::try_from(v).ok())
        else {
            return dispatch::done(Value::FALSE);
        };
        let diff = (sp.wrapping_sub(start) & MASK).min(start.wrapping_sub(sp) & MASK);
        return dispatch::done(Value::bool(diff < FINAL_LIMIT_BYTES));
    }
    let round = st.get(ins.b).as_small_int().unwrap_or(0);
    if round == 1 {
        let encoded = i64::try_from(sp)
            .ok()
            .and_then(Value::small_int)
            .unwrap_or(Value::UNSET);
        st.set(ins.a, encoded);
    } else if round > 1 {
        let Some(start) = baseline
            .as_small_int()
            .and_then(|v| usize::try_from(v).ok())
        else {
            return dispatch::done(Value::FALSE);
        };
        let diff = (sp.wrapping_sub(start) & MASK).min(start.wrapping_sub(sp) & MASK);
        if diff >= EARLY_BAIL_BYTES {
            return dispatch::done(Value::FALSE);
        }
    }
    st.step_next(vm)
}

/// The startup probe goes through the same verifier and linker as every other program.
#[cfg(kringel_tail_calls)]
fn probe_function(
    positional: u16,
    registers: u16,
    instructions: Vec<Instruction>,
) -> kringel_bytecode::Function {
    kringel_bytecode::Function {
        name: String::new(),
        qualified_name: String::new(),
        kind: kringel_bytecode::FunctionKind::Plain,
        handlers: Vec::new(),
        doc: None,
        positional_only: 0,
        positional,
        keyword_only: 0,
        has_rest: false,
        has_keywords: false,
        registers,
        locals: vec![String::new(); usize::from(positional)],
        first_free: positional,
        free: Vec::new(),
        sites: Vec::new(),
        instructions,
        lines: vec![kringel_bytecode::LineEntry { start: 0, line: 1 }],
    }
}

#[cfg(kringel_tail_calls)]
#[allow(
    clippy::indexing_slicing,
    reason = "registers, codes, and HANDLERS indices are fixed constants in bounds"
)]
#[cold]
#[inline(never)]
fn check_tail_calls() -> bool {
    use super::CodeId;

    const ROUNDS: i32 = 1000;
    const R_I: u16 = 0;
    const R_LIMIT: u16 = 1;
    const R_ONE: u16 = 2;
    const R_CALLEE: u16 = 3;
    const R_ARG: u16 = 4;
    const R_F1: u16 = 5;
    const R_F2: u16 = 6;
    const R_PROBE_SP: u16 = 7;
    const R_TMP: u16 = 8;
    const R_COND: u16 = 9;

    // Use Eq for the probe because all three operands are valid registers.
    // Only the private dispatch table below gives it a different handler.
    const MAIN_CODE: [Instruction; 12] = [
        Instruction::abc(Op::Eq, R_PROBE_SP, R_I, 0),
        Instruction::abc(Op::Move, R_ARG, R_I, 0),
        Instruction::abc(Op::Call, R_TMP, R_CALLEE, 1),
        Instruction::abc(Op::Add, R_TMP, R_F1, R_F2),
        Instruction::abc(Op::TrueDiv, R_TMP, R_I, R_ONE),
        Instruction::abc(Op::Sub, R_TMP, R_I, R_ONE),
        Instruction::abc(Op::Add, R_I, R_I, R_ONE),
        Instruction::abc(Op::Lt, R_COND, R_I, R_LIMIT),
        Instruction::wide(Op::JumpIfFalse, R_COND, 1),
        Instruction::wide(Op::Jump, 0, -10),
        Instruction::abc(Op::Eq, R_PROBE_SP, R_LIMIT, 1),
        Instruction::abc(Op::Return, R_I, 0, 0),
    ];

    let mut vm = Vm::new_bare();
    let program = kringel_bytecode::Program {
        file_name: String::new(),
        globals: Vec::new(),
        names: Vec::new(),
        constants: Vec::new(),
        functions: vec![
            probe_function(0, 10, MAIN_CODE.to_vec()),
            probe_function(1, 1, vec![Instruction::abc(Op::Return, 0, 0, 0)]),
        ],
    };
    let Ok(program) = program.verify() else {
        return false;
    };
    if vm.load(Value::UNSET, &program).is_err() {
        return false;
    }

    let Ok(callee) = vm.heap.try_alloc(Function {
        code: CodeId(1),
        defaults: Value::UNSET,
        keyword_defaults: Value::UNSET,
        closure: Box::default(),
        details: None,
    }) else {
        return false;
    };
    vm.interpreter.stack[usize::from(R_I)] = Value::from_i32(0);
    vm.interpreter.stack[usize::from(R_LIMIT)] = Value::from_i32(ROUNDS);
    vm.interpreter.stack[usize::from(R_ONE)] = Value::from_i32(1);
    vm.interpreter.stack[usize::from(R_CALLEE)] = callee;
    vm.interpreter.stack[usize::from(R_ARG)] = Value::from_i32(0);
    vm.interpreter.stack[usize::from(R_F1)] = Value::float(1.5);
    vm.interpreter.stack[usize::from(R_F2)] = Value::float(2.5);

    let main_ptr = ptr::from_ref(&*vm.interpreter.codes[0]);
    let next = vm.interpreter.codes[0].instructions.as_ptr();
    let sites = vm.interpreter.codes[0].sites.as_ptr();
    if vm.interpreter.reserve_frame().is_err() {
        return false;
    }
    vm.interpreter.frames.push(Frame {
        next,
        code: main_ptr,
        exc_base: 0,
        base: 0,
        result: 0,
        kind: FrameKind::Entry,
    });

    let mut table = HANDLERS;
    table[Op::Eq as usize] = op_probe;
    let mut error: Option<Raised> = None;
    let state = State {
        next,
        registers: vm.interpreter.stack.as_mut_ptr(),
        sites,
        table: Table(std::hint::black_box(&table).as_ptr()),
        error: &raw mut error,
    };
    let result = dispatch::run(&mut vm, &state);
    error.is_none() && result == Value::TRUE
}
