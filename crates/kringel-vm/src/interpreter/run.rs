//! The main loop, and what it does when a program ends early.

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

use std::sync::Arc;

use kringel_bytecode::{Instruction, Op, VerifiedProgram, is_missing_built_in};

use super::call::wrong_argument_count;
use super::{Code, CodeId, Frame, FrameKind};
use crate::error::{ErrorKind, Raised, RunError, TraceEntry};
use crate::heap::Function;
use crate::int::small;
use crate::native::Keywords;
use crate::types::{Comparison, Operator, UnaryOperator};
use crate::value::Value;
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
    #[inline]
    fn registers(&mut self) -> *mut Value {
        let base = self.interpreter.frames.last().map_or(0, |frame| frame.base);
        // SAFETY: The position is inside the stack by rule 3.
        unsafe { self.interpreter.stack.as_mut_ptr().add(base) }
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
    #[allow(
        clippy::too_many_lines,
        reason = "one function lets the compiler keep the state of the loop in processor registers"
    )]
    // Inside another function, the loop would share the processor registers with
    // the code around it. That makes calls slower.
    #[inline(never)]
    pub fn execute(&mut self) -> Result<Value, Raised> {
        let interrupt = Arc::clone(self.interrupt());
        let globals = self.interpreter.globals.as_mut_ptr();
        let Some(frame) = self.interpreter.frames.last() else {
            return Ok(Value::NONE);
        };
        let mut next = frame.next;
        // After every call to code that can run a program, the stack may have moved, and
        // this must be set again. The macros below that name such code do it.
        let mut registers = self.registers();

        // Reads a register that the current instruction uses.
        macro_rules! get {
            ($register:expr) => {
                // SAFETY: The register belongs to the current frame by rule 1, and
                // rule 3 covers its memory.
                unsafe { *registers.add(usize::from($register)) }
            };
        }
        macro_rules! set {
            ($register:expr, $value:expr) => {{
                let value = $value;
                // SAFETY: As in `get`.
                unsafe { *registers.add(usize::from($register)) = value }
            }};
        }
        // Leaves the loop if the result is an error.
        macro_rules! check {
            ($result:expr) => {
                match $result {
                    Ok(value) => value,
                    Err(raised) => break raised,
                }
            };
        }
        macro_rules! handle_interrupts {
            () => {
                if interrupt.is_any_requested() && self.handle_interrupts(next) {
                    return Err(Raised::Stopped);
                }
            };
        }
        macro_rules! jump {
            ($instruction:expr) => {{
                let distance = $instruction.value();
                // SAFETY: The target is an instruction of this function by rule 1.
                next = unsafe { next.offset(distance as isize) };
                if distance < 0 {
                    handle_interrupts!();
                }
            }};
        }
        // Calls a function that can run a program. Its operands must be in registers.
        macro_rules! call_out {
            ($result:expr) => {{
                let result = check!($result);
                registers = self.registers();
                result
            }};
        }
        macro_rules! operator {
            ($instruction:expr, $fast:expr, $slow:expr) => {{
                let left = get!($instruction.b);
                let right = get!($instruction.c);
                let result = match $fast(left, right) {
                    Some(result) => result,
                    None => call_out!($slow(self, left, right)),
                };
                set!($instruction.a, result);
            }};
        }
        macro_rules! arithmetic {
            ($instruction:expr, $op:ident, $fast:expr) => {
                operator!($instruction, $fast, |vm: &mut Self, left, right| vm
                    .slow_binary(Operator::$op, left, right))
            };
        }
        macro_rules! in_place {
            ($instruction:expr, $op:ident, $fast:expr) => {
                operator!($instruction, $fast, |vm: &mut Self, left, right| vm
                    .slow_in_place(Operator::$op, left, right))
            };
        }
        macro_rules! comparison {
            ($instruction:expr, $op:ident, $test:path) => {
                operator!(
                    $instruction,
                    |left, right| small::compare(left, right, $test),
                    |vm: &mut Self, left, right| vm.slow_compare(Comparison::$op, left, right)
                )
            };
        }
        macro_rules! truth {
            ($register:expr) => {
                match get!($register) {
                    Value::TRUE => true,
                    Value::FALSE => false,
                    value => call_out!(self.truth_in_registers(value)),
                }
            };
        }

        let raised = loop {
            // SAFETY: `next` points to an instruction. That is true at the start by
            // rule 5, and rule 1 keeps it true after a jump and after any other
            // instruction, because the last one is a jump or a return.
            let instruction = unsafe { *next };
            // SAFETY: This points at most to the end of the instructions.
            next = unsafe { next.add(1) };
            let Instruction { op, a, b, c } = instruction;
            match op {
                Op::LoadConst => {
                    let index = instruction.value() as usize;
                    // SAFETY: The constant exists by rule 1.
                    set!(a, unsafe {
                        *self.interpreter.constants.get_unchecked(index)
                    });
                }
                Op::LoadInt => set!(a, Value::from_i32(instruction.value())),
                Op::LoadSpecial => set!(
                    a,
                    match instruction.value() {
                        0 => Value::NONE,
                        1 => Value::FALSE,
                        2 => Value::TRUE,
                        _ => break Raised::not_supported("this special value"),
                    }
                ),
                Op::Move => {
                    let value = get!(b);
                    if value == Value::UNSET {
                        break Raised::unset();
                    }
                    set!(a, value);
                }
                Op::LoadGlobal => {
                    let slot = instruction.value() as usize;
                    // SAFETY: The global exists by rule 1, and `globals` does not
                    // move while a program runs.
                    let mut value = unsafe { *globals.add(slot) };
                    if value == Value::UNSET {
                        value = check!(self.built_in(slot));
                    }
                    set!(a, value);
                }
                Op::StoreGlobal => {
                    let value = get!(a);
                    if value == Value::UNSET {
                        break Raised::unset();
                    }
                    // SAFETY: As for `LoadGlobal`.
                    unsafe { *globals.add(instruction.value() as usize) = value };
                }
                Op::CheckLocal => {
                    if get!(a) == Value::UNSET {
                        break self.unbound_local(a);
                    }
                }
                Op::Add => arithmetic!(instruction, Add, small::add),
                Op::Sub => arithmetic!(instruction, Sub, small::sub),
                Op::Mul => arithmetic!(instruction, Mul, small::mul),
                Op::FloorDiv => arithmetic!(instruction, FloorDiv, small::floor_div),
                Op::Mod => arithmetic!(instruction, Mod, small::modulo),
                Op::Pow => arithmetic!(instruction, Pow, small::pow),
                Op::InPlaceAdd => in_place!(instruction, Add, small::add),
                Op::InPlaceSub => in_place!(instruction, Sub, small::sub),
                Op::InPlaceMul => in_place!(instruction, Mul, small::mul),
                Op::InPlaceFloorDiv => in_place!(instruction, FloorDiv, small::floor_div),
                Op::InPlaceMod => in_place!(instruction, Mod, small::modulo),
                Op::InPlacePow => in_place!(instruction, Pow, small::pow),
                Op::Eq => comparison!(instruction, Eq, i64::eq),
                Op::Ne => comparison!(instruction, Ne, i64::ne),
                Op::Lt => comparison!(instruction, Lt, i64::lt),
                Op::Le => comparison!(instruction, Le, i64::le),
                Op::Gt => comparison!(instruction, Gt, i64::gt),
                Op::Ge => comparison!(instruction, Ge, i64::ge),
                Op::Neg => {
                    let value = get!(b);
                    let result = if let Some(result) = small::negate(value) {
                        result
                    } else {
                        call_out!(self.slow_unary(UnaryOperator::Neg, value))
                    };
                    set!(a, result);
                }
                Op::Not => {
                    let truth = truth!(b);
                    set!(a, Value::bool(!truth));
                }
                Op::Jump => jump!(instruction),
                Op::JumpIfFalse => {
                    if !truth!(a) {
                        jump!(instruction);
                    }
                }
                Op::JumpIfTrue => {
                    if truth!(a) {
                        jump!(instruction);
                    }
                }
                Op::MakeFunction => {
                    let function = Function {
                        code: CodeId(instruction.value() as u32),
                        defaults: Value::UNSET,
                        keyword_defaults: Value::UNSET,
                        closure: Box::default(),
                        details: None,
                    };
                    set!(a, self.heap.alloc(function));
                }
                Op::Call => {
                    let target = get!(b);
                    let count = usize::from(c);
                    let Some(function) = self.heap.get_exact::<Function>(target) else {
                        self.set_next(next);
                        let result = call_out!(self.call_other_callee(b, count));
                        set!(a, result);
                        handle_interrupts!();
                        continue;
                    };
                    let index = function.code.0 as usize;
                    // SAFETY: The code exists by rule 1, see `CodeId`.
                    let code: *const Code =
                        &raw const **unsafe { self.interpreter.codes.get_unchecked(index) };
                    // SAFETY: The code lives as long as the engine by rule 2.
                    let code = unsafe { &*code };
                    if code.parameters != c {
                        break wrong_argument_count(code, count);
                    }
                    // SAFETY: By rule 1 the last argument is a register, or the
                    // callee if there are no arguments. So this points at most to
                    // the end of the registers.
                    let arguments = unsafe { registers.add(usize::from(b) + 1) };
                    // SAFETY: The arguments are registers as above.
                    if (0..count).any(|index| unsafe { *arguments.add(index) } == Value::UNSET) {
                        break Raised::unset();
                    }
                    if self.interpreter.frames.len() >= self.recursion_limit() {
                        break Raised::recursion_error();
                    }
                    let Some(caller) = self.interpreter.frames.last_mut() else {
                        // This cannot happen, because a frame is running.
                        return Ok(Value::NONE);
                    };
                    caller.next = next;
                    let base = caller.base + usize::from(b) + 1;
                    let end = base + usize::from(code.registers);
                    if end > self.interpreter.stack.len() {
                        self.interpreter.grow_stack(end);
                    }
                    // The stack may have moved.
                    // SAFETY: The registers of the new frame are inside the stack
                    // now, which rule 3 requires.
                    registers = unsafe { self.interpreter.stack.as_mut_ptr().add(base) };
                    for index in code.parameters..code.registers {
                        // A normal write becomes a call to `bzero`, which takes
                        // longer than setting the few registers that most
                        // functions have.
                        // SAFETY: As in `set`.
                        unsafe {
                            registers
                                .add(usize::from(index))
                                .write_volatile(Value::UNSET);
                        }
                    }
                    next = code.instructions.as_ptr();
                    self.interpreter.frames.push(Frame {
                        next,
                        code,
                        base,
                        result: a,
                        kind: FrameKind::Call,
                    });
                    handle_interrupts!();
                }
                Op::Return => {
                    let value = get!(a);
                    if value == Value::UNSET {
                        break Raised::unset();
                    }
                    let Some(frame) = self.interpreter.frames.pop() else {
                        // This cannot happen, because a frame is running.
                        return Ok(value);
                    };
                    let FrameKind::Call = frame.kind else {
                        return Ok(value);
                    };
                    let Some(caller) = self.interpreter.frames.last() else {
                        // This cannot happen, because a call needs a caller.
                        return Ok(value);
                    };
                    next = caller.next;
                    // SAFETY: The position is inside the stack by rule 3.
                    registers = unsafe { self.interpreter.stack.as_mut_ptr().add(caller.base) };
                    // The register belongs to the call that created the frame, so it is
                    // one of the caller.
                    set!(frame.result, value);
                }
                _ => break Raised::not_supported(&format!("the instruction {op:?}")),
            }
        };
        Err(self.unwind(raised, next))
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
        while let Some(frame) = self.interpreter.frames.pop() {
            let code = frame.code();
            places.push(TraceEntry {
                file: code.file.as_ref().to_owned(),
                // Only the innermost frame has an outdated position.
                line: code.line_before(next.take().unwrap_or(frame.next)),
                function: code.name.clone(),
            });
            // `try` belongs here: if this function has a handler for the
            // instruction that failed, keep the frame and continue the main loop at the handler.
            if frame.kind == FrameKind::Entry {
                break;
            }
        }
        // The error may come from another main loop, which has added its own places.
        error.traceback.splice(..0, places.into_iter().rev());
        raised
    }

    /// Evaluates an operator that has no fast path for these operands.
    #[cold]
    #[inline(never)]
    fn slow_binary(&mut self, op: Operator, left: Value, right: Value) -> Result<Value, Raised> {
        check_set(left)?;
        check_set(right)?;
        self.binary_in_registers(op, left, right)
    }

    /// Like [`Vm::slow_binary`], for `+=` and the others.
    #[cold]
    #[inline(never)]
    fn slow_in_place(&mut self, op: Operator, left: Value, right: Value) -> Result<Value, Raised> {
        check_set(left)?;
        check_set(right)?;
        self.in_place_in_registers(op, left, right)
    }

    /// Like [`Vm::slow_binary`]. `==` would give a result for unset registers.
    #[cold]
    #[inline(never)]
    fn slow_compare(&mut self, op: Comparison, left: Value, right: Value) -> Result<Value, Raised> {
        check_set(left)?;
        check_set(right)?;
        self.compare_in_registers(op, left, right)
    }

    #[cold]
    #[inline(never)]
    fn slow_unary(&mut self, op: UnaryOperator, value: Value) -> Result<Value, Raised> {
        self.unary_in_registers(op, value)
    }

    /// Calls the value in register `callee` with the `count` registers after it, if it
    /// is not a Python function.
    #[inline(never)]
    fn call_other_callee(&mut self, callee: u16, count: usize) -> Result<Value, Raised> {
        let base = self.interpreter.frames.last().map_or(0, |frame| frame.base);
        let position = base + usize::from(callee);
        for index in 1..=count {
            check_set(self.interpreter.register(position + index))?;
        }
        self.call_registers(position, count, Keywords::None)
    }

    /// Returns the built-in value of a global that is unset.
    #[inline(never)]
    fn built_in(&self, slot: usize) -> Result<Value, Raised> {
        let global = self.interpreter.built_ins.entry(slot);
        let name = match global {
            Some((_, value)) if value != Value::UNSET => return Ok(value),
            Some((name, _)) => self.symbol_name(name),
            None => "",
        };
        if is_missing_built_in(name) {
            // CPython would find it, so a `NameError` would be wrong.
            return Err(Raised::new(
                ErrorKind::NotImplementedError,
                format!("the built-in name '{name}' is not supported yet"),
            ));
        }
        Err(Raised::new(
            ErrorKind::NameError,
            format!("name '{name}' is not defined"),
        ))
    }

    #[cold]
    #[inline(never)]
    fn unbound_local(&self, local: u16) -> Raised {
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

fn check_set(value: Value) -> Result<(), Raised> {
    if value == Value::UNSET {
        return Err(Raised::unset());
    }
    Ok(())
}
