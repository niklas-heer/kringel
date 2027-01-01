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

/// The main loop.
///
/// It keeps few values alive, so that all of them stay in processor registers. The rules:
///
/// - An arm that ends with a value gives it to the shared code after the `match`, which
///   stores it in `r[a]`. All others end with `continue`.
/// - Everything that is rare or long is in a function that is not inlined.
/// - No arm formats text or takes the address of a local variable.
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
        let Some(frame) = self.interpreter.frames.last() else {
            return Ok(Value::NONE);
        };
        let mut next: *const Instruction = frame.next;
        // Every access to an attribute needs this, so it stays in a processor register.
        let mut sites: *const Site = frame.code().sites.as_ptr();
        // After every call to code that can run a program, the stack may have moved, and
        // this must be set again.
        // SAFETY: Checked `frames.last()` above.
        let mut registers = unsafe { self.current_registers() };

        // The current instruction. Arms decode the operands they use before advancing
        // `next`, so the loop keeps only one instruction pointer in a register.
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
                // SAFETY: By rule 1, a function ends with a jump or a return, so
                // `next.add(1)` points at most to the end of its instructions.
                next = unsafe { next.add(1) };
            };
        }

        // Reads a register that the current instruction uses.
        macro_rules! get {
            ($register:expr) => {{
                let register = usize::from($register);
                // SAFETY: The register belongs to the current frame by rule 1, and
                // rule 3 covers its memory.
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
        // What the current instruction remembers about its attribute.
        macro_rules! site {
            ($index:expr) => {{
                let index = usize::from($index);
                // SAFETY: The entry exists by rule 1. By rule 2 the code stays where it is,
                // and all that changes in an entry is in cells.
                unsafe { &*sites.add(index) }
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
                if self.interrupt().is_any_requested() && self.handle_interrupts(next) {
                    return Err(Raised::Stopped);
                }
            };
        }
        macro_rules! jump {
            () => {{
                let distance = operand!(value);
                // SAFETY: The target is an instruction of this function by rule 1.
                next = unsafe { next.offset(distance as isize + 1) };
                if distance < 0 {
                    handle_interrupts!();
                }
                continue;
            }};
        }
        // Ends an arm: with the result of the short way, or with the long one.
        macro_rules! or_slow {
            ($fast:expr, $slow:expr) => {{
                if let Some(value) = $fast {
                    let dst = operand!(a);
                    step!();
                    set!(dst, value);
                    continue;
                }
                $slow
            }};
        }
        macro_rules! arithmetic {
            ($small:path, $float:path) => {{
                let (left, right) = (get!(operand!(b)), get!(operand!(c)));
                if let Some(value) = $small(left, right) {
                    let dst = operand!(a);
                    step!();
                    set!(dst, value);
                    continue;
                }
                or_slow!(
                    $float(left, right),
                    self.slow_operator(operand!(op), left, right)
                )
            }};
        }
        macro_rules! comparison {
            ($small:path, $float:path) => {{
                let (left, right) = (get!(operand!(b)), get!(operand!(c)));
                if let Some(value) = small::compare(left, right, $small) {
                    let dst = operand!(a);
                    step!();
                    set!(dst, value);
                    continue;
                }
                or_slow!(
                    numbers::compare(left, right, $float),
                    self.slow_comparison(instruction!())
                )
            }};
        }
        macro_rules! truth {
            ($register:expr) => {
                match get!($register) {
                    Value::TRUE => true,
                    Value::FALSE | Value::NONE => false,
                    value => {
                        // A bare `bool` would travel through memory.
                        let truth = check!(self.slow_truth(value));
                        // SAFETY: An active frame is running in this loop.
                        registers = unsafe { self.current_registers() };
                        truth == Value::TRUE
                    }
                }
            };
        }
        // Handles what `Vm::begin_call` and the others like it return.
        macro_rules! begin {
            ($register:expr, $skip:expr, $call:expr) => {{
                // `$register` can read the instruction, so this comes before `next` changes.
                let dst = $register;
                // SAFETY: By rule 1, the instruction after this call stays inside the function.
                let after = unsafe { next.add($skip) };
                self.set_next(after);
                let result = check!($call);
                // SAFETY: An active frame is running in this loop.
                registers = unsafe { self.current_registers() };
                if result == Value::UNSET {
                    if let Some(frame) = self.interpreter.frames.last() {
                        next = frame.next;
                        sites = frame.code().sites.as_ptr();
                    }
                } else {
                    next = after;
                    set!(dst, result);
                }
                handle_interrupts!();
                continue;
            }};
        }

        let raised = loop {
            // SAFETY: `next` points to an instruction by rules 1 and 5.
            let op = unsafe { (*next).op };
            let result = match op {
                Op::LoadConst => {
                    let dst = operand!(a);
                    let index = operand!(value) as usize;
                    step!();
                    // SAFETY: The constant exists by rule 1.
                    set!(dst, unsafe {
                        *self.interpreter.constants.get_unchecked(index)
                    });
                    continue;
                }
                Op::LoadInt => {
                    let dst = operand!(a);
                    let value = operand!(value);
                    step!();
                    set!(dst, Value::from_i32(value));
                    continue;
                }
                Op::LoadSpecial => {
                    let dst = operand!(a);
                    let kind = operand!(value);
                    step!();
                    set!(
                        dst,
                        match kind {
                            0 => Value::NONE,
                            1 => Value::FALSE,
                            2 => Value::TRUE,
                            3 => Value::ELLIPSIS,
                            _ => Value::NOT_IMPLEMENTED,
                        }
                    );
                    continue;
                }
                Op::Move => {
                    let value = get!(operand!(b));
                    if value == Value::UNSET {
                        break Raised::unset();
                    }
                    let dst = operand!(a);
                    step!();
                    set!(dst, value);
                    continue;
                }
                Op::LoadGlobal => {
                    let slot = operand!(value) as usize;
                    // SAFETY: The global exists by rule 1. Reading through `globals` here
                    // avoids a cached pointer that could dangle when Step 4 loads new code.
                    let value = unsafe { *self.interpreter.globals.get_unchecked(slot) };
                    if value == Value::UNSET {
                        break self.missing_global(slot);
                    }
                    let dst = operand!(a);
                    step!();
                    set!(dst, value);
                    continue;
                }
                Op::StoreGlobal => {
                    let value = get!(operand!(a));
                    if value == Value::UNSET {
                        break Raised::unset();
                    }
                    let slot = operand!(value) as usize;
                    step!();
                    // SAFETY: As for `LoadGlobal`. `is_own` is as long as `globals`.
                    unsafe {
                        *self.interpreter.globals.get_unchecked_mut(slot) = value;
                        *self.interpreter.is_own.get_unchecked_mut(slot) = true;
                    }
                    continue;
                }
                Op::CheckLocal => {
                    let local = operand!(a);
                    if get!(local) == Value::UNSET {
                        break self.unbound_local(local);
                    }
                    step!();
                    continue;
                }
                Op::Add | Op::InPlaceAdd => arithmetic!(small::add, numbers::add),
                Op::Sub | Op::InPlaceSub => arithmetic!(small::sub, numbers::sub),
                Op::Mul | Op::InPlaceMul => arithmetic!(small::mul, numbers::mul),
                Op::TrueDiv | Op::InPlaceTrueDiv => {
                    let (left, right) = (get!(operand!(b)), get!(operand!(c)));
                    or_slow!(
                        numbers::true_div(left, right),
                        self.slow_operator(op, left, right)
                    )
                }
                Op::FloorDiv | Op::InPlaceFloorDiv => {
                    arithmetic!(small::floor_div, numbers::floor_div)
                }
                Op::Mod | Op::InPlaceMod => {
                    arithmetic!(small::modulo, numbers::modulo)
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
                | Op::InPlaceXor => self.slow_operator(op, get!(operand!(b)), get!(operand!(c))),
                Op::Eq => comparison!(i64::eq, f64::eq),
                Op::Ne => comparison!(i64::ne, f64::ne),
                Op::Lt => comparison!(i64::lt, f64::lt),
                Op::Le => comparison!(i64::le, f64::le),
                Op::Gt => comparison!(i64::gt, f64::gt),
                Op::Ge => comparison!(i64::ge, f64::ge),
                Op::Is => {
                    let is_same = get!(operand!(b)) == get!(operand!(c));
                    let dst = operand!(a);
                    step!();
                    set!(dst, Value::bool(is_same));
                    continue;
                }
                Op::IsNot => {
                    let is_same = get!(operand!(b)) == get!(operand!(c));
                    let dst = operand!(a);
                    step!();
                    set!(dst, Value::bool(!is_same));
                    continue;
                }
                Op::In | Op::NotIn => self.membership(instruction!()),
                Op::Neg => or_slow!(
                    small::negate(get!(operand!(b))),
                    self.slow_unary(instruction!())
                ),
                Op::Pos | Op::Invert => self.slow_unary(instruction!()),
                Op::Not => {
                    let truth = truth!(operand!(b));
                    let dst = operand!(a);
                    step!();
                    set!(dst, Value::bool(!truth));
                    continue;
                }
                Op::Jump => jump!(),
                Op::JumpIfFalse => {
                    if !truth!(operand!(a)) {
                        jump!();
                    }
                    step!();
                    continue;
                }
                Op::JumpIfTrue => {
                    if truth!(operand!(a)) {
                        jump!();
                    }
                    step!();
                    continue;
                }
                Op::JumpIfSet => {
                    if get!(operand!(a)) != Value::UNSET {
                        jump!();
                    }
                    step!();
                    continue;
                }
                Op::Call | Op::CallMethod => {
                    let (a, b, c) = (operand!(a), operand!(b), operand!(c));
                    let callee = get!(b);
                    let (mut first, mut count) = if op == Op::Call {
                        (usize::from(b) + 1, usize::from(c))
                    } else {
                        // A method takes its object as the first argument.
                        let is_method = usize::from(get!(usize::from(b) + 1) != Value::UNSET);
                        (usize::from(b) + 2 - is_method, usize::from(c) + is_method)
                    };
                    let mut new_object = Value::UNSET;
                    let code: *const Code = if let Some(code) = self.plain_code(callee, count) {
                        code
                    } else if let Some(native) = self.heap.get::<NativeFunction>(callee) {
                        let (function, mut kind) = (native.function, native.kind);
                        // Calls with fewer arguments, such as `len(x)`, skip both comparisons.
                        if count >= 2 {
                            if ptr::eq(function, &raw const list::APPEND)
                                && count == 2
                                && self.push_to_list(get!(first), get!(first + 1))
                            {
                                step!();
                                set!(a, Value::NONE);
                                continue;
                            }
                            if ptr::eq(function, &raw const dict::GET) && count <= 3 {
                                let default = if count == 3 {
                                    get!(first + 2)
                                } else {
                                    Value::NONE
                                };
                                let value =
                                    self.get_from_dict(get!(first), get!(first + 1), default);
                                if value != Value::UNSET {
                                    step!();
                                    set!(a, value);
                                    continue;
                                }
                                // It is the same, but now it need not be kept during the call.
                                kind = NativeKind::Method(TypeId::DICT);
                            }
                        }
                        // SAFETY: By rule 1, `first..first + count` are registers of the
                        // current frame, or one-past-the-end when `count == 0`.
                        let args_ptr = unsafe { registers.add(first) };
                        let has_unset = (0..count).any(|index| {
                            // SAFETY: `index < count`, so this is a register of the current frame.
                            unsafe { *args_ptr.add(index) == Value::UNSET }
                        });
                        let parameters = &function.parameters;
                        let named = parameters.positional.len();
                        let receiver_ok = match kind {
                            NativeKind::Method(id) => {
                                count > 0 && {
                                    // SAFETY: `count > 0` guarantees `*args_ptr` is a register.
                                    let actual = self.type_of(unsafe { *args_ptr });
                                    actual == id || id == TypeId::OBJECT
                                }
                            }
                            _ => true,
                        };
                        let fits = !has_unset
                            && receiver_ok
                            && count >= usize::from(parameters.required)
                            && (count <= named || parameters.rest);
                        let value = if fits {
                            // SAFETY: An active frame is running in this loop.
                            let base =
                                unsafe { self.interpreter.frames.last().unwrap_unchecked().base };
                            let args = Args::direct(base + first, count, named);
                            check!((function.code)(self, args))
                        } else {
                            check!(self.call_built_in(function, kind, first, count))
                        };
                        step!();
                        // SAFETY: An active frame is running in this loop.
                        registers = unsafe { self.current_registers() };
                        set!(a, value);
                        handle_interrupts!();
                        continue;
                    } else {
                        let (object, init_code) = self.new_instance(callee, first, count);
                        if init_code.is_null() {
                            if object != Value::UNSET {
                                step!();
                                set!(a, object);
                                continue;
                            }
                            begin!(a, 1, self.begin_local_call(callee, first, count, a))
                        }
                        // The object takes the place of the class, but only when nothing can
                        // fail any more.
                        new_object = object;
                        first -= 1;
                        // After `LoadMethod`, this register is unset instead of the class. The
                        // check for unset arguments below includes it.
                        // SAFETY: By rule 1, the class is in a register before the arguments.
                        unsafe { registers.add(first).write(callee) };
                        count += 1;
                        init_code
                    };
                    // Single entry path for plain Python calls, methods and `__init__`.
                    // SAFETY: The code lives as long as the engine by rule 2.
                    let code = unsafe { &*code };
                    // SAFETY: By rule 1, `first..first + count` are registers of the caller.
                    let arguments = unsafe { registers.add(first) };
                    // SAFETY: The arguments are registers as above.
                    if (0..count).any(|index| unsafe { *arguments.add(index) } == Value::UNSET) {
                        break Raised::unset();
                    }
                    if self.interpreter.frames.len() >= self.recursion_limit() {
                        break Raised::recursion_error();
                    }
                    // SAFETY: An active frame is running in this loop.
                    let current = unsafe { self.interpreter.frames.last_mut().unwrap_unchecked() };
                    // SAFETY: By rule 1, the instruction after this call stays inside the function.
                    current.next = unsafe { next.add(1) };
                    let base = current.base + first;
                    let end = base + usize::from(code.registers);
                    if end > self.interpreter.stack.len() {
                        self.interpreter.grow_stack(end);
                    }
                    // The stack may have moved.
                    // SAFETY: The registers of the new frame are inside the stack now, which
                    // rule 3 requires.
                    registers = unsafe { self.interpreter.stack.as_mut_ptr().add(base) };
                    for index in count..usize::from(code.registers) {
                        // A normal write becomes a call to `bzero`, which takes longer than
                        // setting the few registers that most functions have.
                        // SAFETY: As in `set`.
                        unsafe { registers.add(index).write_volatile(Value::UNSET) };
                    }
                    next = code.instructions.as_ptr();
                    sites = code.sites.as_ptr();
                    let kind = if new_object == Value::UNSET {
                        FrameKind::Call
                    } else {
                        // SAFETY: This is `self`, the first register of the new frame.
                        unsafe { registers.write(new_object) };
                        self.interpreter.new_objects.push(new_object);
                        FrameKind::Init
                    };
                    self.interpreter.frames.push(Frame {
                        next,
                        code,
                        base,
                        result: a,
                        kind,
                    });
                    handle_interrupts!();
                    continue;
                }
                Op::CallKeywords => {
                    let call = instruction!();
                    // SAFETY: `Op::KeywordNames` follows by rule 1, and it is not the last
                    // instruction, so `next.add(1)` is inside the function.
                    let names = unsafe { (*next.add(1)).value() } as usize;
                    begin!(call.a, 2, self.begin_keyword_call(call, names))
                }
                Op::CallSpread => begin!(operand!(a), 1, self.begin_spread(instruction!())),
                Op::Return => {
                    let value = get!(operand!(a));
                    if value == Value::UNSET {
                        break Raised::unset();
                    }
                    // SAFETY: An active frame (at least the `Entry` frame checked on entry to
                    // `execute`) is always on `frames`.
                    let frame = unsafe { self.interpreter.frames.pop().unwrap_unchecked() };
                    if frame.kind == FrameKind::Entry {
                        return Ok(value);
                    }
                    // SAFETY: A non-`Entry` frame was pushed by a call above an `Entry` frame,
                    // so its caller is still on `frames`.
                    let caller = unsafe { self.interpreter.frames.last().unwrap_unchecked() };
                    next = caller.next;
                    sites = caller.code().sites.as_ptr();
                    // SAFETY: The position is inside the stack by rule 3.
                    registers = unsafe { self.interpreter.stack.as_mut_ptr().add(caller.base) };
                    if frame.kind == FrameKind::Init {
                        let object = self.interpreter.new_objects.pop();
                        let object = object.unwrap_or(Value::NONE);
                        if value != Value::NONE {
                            // `caller.next` points after the call; step back so `unwind`
                            // reports the call instruction's line.
                            // SAFETY: `caller.next` was moved past a call instruction.
                            next = unsafe { next.sub(1) };
                            break self.wrong_init_result(value);
                        }
                        set!(frame.result, object);
                        continue;
                    }
                    // The register belongs to the call that created the frame, so it is
                    // one of the caller.
                    set!(frame.result, value);
                    continue;
                }
                Op::GetIter => self.get_iter(get!(operand!(b))),
                Op::ForIter => {
                    let iterator = get!(operand!(b));
                    let item = if let Some(item) = self.next_known(iterator) {
                        item
                    } else {
                        let item = check!(self.next_other(iterator));
                        // SAFETY: An active frame is running in this loop.
                        registers = unsafe { self.current_registers() };
                        if item == Value::UNSET {
                            // The next instruction leaves the loop.
                            step!();
                            continue;
                        }
                        item
                    };
                    let dst = operand!(a);
                    // SAFETY: A jump follows by rule 1, and it is not the last instruction.
                    next = unsafe { next.add(2) };
                    set!(dst, item);
                    continue;
                }
                Op::GetItem => {
                    let (object, key) = (get!(operand!(b)), get!(operand!(c)));
                    or_slow!(self.list_item(object, key), self.other_item(object, key))
                }
                Op::SetItem => {
                    let (object, key) = (get!(operand!(a)), get!(operand!(b)));
                    let value = get!(operand!(c));
                    if self.set_list_item(object, key, value) {
                        step!();
                        continue;
                    }
                    self.set_other_item(object, key, value)
                }
                Op::GetAttr => {
                    let object = get!(operand!(b));
                    let site = site!(operand!(c));
                    let value = self.cached_attribute(object, site);
                    if value != Value::UNSET {
                        let dst = operand!(a);
                        step!();
                        set!(dst, value);
                        continue;
                    }
                    self.load_attribute(object, site)
                }
                Op::SetAttr => {
                    let (object, value) = (get!(operand!(a)), get!(operand!(b)));
                    let site = site!(operand!(c));
                    if self.set_cached_attribute(object, value, site) {
                        step!();
                        continue;
                    }
                    self.store_attribute(object, value, site)
                }
                Op::LoadCell => {
                    let cell = self.heap.get::<CellObject>(get!(operand!(b)));
                    let value = cell.map_or(Value::UNSET, |cell| cell.value);
                    if value == Value::UNSET {
                        break self.no_cell_value(operand!(b));
                    }
                    let dst = operand!(a);
                    step!();
                    set!(dst, value);
                    continue;
                }
                Op::StoreCell => {
                    let value = get!(operand!(b));
                    match self.heap.get_mut::<CellObject>(get!(operand!(a))) {
                        Some(cell) if value != Value::UNSET => cell.value = value,
                        _ => break self.no_store(instruction!()),
                    }
                    step!();
                    continue;
                }
                Op::BuildList | Op::BuildTuple | Op::BuildSlice => self.build(instruction!()),
                Op::LoadMethod => {
                    let dst = operand!(a);
                    let object = get!(operand!(b));
                    let site = site!(operand!(c));
                    let function = self.cached_method(object, site);
                    if function != Value::UNSET {
                        step!();
                        set!(dst, function);
                        set!(dst + 1, object);
                        continue;
                    }
                    check!(self.load_method(object, site, dst));
                    step!();
                    // SAFETY: An active frame is running in this loop.
                    registers = unsafe { self.current_registers() };
                    continue;
                }
                Op::Unpack => {
                    check!(self.unpack(instruction!()));
                    step!();
                    // SAFETY: An active frame is running in this loop.
                    registers = unsafe { self.current_registers() };
                    continue;
                }
                Op::ListAppend => {
                    let (list, item) = (get!(operand!(a)), get!(operand!(b)));
                    check!(self.append_to_list(list, item));
                    step!();
                    continue;
                }
                // `Op::CallKeywords` has read it.
                Op::KeywordNames => {
                    step!();
                    continue;
                }
                // These are rare, or they do so much that the way to them does not matter.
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
                    check!(self.execute_other(instruction!()));
                    step!();
                    // SAFETY: An active frame is running in this loop.
                    registers = unsafe { self.current_registers() };
                    continue;
                }
            };
            let value = check!(result);
            // SAFETY: An active frame is running in this loop.
            registers = unsafe { self.current_registers() };
            let dst = operand!(a);
            step!();
            set!(dst, value);
        };
        // SAFETY: `next` points to the instruction that failed, so `next.add(1)` is at most
        // one past the end of its function by rule 1.
        Err(self.unwind(raised, unsafe { next.add(1) }))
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
                Operator::Add
            }
            Op::Sub | Op::InPlaceSub => Operator::Sub,
            Op::Mul | Op::InPlaceMul => Operator::Mul,
            Op::TrueDiv | Op::InPlaceTrueDiv => Operator::TrueDiv,
            Op::FloorDiv | Op::InPlaceFloorDiv => Operator::FloorDiv,
            Op::Mod | Op::InPlaceMod => Operator::Mod,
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
        let op = match instruction.op {
            Op::Eq => Comparison::Eq,
            Op::Ne => Comparison::Ne,
            Op::Lt => Comparison::Lt,
            Op::Le => Comparison::Le,
            Op::Gt => Comparison::Gt,
            Op::Ge => Comparison::Ge,
            _ => return Err(unknown_instruction()),
        };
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
