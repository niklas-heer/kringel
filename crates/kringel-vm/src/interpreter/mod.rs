//! Loaded programs, frames and the main loop.
//!
//! The registers of all frames sit in one growable stack. The registers of a
//! called function start at the first argument in the caller's registers, so a
//! call does not copy the arguments.
//!
//! The main loop does not check indexes. The safety comments rely on these rules:
//!
//! 1. Loading checks every instruction, and `load.rs` makes its index refer to a table
//!    of the engine. So an operand that an instruction uses is a register of its
//!    function or an entry of a table, a jump stays inside the function, and a function
//!    ends with a jump or a return.
//! 2. Published entries of `codes`, `constants` and `globals` live until engine drop.
//!    A failed link can only discard an unpublished tail. No frame or linked program
//!    can refer to it. `is_own` is as long as `globals`. `codes` keeps each
//!    function in a `Box`, so pointers into `instructions` and `sites` stay valid even when
//!    another program is loaded. `globals` is read through the engine where used rather than
//!    cached across calls, so loading another program while one runs cannot dangle it.
//!    Each link roots its defining module or globals dictionary for as
//!    long as its code can run, including through suspended frames.
//! 3. The registers of every frame are inside `stack`, and all of `stack` is
//!    initialized. With active frames, only [`Interpreter::grow_stack`] moves the stack.
//!    The main loop reloads its pointer after calling built-in code that can grow it.
//!    Explicit collection can shrink it after all frames have returned.
//! 4. Every register below [`Interpreter::stack_end`] holds a value that a collection
//!    keeps. Automatic collection happens at safe points in [`Vm::maybe_collect`].
//!    A host can also collect at idle, with no active frames or reserved registers.
//! 5. The `next` pointer of a frame points to an instruction of its function. A failed
//!    instruction can be the last one. Unwinding either removes its frame or sets
//!    the pointer to a verified handler before execution continues.
//!
//! Everything that built-in code can reach here is safe to call. The fields are private,
//! so only the files in this folder can break a rule.

mod arguments;
mod cache;
mod call;
mod collect;
mod context;
mod delegate;
mod dynamic;
mod finalize;
mod instructions;
mod items;
mod load;
mod numbers;
mod patterns;
mod resume;
pub use resume::{ResumeInput, ResumeResult};
mod run;
#[cfg(test)]
mod tests;
mod unwind;

#[cfg(test)]
#[path = "../../tests/programs/mod.rs"]
pub mod programs;

use std::cell::Cell;
use std::sync::Arc;

use kringel_bytecode::{ExceptionHandler, FunctionKind, LineEntry};

use load::LinkedInstruction;

pub use load::CodeId;
pub use run::verify_tail_calls;

use crate::error::Raised;
use crate::heap::TypeId;
use crate::memory::Memory;
use crate::types::NameTable;
use crate::types::shape::{ShapeId, Symbol};
use crate::value::Value;
#[cfg(doc)]
use crate::vm::Vm;

/// The stack starts with this many registers.
const FIRST_STACK_SIZE: usize = 128;

/// Precomputed metadata for zero-argument `super()` inside a function.
#[derive(Clone, Copy)]
struct SuperMethod {
    first_in_cell: bool,
    class_cell_register: Option<u16>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Module,
    Class,
    Function,
}

/// A loaded function. Its instructions refer to the tables of the engine.
struct Code {
    id: CodeId,
    /// Registry entries live until engine drop. Main uses indexed globals.
    module: Value,
    kind: FunctionKind,
    handlers: Vec<ExceptionHandler>,
    name: String,
    qualified_name: String,
    /// A string or `None`.
    doc: Value,
    file: Arc<str>,
    /// A call with exactly this many arguments and no keywords needs no work except for
    /// the frame. [`Code::NEVER_PLAIN`] if there is no such number.
    plain_count: u32,
    positional_only: u16,
    /// Includes the positional-only parameters.
    positional: u16,
    keyword_only: u16,
    has_rest: bool,
    has_keywords: bool,
    scope: Scope,
    /// `None` if zero-argument `super()` has no first parameter in this function.
    super_method: Option<SuperMethod>,
    registers: u16,
    /// The parameters come first: positional ones, keyword-only ones, `*args`, `**kwargs`.
    locals: Vec<String>,
    /// The cells of the closure are in the registers from here on.
    first_free: u16,
    free: Vec<String>,
    sites: Vec<Site>,
    instructions: Vec<LinkedInstruction>,
    lines: Vec<LineEntry>,
}

impl Code {
    /// No call has this many arguments, because an operand has 16 bits.
    const NEVER_PLAIN: u32 = u32::MAX;

    /// Whether the function has only positional parameters (no keyword-only, `*args`, or
    /// `**kwargs`), so calls without keywords can skip general argument binding.
    const fn is_simple(&self) -> bool {
        matches!(self.kind, FunctionKind::Plain)
            && self.keyword_only == 0
            && !self.has_rest
            && !self.has_keywords
    }
}

/// What kind of entry a [`Site`] has. The slot of the attribute is in [`Site::slot`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum CacheKind {
    /// Nothing can be remembered for this shape, so the slow way does not try again.
    Nothing,
    /// The object is a plain instance and has the attribute inside itself.
    Inline,
    /// Writing adds the attribute, and it gets such a place.
    InlineAddition,
    /// The object has the attribute at any other place.
    Place,
    /// Writing adds the attribute at any other place.
    Addition,
    /// The class has a function in [`Site::value`] that becomes a method.
    Method,
    /// The class has a `@staticmethod` or static built-in in [`Site::value`] that is called
    /// without prepending the object.
    UnboundMethod,
    /// The class has a `@classmethod` or built-in classmethod in [`Site::value`] that is called
    /// with the class [`Site::class`] as its first argument.
    ClassMethod,
    /// The object is the exact `type` object for [`Site::class`], and [`Site::value`] is called
    /// with that class object as its first argument (`@classmethod`, built-in classmethod, or a
    /// method of `type`).
    TypeMethod,
    /// The object is the exact `type` object for [`Site::class`], and [`Site::value`] is called
    /// without prepending the class (`@staticmethod` or unbound `A.method(x)`).
    TypeUnboundMethod,
    /// The object does not have the attribute, but [`Site::class`] has a plain value for it, at
    /// the position [`Site::slot`] of its table.
    ClassValue,
    /// The object is the exact `type` object in [`Site::value`], and [`Site::class`] has a plain
    /// value for the attribute at the position [`Site::slot`] of its table.
    TypeClassValue,
    /// The class has an exact `property` whose getter (for `GetAttr`) or setter (for `SetAttr`)
    /// is the exact Python function in [`Site::value`].
    Property,
}

/// What one instruction that reads, changes or calls an attribute knows about it. See
/// `cache.rs`.
///
/// The fields are cells, because the main loop has other pointers to the code while it fills
/// them. `repr(C)` keeps what the main loop compares first together.
#[repr(C)]
struct Site {
    /// The epoch of the classes for which the entry is right, or 0 for no entry.
    epoch: Cell<u64>,
    /// The cached callable, or the exact `type` object for [`CacheKind::TypeClassValue`].
    /// It may be gone if the epoch is another one.
    value: Cell<Value>,
    /// The shape for which the entry is right, or [`ShapeId::NONE`] for `type`-keyed entries.
    shape: Cell<ShapeId>,
    /// The shape after adding the attribute.
    target_shape: Cell<ShapeId>,
    name: Symbol,
    kind: Cell<CacheKind>,
    slot: Cell<u8>,
    /// The owner class for [`CacheKind::ClassValue`] / [`CacheKind::TypeClassValue`], the
    /// receiver class for [`CacheKind::ClassMethod`], or the target `Type::id` for
    /// [`CacheKind::TypeMethod`] / [`CacheKind::TypeUnboundMethod`].
    class: Cell<TypeId>,
}

const _: () = assert!(size_of::<Site>() == 32);

impl Site {
    const fn new(name: Symbol) -> Self {
        Self {
            epoch: Cell::new(0),
            value: Cell::new(Value::UNSET),
            shape: Cell::new(ShapeId::IN_TABLE),
            target_shape: Cell::new(ShapeId::IN_TABLE),
            name,
            kind: Cell::new(CacheKind::Nothing),
            slot: Cell::new(0),
            class: Cell::new(TypeId::UNSET),
        }
    }
}

/// What a frame does when it ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum FrameKind {
    /// The main loop goes on with the caller.
    Call,
    /// Like `Call`, for the `__init__` of a new object. The result of the call is the
    /// object, which is the last one in `new_objects`.
    Init,
    /// Like `Call`, for a `@property` setter whose return value is discarded.
    Discard,
    /// [`Vm::execute`] returns.
    Entry,
    /// A loop resumes the owner directly in dispatch.
    Generator,
    /// A Send instruction resumes a child in the same dispatch loop.
    Delegate,
    /// Rust resumes the owner in a nested dispatch loop.
    GeneratorEntry,
}

impl FrameKind {
    const fn is_entry(self) -> bool {
        matches!(self, Self::Entry | Self::GeneratorEntry)
    }

    const fn is_generator(self) -> bool {
        matches!(
            self,
            Self::Generator | Self::Delegate | Self::GeneratorEntry
        )
    }
}

/// A function that is running.
struct Frame {
    /// The next instruction. This is only up to date while the main loop is in
    /// another frame or not running.
    next: *const LinkedInstruction,
    code: *const Code,
    /// The position of the first register in the stack.
    base: usize,
    /// Entries below this depth belong to callers, including Rust entries.
    exc_base: u32,
    /// The register of the caller that gets the result. An entry frame does not use it.
    result: u16,
    kind: FrameKind,
}

const _: () = assert!(size_of::<Frame>() == 32);

/// Only frames using dynamic execution need these mappings.
struct FrameMappings {
    depth: usize,
    locals: Value,
    builtins: Value,
}

/// The registers, the frames and the loaded programs of one engine.
pub struct Interpreter {
    pub(crate) handles: crate::handle::Handles,
    pub(crate) memory: Memory,
    stack: Vec<Value>,
    /// The end of the registers that built-in code uses. Frames can be above it.
    reserved_end: usize,
    /// The running functions. The innermost one is last.
    frames: Vec<Frame>,
    mappings: Vec<FrameMappings>,
    /// Keep the original name even when the program rebinds or deletes `__name__`.
    pub(crate) main_name: Value,
    main_name_slot: usize,
    builtins_dict: Value,
    /// The object of each frame of the kind [`FrameKind::Init`], in the same order. A
    /// register cannot keep it: `__init__` can assign to `self`, and the functions that it
    /// calls use the registers after its own.
    new_objects: Vec<Value>,
    /// Active exceptions, with None for a normal cleanup path.
    pub(crate) handled: Vec<Value>,
    pub(crate) error_roots: crate::error::ErrorRoots,
    /// One root per active generator frame, in stack order.
    running: Vec<Value>,
    interrupted: Vec<Value>,
    draining: bool,
    #[allow(
        clippy::vec_box,
        reason = "frames point to a function, so it must not move when another program is loaded"
    )]
    codes: Vec<Box<Code>>,
    /// One link per program identity and target namespace.
    programs: Vec<load::LinkedProgram>,
    pub(crate) program_limit: usize,
    /// The constants of all loaded programs.
    constants: Vec<Value>,
    /// The value that each global has now: its own one, the built-in one, or
    /// [`Value::UNSET`].
    globals: Vec<Value>,
    /// Whether the program has assigned the global.
    is_own: Vec<bool>,
    /// The name of each global, and its value while the program has not assigned it. The
    /// positions are those in `globals`, which has only what every access needs.
    built_ins: NameTable,
    /// The entry `__classcell__` of the last class body that ran. See [`Vm::build_class`].
    class_cell: Value,
}

impl Interpreter {
    #[cfg(any(test, kringel_tail_calls))]
    pub fn new() -> Self {
        Self::try_new(Memory::new(usize::MAX))
            .unwrap_or_else(|_| std::alloc::handle_alloc_error(std::alloc::Layout::new::<Self>()))
    }

    pub(crate) fn try_new(mut memory: Memory) -> Result<Self, Raised> {
        let mut stack = Vec::new();
        memory.reserve(&mut stack, FIRST_STACK_SIZE)?;
        stack.resize(FIRST_STACK_SIZE, Value::UNSET);
        Ok(Self {
            handles: crate::handle::Handles::default(),
            built_ins: memory
                .account()
                .map_or_else(NameTable::new, NameTable::tracked),
            memory,
            stack,
            reserved_end: 0,
            frames: Vec::new(),
            mappings: Vec::new(),
            main_name: Value::UNSET,
            main_name_slot: usize::MAX,
            builtins_dict: Value::UNSET,
            new_objects: Vec::new(),
            handled: Vec::new(),
            error_roots: crate::error::ErrorRoots::default(),
            running: Vec::new(),
            interrupted: Vec::new(),
            draining: false,
            codes: Vec::new(),
            programs: Vec::new(),
            program_limit: usize::MAX,
            constants: Vec::new(),
            globals: Vec::new(),
            is_own: Vec::new(),
            class_cell: Value::UNSET,
        })
    }

    /// Replaces what [`Interpreter::class_cell`] holds. The old value is no root any more.
    pub const fn replace_class_cell(&mut self, cell: Value) -> Value {
        std::mem::replace(&mut self.class_cell, cell)
    }

    /// Forgets all frames and reserved registers. They are left over if the output
    /// panicked and the host continued.
    pub fn reset(&mut self) {
        self.frames.clear();
        self.mappings.clear();
        self.running.clear();
        self.interrupted.clear();
        self.draining = false;
        self.new_objects.clear();
        self.handled.clear();
        self.reserved_end = 0;
        self.class_cell = Value::UNSET;
    }

    /// The position after all registers that are in use.
    ///
    /// An inner frame can end before an outer one. But an entry frame starts after
    /// everything that was in use, so nothing below the innermost one can end later.
    fn stack_end(&self) -> usize {
        let mut end = self.reserved_end;
        for frame in self.frames.iter().rev() {
            end = end.max(frame.end());
            if frame.kind.is_entry() {
                break;
            }
        }
        end
    }

    /// Where a frame can start that the running instruction pushes without arguments of its
    /// own, such as the one of a property.
    ///
    /// Outer frames can end later, but what they have there is no longer needed: an ordinary
    /// call puts its frame over the same registers. In contrast to [`Self::stack_end`], this
    /// takes the same time at every depth.
    fn end_of_running_frame(&self) -> usize {
        let end = self.frames.last().map_or(0, Frame::end);
        debug_assert!(
            self.reserved_end <= end,
            "native code called the running frame"
        );
        end
    }

    /// Makes room for at least `size` registers. This moves the stack.
    #[cold]
    #[inline(never)]
    fn grow_stack(&mut self, size: usize) -> Result<(), Raised> {
        let additional = size.saturating_sub(self.stack.len());
        self.memory.reserve(&mut self.stack, additional)?;
        self.stack.resize(self.stack.capacity(), Value::UNSET);
        Ok(())
    }

    #[inline]
    fn reserve_frame(&mut self) -> Result<(), Raised> {
        if self.frames.len() == self.frames.capacity() {
            // Keep the first few calls in one allocation, as Vec::push did.
            let additional = if self.frames.is_empty() { 4 } else { 1 };
            self.memory.reserve(&mut self.frames, additional)?;
        }
        Ok(())
    }

    #[inline]
    fn reserve_init(&mut self) -> Result<(), Raised> {
        self.memory.reserve(&mut self.new_objects, 1)
    }

    /// Reads a register by its position in the stack. Outside the stack there are only
    /// unset values.
    #[inline]
    pub fn register(&self, position: usize) -> Value {
        self.stack.get(position).copied().unwrap_or(Value::UNSET)
    }

    /// Changes a register that is in use. Does nothing outside the stack.
    #[inline]
    pub fn set_register(&mut self, position: usize, value: Value) {
        if let Some(register) = self.stack.get_mut(position) {
            *register = value;
        }
    }

    fn frame_mappings(&self) -> Option<&FrameMappings> {
        self.mappings
            .last()
            .filter(|entry| entry.depth == self.frames.len())
    }

    fn local_mapping(&self) -> Option<Value> {
        self.frame_mappings()
            .map(|entry| entry.locals)
            .filter(|&locals| locals != Value::UNSET)
    }

    fn set_local_mapping(&mut self, locals: Value) -> Result<(), Raised> {
        if let Some(entry) = self
            .mappings
            .last_mut()
            .filter(|entry| entry.depth == self.frames.len())
        {
            entry.locals = locals;
        } else {
            self.memory.reserve(&mut self.mappings, 1)?;
            self.push_mappings(locals, Value::UNSET);
        }
        Ok(())
    }

    /// The caller reserves space before committing the new frame.
    fn push_mappings(&mut self, locals: Value, builtins: Value) {
        self.mappings.push(FrameMappings {
            depth: self.frames.len(),
            locals,
            builtins,
        });
    }

    #[inline]
    fn forget_mappings(&mut self) {
        if self
            .mappings
            .last()
            .is_some_and(|entry| entry.depth > self.frames.len())
        {
            self.mappings.pop();
        }
    }

    /// Every value that the program can still reach from here.
    fn roots(&mut self) -> impl Iterator<Item = Value> {
        self.error_roots
            .reclaim(self.memory.account().map(AsRef::as_ref));
        // The registers after this position are garbage, and some of them hold values
        // that an earlier collection has freed.
        self.stack
            .iter()
            .take(self.stack_end())
            .chain(&self.running)
            .chain(&self.interrupted)
            .chain(&self.new_objects)
            .chain(&self.handled)
            .chain(&self.constants)
            .chain(&self.globals)
            .chain([&self.class_cell, &self.builtins_dict, &self.main_name])
            .copied()
            .chain(
                self.mappings
                    .iter()
                    .flat_map(|entry| [entry.locals, entry.builtins]),
            )
            .chain(self.programs.iter().map(|link| link.module))
            .chain(self.built_ins.iter().map(|(_, value)| value))
            .chain(self.error_roots.live())
            .chain(self.handles.live(&mut self.memory))
    }
}
