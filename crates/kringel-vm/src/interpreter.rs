//! Frames and the main loop.
//!
//! The registers of all frames sit in one growable stack. The registers of a
//! called function start at the first argument in the caller's registers, so a
//! call does not copy the arguments.
//!
//! The main loop does not check indexes. The safety comments rely on these rules:
//!
//! 1. Loading checks every instruction, and `Interpreter::link` makes its index
//!    refer to a table of the engine. So an operand that an instruction uses is
//!    a register of its function or an entry of a table, a jump stays inside the
//!    function, and a function ends with a jump or a return.
//! 2. The tables `codes`, `constants` and `globals` never get shorter, and no
//!    entry of `codes` is dropped before the engine. No program loads while
//!    another one runs, so the tables do not move either.
//! 3. The registers of every frame are inside `stack`, and all of `stack` is
//!    initialized. Only `Interpreter::grow_stack` moves the stack.
//! 4. The registers of every frame hold only values that a collection keeps. A
//!    collection happens only in `Interpreter::handle_interrupts`, when no other
//!    values are in use.
//! 5. The `next` pointer of a frame points to an instruction of its function. If
//!    the frame above it is not an entry frame, the instruction before `next` is
//!    the call that created that frame. A failed instruction can be the last one,
//!    so `Interpreter::unwind` removes its frame before anything can continue it.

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

use std::alloc::{Layout, handle_alloc_error};
use std::collections::BTreeMap;
use std::io::Write;
use std::iter;
use std::ptr;
use std::slice;
use std::sync::Arc;

use kringel_bytecode::{
    Constant, Instruction, LineEntry, Op, VerifiedProgram, is_missing_built_in,
};

use crate::builtins::{BUILT_INS, Context};
use crate::error::{ErrorKind, PythonError, Raised, RunError, TraceEntry};
use crate::heap::{Function, Heap, Interrupt, NativeFunction, NativeKind};
use crate::int::{negate, parse_int, small};
use crate::types::{BinaryOp, TypeTable, binary, is_true};
use crate::value::Value;

/// The stack starts with this many registers.
const FIRST_STACK_SIZE: usize = 1024;

/// A loaded function. Its instructions refer to the tables of the engine.
struct Code {
    name: String,
    file: Arc<str>,
    parameters: u16,
    registers: u16,
    locals: Vec<String>,
    instructions: Vec<Instruction>,
    lines: Vec<LineEntry>,
}

impl Code {
    /// The line of the instruction before `next`.
    fn line_before(&self, next: *const Instruction) -> u32 {
        let bytes = next.addr() - self.instructions.as_ptr().addr();
        let index = (bytes / size_of::<Instruction>()).saturating_sub(1);
        let entries = self.lines.partition_point(|entry| {
            usize::try_from(entry.start).is_ok_and(|start| start <= index)
        });
        entries
            .checked_sub(1)
            .and_then(|entry| self.lines.get(entry))
            .map_or(0, |entry| entry.line)
    }
}

/// The position of a function in [`Codes`].
///
/// Only `Op::MakeFunction` creates one, so by rule 1 the position exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodeId(u32);

#[cfg(test)]
impl CodeId {
    /// Nothing may call a function with this code.
    pub const fn for_tests() -> Self {
        Self(u32::MAX)
    }
}

/// The functions of all loaded programs.
///
#[allow(
    clippy::vec_box,
    reason = "frames point to a function, so it must not move when another program is loaded"
)]
pub struct Codes(Vec<Box<Code>>);

impl Codes {
    pub fn name(&self, id: CodeId) -> &str {
        self.get(id).map_or("", |code| &code.name)
    }

    fn get(&self, id: CodeId) -> Option<&Code> {
        self.0.get(id.0 as usize).map(Box::as_ref)
    }
}

/// A function that is running.
struct Frame {
    /// The next instruction. This is only up to date while the main loop is in
    /// another frame or not running.
    next: *const Instruction,
    code: *const Code,
    /// The position of the first register in the stack.
    base: usize,
    /// [`Interpreter::execute`] returns when this frame does.
    is_entry: bool,
}

// SAFETY: Both pointers refer to a `Code`, which is `Send` and `Sync`. Nothing
// changes it, and it moves to the other thread together with its engine.
unsafe impl Send for Frame {}

impl Frame {
    const fn code(&self) -> &Code {
        // SAFETY: By rule 2 the code lives as long as the engine, and frames do
        // not leave the engine.
        unsafe { &*self.code }
    }

    /// The position after the last register.
    fn end(&self) -> usize {
        self.base + usize::from(self.code().registers)
    }
}

struct PausedFrame {
    frame: Frame,
    registers: Vec<Value>,
}

/// Stands for a frame that [`Interpreter::save_frame`] took off the stack.
///
/// The engine keeps the frame itself, so a collection can find its values. That
/// ends with [`Interpreter::restore_frame`] or [`Interpreter::discard_frame`], not
/// when this is dropped.
#[derive(Debug)]
#[cfg_attr(not(test), expect(dead_code, reason = "generators will use this"))]
pub struct SavedFrame(usize);

struct GlobalName {
    name: String,
    /// The value while the global is unset, or [`Value::UNSET`].
    built_in: Value,
}

/// The settings of an engine.
pub struct Options {
    pub output: Box<dyn Write + Send>,
    pub recursion_limit: usize,
    pub collect_always: bool,
}

pub struct Interpreter {
    options: Options,
    interrupt: Arc<Interrupt>,
    heap: Heap,
    types: TypeTable,
    stack: Vec<Value>,
    /// The running functions. The innermost one is last.
    frames: Vec<Frame>,
    paused_frames: Vec<Option<PausedFrame>>,
    codes: Codes,
    /// The constants of all loaded programs.
    constants: Vec<Value>,
    globals: Vec<Value>,
    /// Belongs to `globals`, which has only what every access needs.
    global_names: Vec<GlobalName>,
    /// The position of each name in `globals`.
    global_slots: BTreeMap<String, usize>,
}

impl Interpreter {
    pub fn new(options: Options) -> Self {
        let interrupt = Arc::new(Interrupt::new());
        if options.collect_always {
            interrupt.request_collection();
        }
        let mut interpreter = Self {
            options,
            heap: Heap::new(Arc::clone(&interrupt)),
            interrupt,
            types: TypeTable::new(),
            stack: vec![Value::UNSET; FIRST_STACK_SIZE],
            frames: Vec::new(),
            paused_frames: Vec::new(),
            codes: Codes(Vec::new()),
            constants: Vec::new(),
            globals: Vec::new(),
            global_names: Vec::new(),
            global_slots: BTreeMap::new(),
        };
        for function in &BUILT_INS {
            let built_in = interpreter.heap.alloc(NativeFunction {
                function,
                kind: NativeKind::Function,
            });
            interpreter.add_global(function.name, Value::UNSET, built_in);
        }
        // The other objects above end the process in this case too.
        let main = interpreter.heap.alloc_str("__main__");
        let main = main.unwrap_or_else(|_| handle_alloc_error(Layout::new::<Value>()));
        interpreter.add_global("__name__", main, Value::UNSET);
        interpreter
    }

    pub fn interrupt(&self) -> Arc<Interrupt> {
        Arc::clone(&self.interrupt)
    }

    pub fn run(&mut self, program: &VerifiedProgram) -> Result<(), RunError> {
        // Frames are left over if the output panicked and the host continued.
        self.frames.clear();
        // The program may not contain a call or a loop, which check this too.
        if self.take_stop_request() {
            return Err(RunError::Stopped);
        }
        let started = self.start(program).map_err(|raised| {
            RunError::Python(PythonError {
                kind: raised.kind,
                message: raised.message,
                traceback: Vec::new(),
            })
        });
        let result = started.and_then(|()| self.execute());
        self.frames.clear();
        self.finish(result)
    }

    /// Ends a run: uses up a stop request, so that it cannot stop the next program.
    ///
    /// The main loop does not notice a request that comes after its last check. An
    /// exception wins over the request, because its details would be lost.
    fn finish(&self, result: Result<(), RunError>) -> Result<(), RunError> {
        let must_stop = self.take_stop_request();
        match result {
            Ok(()) if must_stop => Err(RunError::Stopped),
            other => other,
        }
    }

    fn take_stop_request(&self) -> bool {
        let requested = self.interrupt.is_stop_requested();
        if requested {
            self.interrupt.clear_stop();
        }
        requested
    }
}

/// Loading.
impl Interpreter {
    /// Loads a program and adds a frame for its module body.
    fn start(&mut self, program: &VerifiedProgram) -> Result<(), Raised> {
        let index = self.load(program)?;
        let code = self.codes.0.get(index).ok_or_else(too_many_programs)?;
        if self.frames.len() >= self.options.recursion_limit {
            return Err(recursion_error());
        }
        let frame = Frame {
            next: code.instructions.as_ptr(),
            code: ptr::from_ref::<Code>(code),
            base: 0,
            is_entry: true,
        };
        let registers = vec![Value::UNSET; code.registers.into()];
        self.push_entry_frame(frame, &registers);
        Ok(())
    }

    /// Adds the contents of a program to the tables and returns the position of its
    /// module body in `codes`.
    fn load(&mut self, program: &VerifiedProgram) -> Result<usize, Raised> {
        let program = program.program();
        let tables = Tables {
            first_constant: self.constants.len(),
            first_code: self.codes.0.len(),
            globals: program
                .globals
                .iter()
                .map(|name| self.global_slot(name))
                .collect(),
        };
        for constant in &program.constants {
            let value = match constant {
                Constant::None => Value::NONE,
                Constant::False => Value::FALSE,
                Constant::True => Value::TRUE,
                Constant::Str(text) => self.heap.alloc_str(text)?,
                Constant::Int(digits) => parse_int(&self.heap, digits),
                Constant::Ellipsis => return Err(unsupported("the constant '...'")),
                Constant::Bytes(_) => return Err(unsupported("a bytes constant")),
                Constant::Float(_) => return Err(unsupported("a float constant")),
                Constant::Tuple(_) => return Err(unsupported("a tuple constant")),
            };
            self.constants.push(value);
        }
        let file: Arc<str> = program.file_name.as_str().into();
        for function in &program.functions {
            // A call would ignore these.
            if function.keyword_only > 0 || function.has_rest || function.has_keywords {
                return Err(unsupported("a function with special parameters"));
            }
            if !function.free.is_empty() {
                return Err(unsupported("a function with free names"));
            }
            let instructions = function.instructions.iter();
            let code = Code {
                name: function.name.clone(),
                file: Arc::clone(&file),
                parameters: function.positional,
                registers: function.registers,
                locals: function.locals.clone(),
                instructions: instructions
                    .map(|&instruction| tables.link(instruction))
                    .collect::<Result<_, _>>()?,
                lines: function.lines.clone(),
            };
            self.codes.0.push(Box::new(code));
        }
        Ok(tables.first_code)
    }

    /// Returns the position of a name in `globals`.
    fn global_slot(&mut self, name: &str) -> usize {
        if let Some(&slot) = self.global_slots.get(name) {
            return slot;
        }
        self.add_global(name, Value::UNSET, Value::UNSET)
    }

    fn add_global(&mut self, name: &str, value: Value, built_in: Value) -> usize {
        let slot = self.globals.len();
        self.globals.push(value);
        self.global_names.push(GlobalName {
            name: name.to_owned(),
            built_in,
        });
        self.global_slots.insert(name.to_owned(), slot);
        slot
    }
}

/// Where the contents of one program are in the tables of the engine.
struct Tables {
    first_constant: usize,
    first_code: usize,
    globals: Vec<usize>,
}

impl Tables {
    /// Changes an index into a table of the program to one of the engine.
    #[allow(
        clippy::too_many_lines,
        reason = "one list shows that every instruction has been considered"
    )]
    fn link(&self, instruction: Instruction) -> Result<Instruction, Raised> {
        let Instruction { op, a, .. } = instruction;
        let index = || usize::try_from(instruction.value()).ok();
        // Do not add a `_` arm. An index that stays unchanged here leads to
        // invalid memory access.
        let index = match op {
            Op::LoadConst | Op::KeywordNames => index().map(|index| self.first_constant + index),
            Op::MakeFunction => index().map(|index| self.first_code + index),
            Op::LoadGlobal | Op::StoreGlobal | Op::DeleteGlobal => {
                index().and_then(|index| self.globals.get(index)).copied()
            }
            Op::LoadInt
            | Op::LoadSpecial
            | Op::Move
            | Op::CheckLocal
            | Op::Add
            | Op::Sub
            | Op::Mul
            | Op::FloorDiv
            | Op::Mod
            | Op::Pow
            | Op::Eq
            | Op::Ne
            | Op::Lt
            | Op::Le
            | Op::Gt
            | Op::Ge
            | Op::Neg
            | Op::Not
            | Op::Jump
            | Op::JumpIfFalse
            | Op::JumpIfTrue
            | Op::Call
            | Op::Return
            | Op::DeleteLocal
            | Op::MakeCell
            | Op::LoadCell
            | Op::StoreCell
            | Op::DeleteCell
            | Op::TrueDiv
            | Op::MatMul
            | Op::LShift
            | Op::RShift
            | Op::And
            | Op::Or
            | Op::Xor
            | Op::InPlaceAdd
            | Op::InPlaceSub
            | Op::InPlaceMul
            | Op::InPlaceFloorDiv
            | Op::InPlaceMod
            | Op::InPlacePow
            | Op::InPlaceTrueDiv
            | Op::InPlaceMatMul
            | Op::InPlaceLShift
            | Op::InPlaceRShift
            | Op::InPlaceAnd
            | Op::InPlaceOr
            | Op::InPlaceXor
            | Op::Is
            | Op::IsNot
            | Op::In
            | Op::NotIn
            | Op::Pos
            | Op::Invert
            | Op::GetIter
            | Op::ForIter
            | Op::Unpack
            | Op::UnpackRest
            | Op::BuildList
            | Op::BuildTuple
            | Op::BuildSet
            | Op::BuildString
            | Op::BuildDict
            | Op::ListAppend
            | Op::SetAdd
            | Op::DictSet
            | Op::ListExtend
            | Op::SetUpdate
            | Op::DictUpdate
            | Op::KeywordsUpdate
            | Op::ListToTuple
            | Op::FormatValue
            | Op::BuildSlice
            | Op::GetItem
            | Op::SetItem
            | Op::DeleteItem
            | Op::GetAttr
            | Op::SetAttr
            | Op::LoadMethod
            | Op::CallMethod
            | Op::CallKeywords
            | Op::CallSpread
            | Op::SetDefaults
            | Op::SetKeywordDefaults
            | Op::SetAnnotations
            | Op::SetClosure
            | Op::MakeClass
            | Op::JumpIfSet
            | Op::RaiseAssertion => return Ok(instruction),
            // The engine has no table for these names yet. The main loop rejects
            // the instructions, so nothing uses the index.
            Op::DeleteAttr | Op::LoadNamespace | Op::StoreNamespace | Op::DeleteNamespace => {
                return Ok(instruction);
            }
        };
        index
            .and_then(|index| i32::try_from(index).ok())
            .map(|index| Instruction::wide(op, a, index))
            .ok_or_else(too_many_programs)
    }
}

/// Frames.
impl Interpreter {
    /// The position after the registers of all frames.
    ///
    /// An inner frame can end before an outer one.
    fn stack_end(&self) -> usize {
        self.frames.iter().map(Frame::end).max().unwrap_or(0)
    }

    /// Puts a frame above all others, with these registers.
    fn push_entry_frame(&mut self, mut frame: Frame, registers: &[Value]) {
        frame.base = self.stack_end();
        frame.is_entry = true;
        let end = frame.end();
        if end > self.stack.len() {
            self.grow_stack(end);
        }
        let targets = self.stack.iter_mut().skip(frame.base);
        for (target, &value) in targets.zip(registers) {
            *target = value;
        }
        self.frames.push(frame);
    }

    /// Makes room for at least `size` registers. This moves the stack.
    #[cold]
    #[inline(never)]
    fn grow_stack(&mut self, size: usize) {
        let size = size.max(self.stack.len().saturating_mul(2));
        self.stack.resize(size, Value::UNSET);
    }

    /// Takes the innermost frame off the stack, so that it can continue later.
    ///
    /// Returns `None` if there is no frame. Call this only while the main loop is
    /// not running.
    #[cfg_attr(not(test), expect(dead_code, reason = "generators will use this"))]
    pub fn save_frame(&mut self) -> Option<SavedFrame> {
        let frame = self.frames.pop()?;
        let registers = self.stack.get(frame.base..frame.end())?.to_vec();
        let paused = Some(PausedFrame { frame, registers });
        let free = self.paused_frames.iter().position(Option::is_none);
        let index = free.unwrap_or(self.paused_frames.len());
        match self.paused_frames.get_mut(index) {
            Some(place) => *place = paused,
            None => self.paused_frames.push(paused),
        }
        Some(SavedFrame(index))
    }

    /// Puts a saved frame above all others. [`Interpreter::execute`] continues it
    /// and returns when it does.
    ///
    /// Use a saved frame only with its own engine. Returns `false` if this engine
    /// has no such frame.
    #[cfg_attr(not(test), expect(dead_code, reason = "generators will use this"))]
    #[allow(
        clippy::needless_pass_by_value,
        reason = "a saved frame can continue only once"
    )]
    #[must_use]
    pub fn restore_frame(&mut self, saved: SavedFrame) -> bool {
        let SavedFrame(index) = saved;
        let paused = self.paused_frames.get_mut(index).and_then(Option::take);
        let Some(PausedFrame { frame, registers }) = paused else {
            return false;
        };
        self.push_entry_frame(frame, &registers);
        true
    }

    /// Drops a saved frame that will not continue, so that its values can be freed.
    ///
    /// Use a saved frame only with its own engine. Returns `false` if this engine
    /// has no such frame.
    #[cfg_attr(not(test), expect(dead_code, reason = "generators will use this"))]
    #[allow(
        clippy::needless_pass_by_value,
        reason = "a discarded frame cannot continue"
    )]
    pub fn discard_frame(&mut self, saved: SavedFrame) -> bool {
        let SavedFrame(index) = saved;
        let paused = self.paused_frames.get_mut(index).and_then(Option::take);
        paused.is_some()
    }

    fn collect(&mut self) {
        // The registers after this position are garbage, and some of them hold
        // values that an earlier collection has freed.
        let end = self.stack_end();
        let paused = self.paused_frames.iter().flatten();
        let roots = iter::empty()
            .chain(self.stack.iter().take(end))
            .chain(paused.flat_map(|paused| &paused.registers))
            .chain(&self.constants)
            .chain(&self.globals)
            .chain(self.global_names.iter().map(|global| &global.built_in))
            .copied();
        // SAFETY: The roots are alive. This holds for registers by rule 4, and
        // the other places are roots of every collection. By rule 4 nothing else
        // is used afterwards. A new frame sets its registers before it uses them.
        unsafe { self.heap.collect(roots) };
    }

    /// Handles all requests, and returns whether the program must stop.
    #[cold]
    #[inline(never)]
    fn handle_interrupts(&mut self, next: *const Instruction) -> bool {
        self.set_next(next);
        if self.interrupt.is_collection_requested() {
            self.collect();
            if self.options.collect_always {
                self.interrupt.request_collection();
            }
        }
        self.take_stop_request()
    }

    fn set_next(&mut self, next: *const Instruction) {
        if let Some(frame) = self.frames.last_mut() {
            frame.next = next;
        }
    }
}

/// The main loop.
impl Interpreter {
    /// Runs until the innermost entry frame returns.
    ///
    /// After [`RunError::Stopped`], all frames stay and another call continues the
    /// program. After [`RunError::Python`], the frames from the entry frame on are
    /// gone, and the traceback describes them. The frames below stay.
    #[allow(
        clippy::too_many_lines,
        reason = "one function lets the compiler keep the state of the loop in processor registers"
    )]
    // Inside another function, the loop would share the processor registers with
    // the code around it. That makes calls slower.
    #[inline(never)]
    pub fn execute(&mut self) -> Result<(), RunError> {
        let interrupt = Arc::clone(&self.interrupt);
        let globals = self.globals.as_mut_ptr();
        let Some(frame) = self.frames.last() else {
            return Ok(());
        };
        let mut next = frame.next;
        // SAFETY: The position is inside the stack by rule 3.
        let mut registers = unsafe { self.stack.as_mut_ptr().add(frame.base) };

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
                    return Err(RunError::Stopped);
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
        macro_rules! operator {
            ($instruction:expr, $op:ident, $fast:expr) => {{
                let left = get!($instruction.b);
                let right = get!($instruction.c);
                let result = match $fast(left, right) {
                    Some(result) => result,
                    None => check!(self.binary(BinaryOp::$op, left, right)),
                };
                set!($instruction.a, result);
            }};
        }
        macro_rules! comparison {
            ($instruction:expr, $op:ident, $test:path) => {
                operator!($instruction, $op, |left, right| small::compare(
                    left, right, $test
                ))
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
                    set!(a, unsafe { *self.constants.get_unchecked(index) });
                }
                Op::LoadInt => set!(a, Value::from_i32(instruction.value())),
                Op::LoadSpecial => set!(
                    a,
                    match instruction.value() {
                        0 => Value::NONE,
                        1 => Value::FALSE,
                        2 => Value::TRUE,
                        _ => break unsupported("this special value"),
                    }
                ),
                Op::Move => {
                    let value = get!(b);
                    if value == Value::UNSET {
                        break unset_error();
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
                        break unset_error();
                    }
                    // SAFETY: As for `LoadGlobal`.
                    unsafe { *globals.add(instruction.value() as usize) = value };
                }
                Op::CheckLocal => {
                    if get!(a) == Value::UNSET {
                        break self.unbound_local(a);
                    }
                }
                Op::Add => operator!(instruction, Add, small::add),
                Op::Sub => operator!(instruction, Sub, small::sub),
                Op::Mul => operator!(instruction, Mul, small::mul),
                Op::FloorDiv => operator!(instruction, FloorDiv, small::floor_div),
                Op::Mod => operator!(instruction, Mod, small::modulo),
                Op::Pow => operator!(instruction, Pow, small::pow),
                Op::Eq => comparison!(instruction, Eq, i64::eq),
                Op::Ne => comparison!(instruction, Ne, i64::ne),
                Op::Lt => comparison!(instruction, Lt, i64::lt),
                Op::Le => comparison!(instruction, Le, i64::le),
                Op::Gt => comparison!(instruction, Gt, i64::gt),
                Op::Ge => comparison!(instruction, Ge, i64::ge),
                Op::Neg => {
                    let value = get!(b);
                    let result = match small::negate(value) {
                        Some(result) => result,
                        None => check!(negate(&self.types, &self.heap, value)),
                    };
                    set!(a, result);
                }
                Op::Not => {
                    let truth = check!(self.truth(get!(b)));
                    set!(a, Value::bool(!truth));
                }
                Op::Jump => jump!(instruction),
                Op::JumpIfFalse => {
                    if !check!(self.truth(get!(a))) {
                        jump!(instruction);
                    }
                }
                Op::JumpIfTrue => {
                    if check!(self.truth(get!(a))) {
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
                    // SAFETY: By rule 1 the last argument is a register, or the
                    // callee if there are no arguments. So this points at most to
                    // the end of the registers.
                    let arguments = unsafe { registers.add(usize::from(b) + 1) };
                    let Some(function) = self.heap.get::<Function>(target) else {
                        // SAFETY: The arguments are registers as above, and nothing
                        // changes registers during the call.
                        let arguments = unsafe { slice::from_raw_parts(arguments, count) };
                        let result = check!(self.call_built_in(target, arguments));
                        set!(a, result);
                        handle_interrupts!();
                        continue;
                    };
                    let index = function.code.0 as usize;
                    // SAFETY: The code exists by rule 1, see `CodeId`.
                    let code: *const Code =
                        &raw const **unsafe { self.codes.0.get_unchecked(index) };
                    // SAFETY: The code lives as long as the engine by rule 2.
                    let code = unsafe { &*code };
                    if code.parameters != c {
                        break wrong_argument_count(code, count);
                    }
                    // SAFETY: The arguments are registers as above.
                    if (0..count).any(|index| unsafe { *arguments.add(index) } == Value::UNSET) {
                        break unset_error();
                    }
                    if self.frames.len() >= self.options.recursion_limit {
                        break recursion_error();
                    }
                    let Some(caller) = self.frames.last_mut() else {
                        // This cannot happen, because a frame is running.
                        return Ok(());
                    };
                    caller.next = next;
                    let base = caller.base + usize::from(b) + 1;
                    let end = base + usize::from(code.registers);
                    if end > self.stack.len() {
                        self.grow_stack(end);
                    }
                    // The stack may have moved.
                    // SAFETY: The registers of the new frame are inside the stack
                    // now, which rule 3 requires.
                    registers = unsafe { self.stack.as_mut_ptr().add(base) };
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
                    self.frames.push(Frame {
                        next,
                        code,
                        base,
                        is_entry: false,
                    });
                    handle_interrupts!();
                }
                Op::Return => {
                    let value = get!(a);
                    if value == Value::UNSET {
                        break unset_error();
                    }
                    let is_entry = self.frames.pop().is_none_or(|frame| frame.is_entry);
                    let Some(caller) = self.frames.last().filter(|_| !is_entry) else {
                        return Ok(());
                    };
                    next = caller.next;
                    // SAFETY: The position is inside the stack by rule 3.
                    registers = unsafe { self.stack.as_mut_ptr().add(caller.base) };
                    // SAFETY: By rule 5 this is the call that created the frame.
                    let call = unsafe { *next.sub(1) };
                    set!(call.a, value);
                }
                _ => break unsupported_instruction(op),
            }
        };
        Err(RunError::Python(self.unwind(raised, next)))
    }

    /// Removes the frames that an exception ends, up to the innermost entry frame.
    ///
    /// `next` is the position after the instruction that failed.
    #[cold]
    #[inline(never)]
    fn unwind(&mut self, raised: Raised, next: *const Instruction) -> PythonError {
        let mut next = Some(next);
        let mut traceback = Vec::new();
        while let Some(frame) = self.frames.pop() {
            let code = frame.code();
            traceback.push(TraceEntry {
                file: code.file.as_ref().to_owned(),
                // Only the innermost frame has an outdated position.
                line: code.line_before(next.take().unwrap_or(frame.next)),
                function: code.name.clone(),
            });
            // `try` belongs here: if this function has a handler for the
            // instruction that failed, keep the frame and continue the main loop at the handler.
            if frame.is_entry {
                break;
            }
        }
        traceback.reverse();
        PythonError {
            kind: raised.kind,
            message: raised.message,
            traceback,
        }
    }

    /// Whether `value` counts as true in a condition.
    #[inline]
    fn truth(&self, value: Value) -> Result<bool, Raised> {
        match value {
            Value::TRUE => Ok(true),
            Value::FALSE => Ok(false),
            _ => self.truth_of_other(value),
        }
    }

    #[inline(never)]
    fn truth_of_other(&self, value: Value) -> Result<bool, Raised> {
        if value == Value::UNSET {
            return Err(unset_error());
        }
        Ok(is_true(&self.heap, value))
    }

    /// Evaluates an operator that has no fast path for these operands.
    #[cold]
    #[inline(never)]
    fn binary(&mut self, op: BinaryOp, left: Value, right: Value) -> Result<Value, Raised> {
        // `==` would give a result for unset registers.
        if left == Value::UNSET || right == Value::UNSET {
            return Err(unset_error());
        }
        binary(&self.types, &mut self.heap, op, left, right)
    }

    /// Returns the built-in value of a global that is unset.
    #[cold]
    #[inline(never)]
    fn built_in(&self, slot: usize) -> Result<Value, Raised> {
        let global = self.global_names.get(slot);
        if let Some(global) = global
            && global.built_in != Value::UNSET
        {
            return Ok(global.built_in);
        }
        let name = global.map_or("", |global| &global.name);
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

    #[inline(never)]
    fn call_built_in(&mut self, callee: Value, arguments: &[Value]) -> Result<Value, Raised> {
        let Some(function) = self.heap.get::<NativeFunction>(callee) else {
            let name = &self.types.get(self.heap.type_of(callee)).name;
            return Err(Raised::new(
                ErrorKind::TypeError,
                format!("'{name}' object is not callable"),
            ));
        };
        let mut context = Context {
            heap: &self.heap,
            codes: &self.codes,
            output: &mut *self.options.output,
        };
        (function.function.code)(&mut context, arguments)
    }

    #[cold]
    #[inline(never)]
    fn unbound_local(&self, local: u16) -> Raised {
        let code = self.frames.last().map(Frame::code);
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

#[cold]
#[inline(never)]
fn wrong_argument_count(code: &Code, given: usize) -> Raised {
    let name = &code.name;
    let parameters = usize::from(code.parameters);
    let message = if given > parameters {
        let plural = if parameters == 1 { "" } else { "s" };
        let verb = if given == 1 { "was" } else { "were" };
        format!("{name}() takes {parameters} positional argument{plural} but {given} {verb} given")
    } else {
        let missing: Vec<String> = code
            .locals
            .iter()
            .take(parameters)
            .skip(given)
            .map(|local| format!("'{local}'"))
            .collect();
        let plural = if missing.len() == 1 { "" } else { "s" };
        format!(
            "{name}() missing {} required positional argument{plural}: {}",
            missing.len(),
            join_names(&missing)
        )
    };
    Raised::new(ErrorKind::TypeError, message)
}

/// Writes a list like `'a'`, `'a' and 'b'` or `'a', 'b', and 'c'`.
fn join_names(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [name] => name.clone(),
        [first, second] => format!("{first} and {second}"),
        [first @ .., last] => format!("{}, and {last}", first.join(", ")),
    }
}

#[cold]
#[inline(never)]
fn recursion_error() -> Raised {
    Raised::new(
        ErrorKind::RecursionError,
        "maximum recursion depth exceeded",
    )
}

/// The compiler never creates a program that leads to this error.
#[cold]
#[inline(never)]
pub fn unset_error() -> Raised {
    Raised::new(
        ErrorKind::TypeError,
        "a value of type 'unset' cannot be used",
    )
}

/// Creates the error for a part of the file format that the engine cannot run yet.
#[cold]
#[inline(never)]
fn unsupported(feature: &str) -> Raised {
    Raised::new(
        ErrorKind::NotImplementedError,
        format!("{feature} is not supported yet"),
    )
}

#[cold]
#[inline(never)]
fn unsupported_instruction(op: Op) -> Raised {
    unsupported(&format!("the instruction {op:?}"))
}

/// The instructions can only address about two billion entries in each table.
fn too_many_programs() -> Raised {
    Raised::new(
        ErrorKind::NotImplementedError,
        "the engine has loaded too many programs",
    )
}

#[cfg(test)]
#[path = "../tests/programs/mod.rs"]
mod programs;

#[cfg(test)]
mod tests {
    use super::programs::{Output, abc, fib, function, module, program, wide};
    use super::*;

    /// 2^60 is too large for a small integer, so it lives on the heap.
    const BIG: &str = "1000000000000000";

    fn interpreter(collect_always: bool) -> (Interpreter, Output) {
        let output = Output::default();
        let interpreter = Interpreter::new(Options {
            output: Box::new(output.clone()),
            recursion_limit: 1000,
            collect_always,
        });
        (interpreter, output)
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
        format!("{}\n", (1_i128 << 60) * i128::from(rounds))
    }

    #[test]
    fn collection_does_not_change_results() {
        let rounds = if cfg!(miri) { 60 } else { 1000 };
        let (mut interpreter, output) = interpreter(true);
        interpreter.start(&big_loop(rounds)).unwrap();
        let mut live_after_first_round = None;
        for round in 1..=rounds {
            interpreter.interrupt.request_stop();
            assert_eq!(interpreter.execute(), Err(RunError::Stopped));
            // Each round creates one object and makes another one garbage.
            let live = interpreter.heap.live_objects();
            let expected = *live_after_first_round.get_or_insert(live);
            assert_eq!(live, expected, "after round {round}");
            assert!(live < 50, "{live} objects are alive");
        }
        assert_eq!(interpreter.execute(), Ok(()));
        assert_eq!(output.take(), big_loop_output(rounds));
        assert_eq!(interpreter.run(&fib(5)), Ok(()));
        assert_eq!(output.take(), "5\n");
    }

    #[test]
    #[cfg_attr(miri, ignore = "this needs many objects")]
    fn a_full_heap_is_collected() {
        let (mut interpreter, output) = interpreter(false);
        assert_eq!(interpreter.run(&big_loop(100_000)), Ok(()));
        assert_eq!(output.take(), big_loop_output(100_000));
        let live = interpreter.heap.live_objects();
        assert!(live < 50_000, "{live} objects are alive");
    }

    #[test]
    fn a_frame_can_be_saved_and_resumed() {
        // The total is on the heap, so a collection must find it in the saved frame.
        let (mut interpreter, output) = interpreter(true);
        let rounds = 20;
        interpreter.start(&big_loop(rounds)).unwrap();
        interpreter.interrupt.request_stop();
        assert_eq!(interpreter.execute(), Err(RunError::Stopped));
        assert_eq!(interpreter.frames.len(), 1);
        let saved = interpreter.save_frame().unwrap();
        assert!(interpreter.frames.is_empty());
        assert_eq!(interpreter.run(&fib(5)), Ok(()));
        assert_eq!(output.take(), "5\n");

        assert!(interpreter.restore_frame(saved));
        assert_eq!(interpreter.execute(), Ok(()));
        assert_eq!(output.take(), big_loop_output(rounds));
        assert!(interpreter.frames.is_empty());
        assert!(interpreter.save_frame().is_none());
    }

    #[test]
    fn several_frames_can_be_saved() {
        let (mut interpreter, output) = interpreter(true);
        let mut saved = Vec::new();
        for rounds in [3, 4, 5] {
            interpreter.start(&big_loop(rounds)).unwrap();
            interpreter.interrupt.request_stop();
            assert_eq!(interpreter.execute(), Err(RunError::Stopped));
            saved.push(interpreter.save_frame().unwrap());
        }
        for rounds in [3, 4, 5] {
            assert!(interpreter.restore_frame(saved.remove(0)));
            assert_eq!(interpreter.execute(), Ok(()));
            assert_eq!(output.take(), big_loop_output(rounds));
        }
        // Later frames use the free places again.
        assert_eq!(interpreter.paused_frames.len(), 3);
        interpreter.start(&big_loop(1)).unwrap();
        interpreter.save_frame().unwrap();
        assert_eq!(interpreter.paused_frames.len(), 3);
    }

    #[test]
    fn a_frame_can_continue_at_another_place_in_the_stack() {
        let (mut interpreter, output) = interpreter(true);
        let stop_in_loop = |interpreter: &mut Interpreter, rounds| {
            interpreter.start(&big_loop(rounds)).unwrap();
            interpreter.interrupt.request_stop();
            assert!(interpreter.execute().is_err());
        };
        stop_in_loop(&mut interpreter, 4);
        assert_eq!(interpreter.frames[0].base, 0);
        let saved = interpreter.save_frame().unwrap();

        stop_in_loop(&mut interpreter, 5);
        assert!(interpreter.restore_frame(saved));
        assert_eq!(interpreter.frames[1].base, 3);
        assert_eq!(interpreter.execute(), Ok(()));
        assert_eq!(output.take(), big_loop_output(4));
        // The frame below still has its own registers.
        assert_eq!(interpreter.execute(), Ok(()));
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
        let (mut interpreter, output) = interpreter(true);
        interpreter
            .start(&program(&["print"], vec![], functions))
            .unwrap();
        interpreter.interrupt.request_stop();
        assert_eq!(interpreter.execute(), Err(RunError::Stopped));
        assert_eq!(interpreter.frames.len(), 2);

        let saved = interpreter.save_frame().unwrap();
        assert!(interpreter.restore_frame(saved));
        assert_eq!(interpreter.execute(), Ok(()));
        assert_eq!(output.take(), "7\n");
        assert_eq!(interpreter.frames.len(), 1);
        assert_eq!(interpreter.execute(), Ok(()));
        assert_eq!(output.take(), "");
        assert!(interpreter.frames.is_empty());
    }

    /// The last instruction fails, so no instruction follows that could run.
    #[test]
    fn a_failed_frame_cannot_continue() {
        let main = module(1, vec![abc(Op::Return, 0, 0, 0)]);
        let (mut interpreter, _) = interpreter(false);
        interpreter
            .start(&program(&[], vec![], vec![main]))
            .unwrap();
        assert!(interpreter.execute().is_err());
        assert_eq!(interpreter.execute(), Ok(()));
        assert!(interpreter.save_frame().is_none());
    }

    #[test]
    fn an_error_removes_only_the_frames_from_the_entry_frame_on() {
        let (mut interpreter, output) = interpreter(true);
        interpreter.start(&big_loop(3)).unwrap();
        interpreter.interrupt.request_stop();
        assert!(interpreter.execute().is_err());

        let main = vec![
            wide(Op::MakeFunction, 0, 1),
            abc(Op::Call, 0, 0, 0),
            abc(Op::Return, 0, 0, 0),
        ];
        let fail = vec![abc(Op::Return, 0, 0, 0)];
        let functions = vec![module(1, main), function("f", 0, &[], 1, fail)];
        interpreter.start(&program(&[], vec![], functions)).unwrap();
        let result = interpreter.execute();
        let Err(RunError::Python(error)) = result else {
            panic!("unexpected {result:?}");
        };
        let functions: Vec<_> = error
            .traceback
            .iter()
            .map(|entry| &entry.function)
            .collect();
        assert_eq!(functions, ["<module>", "f"]);
        assert_eq!(interpreter.frames.len(), 1);

        assert_eq!(interpreter.execute(), Ok(()));
        assert_eq!(output.take(), big_loop_output(3));
    }

    /// This is what happens when a request comes during a long operation at the
    /// end of the program.
    #[test]
    fn a_stop_request_after_the_last_check_counts_for_the_same_program() {
        let (mut interpreter, output) = interpreter(false);
        interpreter.start(&fib(5)).unwrap();
        let result = interpreter.execute();
        assert_eq!(result, Ok(()));
        interpreter.interrupt.request_stop();
        assert_eq!(interpreter.finish(result), Err(RunError::Stopped));
        assert_eq!(output.take(), "5\n");

        assert_eq!(interpreter.run(&fib(5)), Ok(()));
        assert_eq!(output.take(), "5\n");
    }

    #[test]
    fn a_discarded_frame_keeps_nothing_alive() {
        let (mut interpreter, _) = interpreter(false);
        interpreter.start(&big_loop(5)).unwrap();
        interpreter.interrupt.request_stop();
        assert_eq!(interpreter.execute(), Err(RunError::Stopped));
        let saved = interpreter.save_frame().unwrap();
        interpreter.collect();
        let live = interpreter.heap.live_objects();
        assert!(interpreter.discard_frame(saved));
        interpreter.collect();
        // Only the frame held the total.
        assert_eq!(interpreter.heap.live_objects(), live - 1);
    }

    #[test]
    fn a_saved_frame_of_another_engine_is_rejected() {
        let (mut first, _) = interpreter(false);
        let (mut second, _) = interpreter(false);
        first.start(&big_loop(1)).unwrap();
        let saved = first.save_frame().unwrap();
        assert!(!second.restore_frame(saved));
        first.start(&big_loop(1)).unwrap();
        let saved = first.save_frame().unwrap();
        assert!(!second.discard_frame(saved));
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
        let (mut interpreter, output) = interpreter(true);
        let program = program(&["print"], constants, functions);
        assert_eq!(interpreter.run(&program), Ok(()));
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
        let (mut interpreter, _) = interpreter(true);
        let result = interpreter.run(&program(&["print"], constants, functions));
        let Err(RunError::Python(error)) = result else {
            panic!("unexpected {result:?}");
        };
        assert_eq!(error.kind, ErrorKind::UnboundLocalError);
        assert!(error.message.contains("'z'"));
    }

    #[test]
    fn collect_always_does_not_wait_for_a_full_heap() {
        let (mut interpreter, _) = interpreter(true);
        assert_eq!(interpreter.run(&big_loop(2)), Ok(()));
        assert!(interpreter.interrupt.is_collection_requested());
    }
}
