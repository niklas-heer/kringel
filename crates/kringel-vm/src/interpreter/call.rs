//! Frames, and calls that come from Rust code.

#![allow(
    unsafe_code,
    reason = "a frame points to its code, which lives as long as the engine"
)]
#![allow(
    clippy::arithmetic_side_effects,
    reason = "register positions are far below the limits of usize"
)]

use std::ptr;

use kringel_bytecode::Instruction;

use super::{Code, CodeId, Frame, FrameKind, Interpreter, PausedFrame, SavedFrame};
use crate::error::Raised;
use crate::heap::{BoundMethod, Function, NativeFunction, StaticMethod, Type, TypeId};
use crate::native::Keywords;
use crate::types::Special;
use crate::types::attribute::Binding;
use crate::value::Value;
use crate::vm::Vm;

// SAFETY: Both pointers refer to a `Code`, which is `Send` and `Sync`. Nothing
// changes it, and it moves to the other thread together with its engine.
unsafe impl Send for Frame {}

impl Frame {
    pub(super) const fn code(&self) -> &Code {
        // SAFETY: By rule 2 the code lives as long as the engine, and frames do
        // not leave the engine.
        unsafe { &*self.code }
    }

    /// The position after the last register.
    pub(super) fn end(&self) -> usize {
        self.base + usize::from(self.code().registers)
    }
}

impl Code {
    /// The line of the instruction before `next`.
    pub(super) fn line_before(&self, next: *const Instruction) -> u32 {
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

impl Interpreter {
    /// Whether no function and no built-in code uses registers.
    #[cfg(test)]
    pub const fn is_at_rest(&self) -> bool {
        self.frames.is_empty() && self.reserved_end == 0
    }

    /// Makes the next larger frame move the stack again.
    #[cfg(test)]
    pub fn shrink_stack(&mut self) {
        self.stack.truncate(super::FIRST_STACK_SIZE);
        self.stack.shrink_to_fit();
    }

    /// The number of running functions.
    pub(super) const fn depth(&self) -> usize {
        self.frames.len()
    }

    fn make_room(&mut self, end: usize) {
        if end > self.stack.len() {
            self.grow_stack(end);
        }
    }

    /// Adds a frame whose first `given` registers are set already. The others become
    /// unset.
    fn push_entry_frame(
        &mut self,
        next: *const Instruction,
        code: *const Code,
        base: usize,
        given: usize,
    ) {
        let frame = Frame {
            next,
            code,
            base,
            result: 0,
            kind: FrameKind::Entry,
        };
        let end = frame.end();
        self.make_room(end);
        for register in self.stack.iter_mut().take(end).skip(base + given) {
            *register = Value::UNSET;
        }
        self.frames.push(frame);
    }

    /// Adds a frame for the module body with this position in `codes`.
    pub(super) fn push_module(&mut self, index: usize) -> Result<(), Raised> {
        let code = self
            .codes
            .get(index)
            .ok_or_else(super::load::too_many_programs)?;
        let (next, code) = (code.instructions.as_ptr(), ptr::from_ref::<Code>(code));
        let base = self.stack_end();
        self.push_entry_frame(next, code, base, 0);
        Ok(())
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

    /// Puts a saved frame above all others. [`Vm::execute`] continues it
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
        let base = self.stack_end();
        self.make_room(base + registers.len());
        for (target, value) in self.stack.iter_mut().skip(base).zip(registers) {
            *target = value;
        }
        self.frames.push(Frame {
            base,
            kind: FrameKind::Entry,
            ..frame
        });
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
}

/// Registers for built-in code.
impl Vm {
    /// Reserves `count` registers above all others while `body` runs, and gives it the
    /// position of the first one. They start with `values`, and the rest is unset.
    ///
    /// A collection keeps what they hold. They end with `body`, also after an error.
    pub fn with_registers<R>(
        &mut self,
        count: usize,
        values: impl IntoIterator<Item = Value>,
        body: impl FnOnce(&mut Self, usize) -> R,
    ) -> R {
        let interpreter = &mut self.interpreter;
        let start = interpreter.stack_end();
        let end = start + count;
        interpreter.make_room(end);
        let mut values = values.into_iter();
        for register in interpreter.stack.iter_mut().take(end).skip(start) {
            *register = values.next().unwrap_or(Value::UNSET);
        }
        let outer = interpreter.reserved_end;
        interpreter.reserved_end = end;
        let result = body(self, start);
        self.interpreter.reserved_end = outer;
        result
    }

    /// Copies `count` registers from `start` on to new ones, with `first` in front of
    /// them. `body` gets the position of `first`.
    fn with_first<R>(
        &mut self,
        first: Value,
        start: usize,
        count: usize,
        body: impl FnOnce(&mut Self, usize) -> R,
    ) -> R {
        self.with_registers(count + 1, [first], |vm, position| {
            for index in 0..count {
                let value = vm.interpreter.register(start + index);
                vm.interpreter.set_register(position + 1 + index, value);
            }
            body(vm, position)
        })
    }
}

/// Calls. None of these raises the counter that forbids collections. The public methods in
/// `vm.rs` do.
impl Vm {
    /// Calls with arguments that Rust code has. `first` comes before the others.
    pub fn call_values(
        &mut self,
        callee: Value,
        first: Option<Value>,
        arguments: &[Value],
        keywords: Keywords,
    ) -> Result<Value, Raised> {
        let count = arguments.len() + usize::from(first.is_some());
        let values = std::iter::once(callee)
            .chain(first)
            .chain(arguments.iter().copied());
        self.with_registers(count + 1, values, |vm, position| {
            vm.call_registers(position, count, keywords)
        })
    }

    /// Calls the value in the register at `position` with the `count` arguments after it.
    ///
    /// The call can change these registers, like `Op::Call`.
    pub fn call_registers(
        &mut self,
        position: usize,
        count: usize,
        keywords: Keywords,
    ) -> Result<Value, Raised> {
        let callee = self.interpreter.register(position);
        if let Some(method) = self.heap.get::<BoundMethod>(callee) {
            let (function, receiver) = (method.function, method.receiver);
            self.interpreter.set_register(position, receiver);
            return self.call_with(function, position, count + 1, keywords);
        }
        if let Some(class) = self.heap.get::<Type>(callee)
            && self.type_of(callee) == TypeId::TYPE
        {
            // The class is just where `__new__` needs it.
            return self.instantiate(class.id, position, count, keywords);
        }
        self.call_with(callee, position + 1, count, keywords)
    }

    /// Calls `callee` with the `count` registers from `start` on. The caller keeps the
    /// arguments alive, but maybe not `callee`: a bound method can give up its place.
    pub fn call_with(
        &mut self,
        callee: Value,
        start: usize,
        count: usize,
        keywords: Keywords,
    ) -> Result<Value, Raised> {
        if let Some(function) = self.heap.get::<NativeFunction>(callee) {
            let (function, kind) = (function.function, function.kind);
            // With `__repr__ = object.__str__`, a class calls only built-in functions, and
            // these call each other without an end.
            return self.with_stack(|vm| vm.call_native(function, kind, start, count, keywords));
        }
        if let Some(function) = self.heap.get::<Function>(callee) {
            let code = function.code;
            return self.call_function(code, start, count, keywords);
        }
        // From here on, one call can lead to the next without a frame. A class whose
        // `__call__` is one of its own instances would never end.
        self.with_stack(|vm| vm.call_other(callee, start, count, keywords))
    }

    fn call_other(
        &mut self,
        callee: Value,
        start: usize,
        count: usize,
        keywords: Keywords,
    ) -> Result<Value, Raised> {
        if let Some(method) = self.heap.get::<BoundMethod>(callee) {
            let (function, receiver) = (method.function, method.receiver);
            return self.with_first(receiver, start, count, |vm, position| {
                vm.call_with(function, position, count + 1, keywords)
            });
        }
        if let Some(method) = self.heap.get::<StaticMethod>(callee) {
            let function = method.function;
            return self.call_with(function, start, count, keywords);
        }
        let entry = self.special(callee, Special::Call);
        if entry == Value::UNSET {
            let name = self.type_name(callee);
            return Err(Raised::type_error(format!(
                "'{name}' object is not callable"
            )));
        }
        if self.takes_object(entry) {
            return self.with_first(callee, start, count, |vm, position| {
                vm.call_with(entry, position, count + 1, keywords)
            });
        }
        let bound = self.bind(
            entry,
            Binding {
                name: Special::Call.symbol(),
                object: callee,
                owner: self.type_of(callee),
            },
        )?;
        // The register keeps `bound` alive.
        self.with_first(bound, start, count, |vm, position| {
            vm.call_registers(position, count, keywords)
        })
    }

    /// Runs a Python function in a main loop of its own.
    fn call_function(
        &mut self,
        id: CodeId,
        start: usize,
        count: usize,
        keywords: Keywords,
    ) -> Result<Value, Raised> {
        if !keywords.is_empty(self) {
            return Err(Raised::not_supported(
                "calling a Python function with keywords",
            ));
        }
        let Some(code) = self.interpreter.code(id) else {
            // By the rule of `CodeId`, this cannot happen.
            return Err(Raised::unset());
        };
        if usize::from(code.parameters) != count {
            return Err(wrong_argument_count(code, count));
        }
        if self.interpreter.depth() >= self.recursion_limit() {
            return Err(Raised::recursion_error());
        }
        let (next, code) = (code.instructions.as_ptr(), ptr::from_ref::<Code>(code));
        self.with_stack(|vm| {
            let end = vm.interpreter.stack_end();
            let base = if start + count == end {
                start
            } else {
                // Other registers follow the arguments, so the frame needs a copy.
                vm.interpreter.make_room(end + count);
                for index in 0..count {
                    let value = vm.interpreter.register(start + index);
                    vm.interpreter.set_register(end + index, value);
                }
                end
            };
            let depth = vm.interpreter.depth();
            vm.interpreter.push_entry_frame(next, code, base, count);
            let result = vm.execute();
            // A request to stop leaves the frames there.
            vm.interpreter.frames.truncate(depth);
            result
        })
    }
}

#[cold]
#[inline(never)]
pub(super) fn wrong_argument_count(code: &Code, given: usize) -> Raised {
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
    Raised::type_error(message)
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
