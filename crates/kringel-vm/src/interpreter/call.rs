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

use super::arguments::Given;
use super::{Code, Frame, FrameKind, Interpreter, LinkedInstruction, PausedFrame, SavedFrame};
use crate::error::Raised;
use crate::heap::{BoundMethod, Function, List, NativeFunction, NativeKind, Type, TypeId};
use crate::native::{Keywords, NativeSpec};
use crate::types::Special;
use crate::value::Value;
use crate::vm::Vm;

// SAFETY: `next` and `code` point into `Box<Code>` entries owned by the same
// `Interpreter`. `Code` is `Send` (not `Sync`, because its `Site` cache fields use `Cell`),
// and frames never leave their engine. Only one thread accesses an engine at a time, and
// moving the engine moves its frames together with the `codes` they point into.
unsafe impl Send for Frame {}

impl Frame {
    pub(super) const fn code(&self) -> &Code {
        // SAFETY: By rule 2 the code lives as long as the engine, and frames do
        // not leave the engine.
        unsafe { &*self.code }
    }

    pub(super) fn exception_base(&self) -> usize {
        usize::try_from(self.exc_base).unwrap_or(usize::MAX)
    }

    /// The position after the last register.
    pub(super) fn end(&self) -> usize {
        self.base + usize::from(self.code().registers)
    }
}

/// A function in which `super()` runs.
pub struct RunningMethod {
    /// The first argument, or a cell with it. Unset if the program deleted it.
    pub first: Value,
    pub is_first_in_cell: bool,
    /// The cell with the class around the function.
    pub class_cell: Option<Value>,
}

impl Code {
    /// The index of the instruction before `next`.
    pub(super) fn index_before(&self, next: *const LinkedInstruction) -> u32 {
        let bytes = next.addr() - self.instructions.as_ptr().addr();
        let index = (bytes / size_of::<LinkedInstruction>()).saturating_sub(1);
        u32::try_from(index).unwrap_or(u32::MAX)
    }

    fn line_at(&self, index: usize) -> u32 {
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
    pub fn trace_entry(&self, tb: &crate::heap::Traceback) -> crate::error::TraceEntry {
        crate::error::TraceEntry {
            file: self
                .code(tb.code)
                .map_or_else(String::new, |code| code.file.to_string()),
            line: self.trace_line(tb),
            function: self.name(tb.code).to_owned(),
        }
    }

    pub fn trace_line(&self, tb: &crate::heap::Traceback) -> u32 {
        self.code(tb.code).map_or(0, |code| {
            code.line_at(usize::try_from(tb.instruction).unwrap_or(usize::MAX))
        })
    }

    /// Whether no function and no built-in code uses registers.
    #[cfg(test)]
    pub const fn is_at_rest(&self) -> bool {
        self.frames.is_empty() && self.new_objects.is_empty() && self.reserved_end == 0
    }

    /// Makes the next larger frame move the stack again.
    #[cfg(test)]
    pub fn shrink_stack(&mut self) {
        self.stack.truncate(super::FIRST_STACK_SIZE);
        self.stack.shrink_to_fit();
    }

    /// What `super()` needs to know about the innermost function. Returns `None` if it has no
    /// first parameter. The namespace of a class body is none that a program knows.
    pub fn running_method(&self) -> Option<RunningMethod> {
        let frame = self.frames.last()?;
        let method = frame.code().super_method?;
        Some(RunningMethod {
            first: self.register(frame.base),
            is_first_in_cell: method.first_in_cell,
            class_cell: method
                .class_cell_register
                .map(|register| self.register(frame.base + usize::from(register))),
        })
    }

    /// The variables of the class body that runs at the moment. Returns `None` in a function
    /// and in a module. Also in a comprehension, whose own variables are not in the
    /// namespace.
    pub fn running_namespace(&self) -> Option<Value> {
        let frame = self.frames.last()?;
        let code = frame.code();
        if !code.is_class_body {
            return None;
        }
        // The compiler clears the marker on normal and exceptional exits.
        let marker = code.locals.iter().position(|name| name == ".comprehension");
        let is_outside =
            marker.is_none_or(|index| self.register(frame.base + index) != Value::TRUE);
        is_outside.then(|| self.register(frame.base))
    }

    /// The number of running functions.
    pub(super) const fn depth(&self) -> usize {
        self.frames.len()
    }

    pub(super) fn make_room(&mut self, end: usize) {
        if end > self.stack.len() {
            self.grow_stack(end);
        }
    }

    /// Adds a frame whose first `given` registers are set already. The others become
    /// unset.
    fn push_entry_frame(
        &mut self,
        next: *const LinkedInstruction,
        code: *const Code,
        base: usize,
        given: usize,
    ) {
        let frame = Frame {
            next,
            code,
            base,
            exc_base: self.exception_depth(),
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

    /// Removes the innermost frame.
    pub(super) fn pop_frame(&mut self) -> Option<Frame> {
        let frame = self.frames.pop()?;
        self.handled.truncate(frame.exception_base());
        if frame.kind == FrameKind::Init {
            self.new_objects.pop();
        }
        Some(frame)
    }

    /// Takes the innermost frame off the stack, so that it can continue later.
    ///
    /// Returns `None` if there is no frame. Call this only while the main loop is
    /// not running.
    #[cfg_attr(not(test), expect(dead_code, reason = "generators will use this"))]
    pub fn save_frame(&mut self) -> Option<SavedFrame> {
        let handled = self.handled.split_off(self.frames.last()?.exception_base());
        let frame = self.pop_frame()?;
        let registers = self.stack.get(frame.base..frame.end())?.to_vec();
        let paused = Some(PausedFrame {
            frame,
            registers,
            handled,
        });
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
        let Some(PausedFrame {
            frame,
            registers,
            handled,
        }) = paused
        else {
            return false;
        };
        let base = self.stack_end();
        self.make_room(base + registers.len());
        for (target, value) in self.stack.iter_mut().skip(base).zip(registers) {
            *target = value;
        }
        let exc_base = self.exception_depth();
        self.handled.extend(handled);
        self.frames.push(Frame {
            base,
            exc_base,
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
    /// Reserves `count` registers above all others, fills them from `prefix` then `rest`
    /// (leaving any remaining registers unset), and returns `(start, previous_reserved_end)`.
    #[inline(never)]
    fn reserve_registers(
        &mut self,
        count: usize,
        prefix: &[Value],
        rest: &[Value],
    ) -> (usize, usize) {
        let interpreter = &mut self.interpreter;
        let start = interpreter.stack_end();
        let end = start + count;
        interpreter.make_room(end);
        let slots = interpreter.stack.get_mut(start..end).unwrap_or_default();
        let first_len = prefix.len().min(slots.len());
        let second_len = rest.len().min(slots.len() - first_len);
        if let Some(target) = slots.get_mut(..first_len)
            && let Some(source) = prefix.get(..first_len)
        {
            target.copy_from_slice(source);
        }
        if let Some(target) = slots.get_mut(first_len..first_len + second_len)
            && let Some(source) = rest.get(..second_len)
        {
            target.copy_from_slice(source);
        }
        if let Some(tail) = slots.get_mut(first_len + second_len..) {
            tail.fill(Value::UNSET);
        }
        let outer = interpreter.reserved_end;
        interpreter.reserved_end = end;
        (start, outer)
    }

    /// Reserves `count` registers above all others while `body` runs, and gives it the
    /// position of the first one. They start with `values`, and the rest is unset.
    ///
    /// A collection keeps what they hold. They end with `body`, also after an error.
    #[inline]
    pub fn with_registers<R>(
        &mut self,
        count: usize,
        values: &[Value],
        body: impl FnOnce(&mut Self, usize) -> R,
    ) -> R {
        let (start, outer) = self.reserve_registers(count, values, &[]);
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
        self.with_registers(count + 1, &[first], |vm, position| {
            for index in 0..count {
                let value = vm.interpreter.register(start + index);
                vm.interpreter.set_register(position + 1 + index, value);
            }
            body(vm, position)
        })
    }
}

/// Calls. **A collection can happen inside of all of these**, unlike in [`Vm::call`] and
/// [`Vm::call_special`]. Each one keeps its arguments alive during the call, or takes them from
/// registers.
impl Vm {
    /// Calls with arguments that Rust code has. `first` comes before the others.
    pub fn call_values(
        &mut self,
        callee: Value,
        first: Option<Value>,
        arguments: &[Value],
        keywords: Keywords,
    ) -> Result<Value, Raised> {
        let (count, start, outer) = if let Some(first) = first {
            let count = arguments.len() + 1;
            let (start, outer) = self.reserve_registers(count + 1, &[callee, first], arguments);
            (count, start, outer)
        } else {
            let count = arguments.len();
            let (start, outer) = self.reserve_registers(count + 1, &[callee], arguments);
            (count, start, outer)
        };
        self.can_collect(&[]);
        let result = self.call_registers(start, count, keywords);
        self.interpreter.reserved_end = outer;
        result
    }

    /// Calls a special method whose entry takes the receiver directly (`Function` or
    /// `METHOD_DESCRIPTOR`), skipping `call_registers`, `call_with` and the second
    /// `stack_end` search.
    pub(crate) fn call_special_method(
        &mut self,
        entry: Value,
        receiver: Value,
        arguments: &[Value],
    ) -> Result<Value, Raised> {
        let count = arguments.len() + 1;
        let (start, outer) = self.reserve_registers(count, &[receiver], arguments);
        self.can_collect_but_keeps(&[entry]);
        let result = if self.heap.get::<Function>(entry).is_some() {
            let given = Given {
                start,
                count,
                keywords: Keywords::None,
            };
            // `reserve_registers` just placed these arguments at the top of the stack.
            self.call_function_at(entry, given, start)
        } else if let Some(function) = self.heap.get::<NativeFunction>(entry) {
            let (function, kind) = (function.function, function.kind);
            self.with_stack(|vm| vm.call_native(function, kind, start, count, Keywords::None))
        } else {
            self.call_with(entry, start, count, Keywords::None)
        };
        self.interpreter.reserved_end = outer;
        result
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
    /// arguments and the names or the dictionary of `keywords` alive, but maybe not `callee`: a
    /// bound method can give up its place.
    pub fn call_with(
        &mut self,
        callee: Value,
        start: usize,
        count: usize,
        keywords: Keywords,
    ) -> Result<Value, Raised> {
        self.can_collect_in_call(callee, keywords);
        if let Some(function) = self.heap.get::<NativeFunction>(callee) {
            let (function, kind) = (function.function, function.kind);
            // With `__repr__ = object.__str__`, a class calls only built-in functions, and
            // these call each other without an end.
            return self.with_stack(|vm| vm.call_native(function, kind, start, count, keywords));
        }
        if self.heap.get::<Function>(callee).is_some() {
            let given = Given {
                start,
                count,
                keywords,
            };
            return self.call_function(callee, given);
        }
        if self.heap.get::<BoundMethod>(callee).is_some()
            || self.type_of(callee) == TypeId::STATIC_METHOD
        {
            return self.with_stack(|vm| vm.call_wrapper(callee, start, count, keywords));
        }
        // From here on, one call can lead to the next without a frame. A class whose
        // `__call__` is one of its own instances would never end.
        self.with_stack_in(" while calling a Python object", |vm| {
            vm.call_other(callee, start, count, keywords)
        })
    }

    fn call_wrapper(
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
        let function = self.static_function(callee)?;
        self.call_with(function, start, count, keywords)
    }

    fn call_other(
        &mut self,
        callee: Value,
        start: usize,
        count: usize,
        keywords: Keywords,
    ) -> Result<Value, Raised> {
        let entry = self.special_value_of(self.type_of(callee), Special::Call)?;
        if entry == Value::UNSET {
            return Err(self.not_callable(callee));
        }
        if self.takes_object(entry) {
            return self.with_first(callee, start, count, |vm, position| {
                vm.call_with(entry, position, count + 1, keywords)
            });
        }
        let bound = self.bind(entry, callee, self.type_of(callee))?;
        // The register keeps `bound` alive.
        self.with_first(bound, start, count, |vm, position| {
            vm.call_registers(position, count, keywords)
        })
    }

    #[cold]
    pub(super) fn not_callable(&self, value: Value) -> Raised {
        let name = self.type_name(value);
        Raised::type_error(format!("'{name}' object is not callable"))
    }

    /// Runs a Python function in a main loop of its own.
    fn call_function(&mut self, function: Value, given: Given) -> Result<Value, Raised> {
        let end = self.interpreter.stack_end();
        // If other registers follow the arguments, the frame needs a copy.
        let is_last = given.start + given.count == end && given.keywords.is_empty(self);
        let base = if is_last { given.start } else { end };
        self.call_function_at(function, given, base)
    }

    /// Runs a Python function whose frame starts at `base`.
    fn call_function_at(
        &mut self,
        function: Value,
        given: Given,
        base: usize,
    ) -> Result<Value, Raised> {
        self.with_stack(|vm| {
            let depth = vm.interpreter.depth();
            vm.push_function(function, given, base, 0, FrameKind::Entry)?;
            let result = vm.execute();
            // A request to stop leaves the frames there.
            while vm.interpreter.depth() > depth {
                vm.interpreter.pop_frame();
            }
            result
        })
    }

    /// Adds a frame for a Python function. See [`Vm::bind_arguments`] about `base`.
    fn push_function(
        &mut self,
        function: Value,
        given: Given,
        base: usize,
        result: u16,
        kind: FrameKind,
    ) -> Result<(), Raised> {
        if matches!(given.keywords, Keywords::None)
            && self.try_push_simple(function, given.start, given.count, base, result, kind)?
        {
            return Ok(());
        }
        self.push_function_slow(function, given, base, result, kind)
    }

    /// Fast frame setup for calls without keywords to functions without keyword-only,
    /// `*args`, or `**kwargs` parameters. Handles exact arguments, trailing positional
    /// defaults, and closure cells in one pass without general argument binding.
    #[inline]
    fn try_push_simple(
        &mut self,
        function: Value,
        start: usize,
        count: usize,
        base: usize,
        result: u16,
        kind: FrameKind,
    ) -> Result<bool, Raised> {
        let Some(func) = self.heap.get_exact::<Function>(function) else {
            return Ok(false);
        };
        let Some(code) = self.interpreter.code(func.code) else {
            return Ok(false);
        };
        if !code.is_simple() {
            return Ok(false);
        }
        let positional = usize::from(code.positional);
        if count > positional {
            return Ok(false);
        }
        let needed = positional - count;
        let defaults: &[Value] = if needed > 0 {
            let Some(defaults) = self.heap.tuple(func.defaults) else {
                return Ok(false);
            };
            let Some(first_default) = defaults.len().checked_sub(needed) else {
                return Ok(false);
            };
            let Some(tail) = defaults.get(first_default..) else {
                return Ok(false);
            };
            tail
        } else {
            &[]
        };
        let closure = func.closure.as_ref();
        if closure.len() != code.free.len() {
            return Ok(false);
        }
        if self.interpreter.frames.len() >= self.recursion_limit() {
            return Err(Raised::recursion_error());
        }
        let registers = usize::from(code.registers);
        let first_free = usize::from(code.first_free);
        let next = code.instructions.as_ptr();
        let code_ptr = ptr::from_ref(code);
        debug_assert!(positional <= first_free && first_free + closure.len() <= registers);

        if base != start
            && start
                .checked_add(count)
                .is_none_or(|src_end| src_end > self.interpreter.stack.len())
        {
            return Ok(false);
        }

        let end = base + registers;
        if end > self.interpreter.stack.len() {
            self.interpreter.grow_stack(end);
        }
        if base != start {
            // SAFETY: `start + count <= stack.len()` was checked before growing `stack`, and
            // `base + count <= base + registers <= stack.len()`. `ptr::copy` permits overlaps.
            unsafe {
                let ptr = self.interpreter.stack.as_mut_ptr();
                ptr::copy(ptr.add(start), ptr.add(base), count);
            }
        }
        // SAFETY: `end <= stack.len()` was ensured above, `verify.rs` guarantees
        // `count <= positional <= first_free <= first_free + closure.len() <= registers`, and
        // `defaults`/`closure` live in `self.heap`, disjoint from `self.interpreter.stack`.
        // Volatile writes prevent LLVM from turning these tiny loops into `memcpy`/`bzero` calls.
        unsafe {
            let slots = self.interpreter.stack.as_mut_ptr().add(base);
            for (index, &value) in defaults.iter().enumerate() {
                slots.add(count + index).write_volatile(value);
            }
            for index in positional..first_free {
                slots.add(index).write_volatile(Value::UNSET);
            }
            for (index, &cell) in closure.iter().enumerate() {
                slots.add(first_free + index).write_volatile(cell);
            }
            for index in (first_free + closure.len())..registers {
                slots.add(index).write_volatile(Value::UNSET);
            }
        }
        self.interpreter.frames.push(Frame {
            next,
            code: code_ptr,
            base,
            exc_base: self.interpreter.exception_depth(),
            result,
            kind,
        });
        Ok(true)
    }

    #[inline(never)]
    fn push_function_slow(
        &mut self,
        function: Value,
        given: Given,
        base: usize,
        result: u16,
        kind: FrameKind,
    ) -> Result<(), Raised> {
        let id = self.object::<Function>(function)?.code;
        // By the rule of `CodeId`, the code is always there.
        let code = ptr::from_ref::<Code>(self.interpreter.code(id).ok_or_else(Raised::unset)?);
        // SAFETY: By rule 2 the code lives as long as the engine and does not move.
        let known = unsafe { &*code };
        self.bind_arguments(function, known, given, base)?;
        if self.interpreter.depth() >= self.recursion_limit() {
            return Err(Raised::recursion_error());
        }
        self.interpreter.frames.push(Frame {
            next: known.instructions.as_ptr(),
            code,
            base,
            exc_base: self.interpreter.exception_depth(),
            result,
            kind,
        });
        Ok(())
    }
}

/// Calls from the main loop that need more than a frame.
impl Vm {
    /// Calls any value from the running function. The register before the first argument
    /// is free for the call.
    ///
    /// Returns [`Value::UNSET`] if there is a new frame now. The main loop goes on with it,
    /// and the result goes to the register `result` later. Otherwise the call is over, and
    /// this returns its result.
    #[inline(never)]
    pub(super) fn begin_call(
        &mut self,
        callee: Value,
        given: Given,
        result: u16,
    ) -> Result<Value, Raised> {
        self.check_arguments(given)?;
        let mut callee = callee;
        let mut given = given;
        let mut first = Value::UNSET;
        if let Some(method) = self.heap.get::<BoundMethod>(callee) {
            (callee, first) = (method.function, method.receiver);
        } else if let Some(class) = self.heap.get_exact::<Type>(callee) {
            return self.begin_instance(class.id, given, result);
        } else if self.heap.get::<Function>(callee).is_none()
            && self.heap.get::<NativeFunction>(callee).is_none()
        {
            let call = self.special_value_of(self.type_of(callee), Special::Call)?;
            if let Some(id) = self.heap.get::<Type>(callee).map(|class| class.id)
                && call == self.special_value_of(TypeId::TYPE, Special::Call)?
            {
                return self.begin_instance(id, given, result);
            }
            if self.heap.get::<Function>(call).is_some() {
                (callee, first) = (call, callee);
            }
        }
        if first != Value::UNSET {
            given.start -= 1;
            given.count += 1;
            self.interpreter.set_register(given.start, first);
        }
        if self.heap.get::<Function>(callee).is_some() {
            self.begin_function(callee, given, result, FrameKind::Call)?;
            return Ok(Value::UNSET);
        }
        self.call_with(callee, given.start, given.count, given.keywords)
    }

    /// Adds a frame to the running function.
    fn begin_function(
        &mut self,
        function: Value,
        given: Given,
        result: u16,
        kind: FrameKind,
    ) -> Result<(), Raised> {
        let base = if given.keywords.is_empty(self) {
            given.start
        } else {
            // The arguments of a call with `*` are above the running frame.
            let end = self.interpreter.frames.last().map_or(0, Frame::end);
            end.max(self.interpreter.reserved_end)
        };
        self.push_function(function, given, base, result, kind)
    }

    /// Creates an object and starts its `__init__`.
    fn begin_instance(&mut self, id: TypeId, given: Given, result: u16) -> Result<Value, Raised> {
        let Given {
            start,
            count,
            keywords,
        } = given;
        let position = start - 1;
        let (object, needs_init) = self.create(id, position, count, keywords)?;
        if !needs_init {
            return Ok(object);
        }
        let init = self.special_value_of(self.type_of(object), Special::Init)?;
        if self.heap.get::<Function>(init).is_none() {
            return self.initialize(object, position, count, keywords);
        }
        self.interpreter.set_register(position, object);
        let given = Given {
            start: position,
            count: count + 1,
            keywords,
        };
        self.begin_function(init, given, result, FrameKind::Init)?;
        self.interpreter.new_objects.push(object);
        Ok(Value::UNSET)
    }

    /// Calls any value with the items of an exact list or tuple and of a dictionary, or without
    /// the dictionary if it is unset. The rest is like in [`Vm::begin_call`].
    pub(super) fn begin_spread_call(
        &mut self,
        callee: Value,
        arguments: Value,
        keywords: Value,
        result: u16,
    ) -> Result<Value, Raised> {
        let items = match self.heap.get_exact::<List>(arguments) {
            Some(list) => list.items.as_slice(),
            None => self.heap.tuple_exact(arguments).unwrap_or_default(),
        };
        let count = items.len();
        // The register before the arguments must be there for `begin_call`. Start above any
        // `with_roots` registers (such as a snapshot kwargs dict) so they stay rooted.
        let first = self.interpreter.stack_end();
        let start = first + 1;
        let end = start + count;
        self.interpreter.make_room(end);
        self.interpreter.set_register(first, Value::UNSET);
        if let Some(registers) = self.interpreter.stack.get_mut(start..end) {
            registers.copy_from_slice(items);
        }
        let given = Given {
            start,
            count,
            keywords: if keywords == Value::UNSET {
                Keywords::None
            } else {
                Keywords::Dict(keywords)
            },
        };
        // A built-in function can use registers of its own, and they come after these. A
        // new frame does not need this any more, because it is above them.
        let outer = std::mem::replace(&mut self.interpreter.reserved_end, end);
        let value = self.begin_call(callee, given, result);
        self.interpreter.reserved_end = outer;
        value
    }

    /// Pushes a frame for an exact Python `Function` called without keywords from
    /// `op_call_other`, bypassing `new_instance`, `begin_local_call`, and `begin_call`.
    #[inline(never)]
    pub(super) fn push_local_function(
        &mut self,
        function: Value,
        start: usize,
        count: usize,
        result: u16,
    ) -> Result<Value, Raised> {
        if self.try_push_simple(function, start, count, start, result, FrameKind::Call)? {
            return Ok(Value::UNSET);
        }
        let given = Given {
            start,
            count,
            keywords: Keywords::None,
        };
        self.push_function_slow(function, given, start, result, FrameKind::Call)?;
        Ok(Value::UNSET)
    }

    /// Pushes a frame for a non-plain `@property` getter (`value == None`) or setter
    /// (`value == Some(v)`), such as a closure, a function with defaults, or one with wrong
    /// arity.
    #[inline(never)]
    pub(super) fn begin_property_call(
        &mut self,
        accessor: Value,
        object: Value,
        value: Option<Value>,
        result: u16,
    ) -> Result<Value, Raised> {
        let count = 1 + usize::from(value.is_some());
        let base = self.interpreter.end_of_running_frame();
        self.interpreter.make_room(base + count);
        self.interpreter.set_register(base, object);
        if let Some(value) = value {
            self.interpreter.set_register(base + 1, value);
        }
        let kind = if value.is_some() {
            FrameKind::Discard
        } else {
            FrameKind::Call
        };
        let given = Given {
            start: base,
            count,
            keywords: Keywords::None,
        };
        self.push_function(accessor, given, base, result, kind)?;
        Ok(Value::UNSET)
    }

    /// Calls a built-in function with the `count` registers of the running function from
    /// `first` on.
    ///
    /// This does not measure the stack. A built-in function that can lead to another one
    /// does it on the way there, see [`Vm::call_with`] and `protocol.rs`.
    #[inline(never)]
    pub(super) fn call_built_in(
        &mut self,
        function: &'static NativeSpec,
        kind: NativeKind,
        first: usize,
        count: usize,
    ) -> Result<Value, Raised> {
        let start = self.interpreter.base() + first;
        self.check_registers(start, start + count)?;
        self.call_native(function, kind, start, count, Keywords::None)
    }

    /// Only a damaged file passes a register without a value.
    fn check_arguments(&self, given: Given) -> Result<(), Raised> {
        let end = match given.keywords {
            Keywords::Named { names, first } => first + self.tuple(names).map_or(0, <[Value]>::len),
            Keywords::None | Keywords::Dict(_) => given.start + given.count,
        };
        self.check_registers(given.start, end)
    }

    #[inline]
    fn check_registers(&self, start: usize, end: usize) -> Result<(), Raised> {
        let arguments = self.interpreter.stack.get(start..end);
        if arguments.is_none_or(|arguments| arguments.contains(&Value::UNSET)) {
            return Err(Raised::unset());
        }
        Ok(())
    }
}
