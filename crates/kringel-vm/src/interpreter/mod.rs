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
//! 2. The tables `codes`, `constants` and `globals` never get shorter, and no
//!    entry of `codes` is dropped before the engine. No program loads while
//!    another one runs, so the tables do not move either.
//! 3. The registers of every frame are inside `stack`, and all of `stack` is
//!    initialized. Only [`Interpreter::grow_stack`] moves the stack. Built-in code can do
//!    that, so the main loop gets its pointer again after each call to such code.
//! 4. Every register below [`Interpreter::stack_end`] holds a value that a collection
//!    keeps. A collection happens only in [`Vm::maybe_collect`], when nothing uses other
//!    values.
//! 5. The `next` pointer of a frame points to an instruction of its function. A failed
//!    instruction can be the last one, so [`Vm::unwind`] removes its frame before
//!    anything can continue it.
//!
//! Everything that built-in code can reach here is safe to call. The fields are private,
//! so only the files in this folder can break a rule.

mod call;
mod collect;
mod load;
mod run;
#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "../../tests/programs/mod.rs"]
pub mod programs;

use std::sync::Arc;

use kringel_bytecode::{Instruction, LineEntry};

pub use load::CodeId;

use crate::types::NameTable;
use crate::value::Value;
#[cfg(doc)]
use crate::vm::Vm;

/// The stack starts with this many registers.
const FIRST_STACK_SIZE: usize = 1024;

/// A loaded function. Its instructions refer to the tables of the engine.
struct Code {
    name: String,
    qualified_name: String,
    /// The docstring, or `None`.
    doc: Value,
    file: Arc<str>,
    parameters: u16,
    registers: u16,
    locals: Vec<String>,
    instructions: Vec<Instruction>,
    lines: Vec<LineEntry>,
}

/// What a frame does when it ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum FrameKind {
    /// The main loop goes on with the caller.
    Call,
    /// [`Vm::execute`] returns.
    Entry,
}

/// A function that is running.
struct Frame {
    /// The next instruction. This is only up to date while the main loop is in
    /// another frame or not running.
    next: *const Instruction,
    code: *const Code,
    /// The position of the first register in the stack.
    base: usize,
    /// The register of the caller that gets the result. An entry frame does not use it.
    result: u16,
    kind: FrameKind,
}

const _: () = assert!(size_of::<Frame>() == 32);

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

/// The registers, the frames and the loaded programs of one engine.
pub struct Interpreter {
    stack: Vec<Value>,
    /// The end of the registers that built-in code uses. Frames can be above it.
    reserved_end: usize,
    /// The running functions. The innermost one is last.
    frames: Vec<Frame>,
    paused_frames: Vec<Option<PausedFrame>>,
    #[allow(
        clippy::vec_box,
        reason = "frames point to a function, so it must not move when another program is loaded"
    )]
    codes: Vec<Box<Code>>,
    /// The constants of all loaded programs.
    constants: Vec<Value>,
    globals: Vec<Value>,
    /// The value of each global while it is unset, or [`Value::UNSET`]. The positions are
    /// those in `globals`, which has only what every access needs.
    built_ins: NameTable,
}

impl Interpreter {
    pub fn new() -> Self {
        Self {
            stack: vec![Value::UNSET; FIRST_STACK_SIZE],
            reserved_end: 0,
            frames: Vec::new(),
            paused_frames: Vec::new(),
            codes: Vec::new(),
            constants: Vec::new(),
            globals: Vec::new(),
            built_ins: NameTable::new(),
        }
    }

    /// Forgets all frames and reserved registers. They are left over if the output
    /// panicked and the host continued.
    pub fn reset(&mut self) {
        self.frames.clear();
        self.reserved_end = 0;
    }

    /// The position after all registers that are in use.
    ///
    /// An inner frame can end before an outer one. But an entry frame starts after
    /// everything that was in use, so nothing below the innermost one can end later.
    fn stack_end(&self) -> usize {
        let mut end = self.reserved_end;
        for frame in self.frames.iter().rev() {
            end = end.max(frame.end());
            if frame.kind == FrameKind::Entry {
                break;
            }
        }
        end
    }

    /// Makes room for at least `size` registers. This moves the stack.
    #[cold]
    #[inline(never)]
    fn grow_stack(&mut self, size: usize) {
        let size = size.max(self.stack.len().saturating_mul(2));
        self.stack.resize(size, Value::UNSET);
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

    /// Every value that the program can still reach from here.
    fn roots(&self) -> impl Iterator<Item = Value> {
        // The registers after this position are garbage, and some of them hold values
        // that an earlier collection has freed.
        let paused = self.paused_frames.iter().flatten();
        self.stack
            .iter()
            .take(self.stack_end())
            .chain(paused.flat_map(|paused| &paused.registers))
            .chain(&self.constants)
            .chain(&self.globals)
            .copied()
            .chain(self.built_ins.iter().map(|(_, value)| value))
    }
}
