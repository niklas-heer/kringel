//! Transfer one generator between its heap object and the running stack.

use std::ptr;

use super::unwind::Transfer;
use super::{Code, Frame, FrameKind, LinkedInstruction};
use crate::error::{ErrorKind, Raised};
use crate::heap::{ExceptionObject, Generator, GeneratorState, Traceback, TypeId};
use crate::value::Value;
use crate::vm::Vm;

#[derive(Clone, Copy)]
pub enum ResumeInput {
    Send(Value),
    /// None defers construction while forwarding the original arguments.
    Throw(Option<Value>, [Value; 3]),
    Close,
}

#[derive(Clone, Copy)]
pub enum ResumeResult {
    Yielded(Value),
    Returned(Value),
}

impl Vm {
    pub(super) fn new_generator(
        &mut self,
        function: Value,
        code: &Code,
        base: usize,
    ) -> Result<Value, Raised> {
        let end = base.saturating_add(usize::from(code.registers));
        let slots = self
            .interpreter
            .stack
            .get_mut(base..end)
            .ok_or_else(Raised::unset)?;
        // The heap counts the saved registers with the generator. Check the
        // allocation against the same limit before clearing the live slots.
        let mut registers = Vec::new();
        self.interpreter
            .memory
            .reserve(&mut registers, slots.len())?;
        let bytes = registers.capacity().saturating_mul(size_of::<Value>());
        registers.extend_from_slice(slots);
        let registers = registers.into_boxed_slice();
        self.interpreter.memory.release(bytes);
        let id = if code.kind == kringel_bytecode::FunctionKind::Coroutine {
            TypeId::COROUTINE
        } else {
            TypeId::GENERATOR
        };
        let owner = self.heap.try_alloc_generator(
            Generator {
                function,
                code: code.id,
                pc: 0,
                send_reg: 0,
                registers,
                handled: Vec::new(),
                locals: Value::UNSET,
                delegate: Value::UNSET,
                delegate_pc: None,
                closing: Value::UNSET,
                state: GeneratorState::Created,
                needs_cleanup: false,
                finalized: false,
            },
            id,
        )?;
        slots.fill(Value::UNSET);
        Ok(owner)
    }

    /// Check every limit before moving values or changing the owner's state.
    pub(super) fn activate(
        &mut self,
        owner: Value,
        result: u16,
        kind: FrameKind,
        sent: Option<Value>,
    ) -> Result<*const LinkedInstruction, Raised> {
        let limit = self.recursion_limit();
        let coroutine = self.type_of(owner) == TypeId::COROUTINE;
        let g = self
            .heap
            .get_mut::<Generator>(owner)
            .ok_or_else(Raised::unset)?;
        if g.state == GeneratorState::Running {
            let name = if coroutine { "coroutine" } else { "generator" };
            return Err(Raised::value_error(format!("{name} already executing")));
        }
        let stack = &mut self.interpreter;
        if stack.frames.len() >= limit {
            return Err(Raised::recursion_error());
        }
        let exc_base = stack.exception_depth();
        let count = u32::try_from(g.handled.len()).map_err(|_| Raised::memory_error())?;
        exc_base
            .checked_add(count)
            .ok_or_else(Raised::memory_error)?;
        let base = if kind.is_entry() {
            stack.stack_end()
        } else {
            stack.end_of_running_frame()
        };
        let code = stack.code(g.code).ok_or_else(Raised::unset)?;
        let pc = usize::try_from(g.pc).map_err(|_| Raised::unset())?;
        code.instructions.get(pc).ok_or_else(Raised::unset)?;
        let next = code.instructions.as_ptr().wrapping_add(pc);
        let frame = Frame {
            next,
            code: ptr::from_ref(code),
            base,
            result,
            exc_base,
            kind,
        };
        let end = frame.end();
        // Reserve even deferred handlers now. The child pops back to this
        // exception depth before finish_send or unwind restores the parent.
        stack.reserve_frame()?;
        if stack.running.len() == stack.running.capacity() {
            stack.memory.reserve(&mut stack.running, 1)?;
        }
        if !g.handled.is_empty() {
            stack.memory.reserve(&mut stack.handled, g.handled.len())?;
        }
        if g.locals != Value::UNSET {
            stack.memory.reserve(&mut stack.local_maps, 1)?;
        }
        stack.make_room(end)?;
        let slots = stack.stack.get_mut(base..end).ok_or_else(Raised::unset)?;
        slots.copy_from_slice(&g.registers);
        if g.state == GeneratorState::Suspended
            && let Some(value) = sent
        {
            *slots
                .get_mut(usize::from(g.send_reg))
                .ok_or_else(Raised::unset)? = value;
        }
        g.registers.fill(Value::UNSET);
        // Forwarding throw or close does not resume a delegator's handlers
        // until its child yields, returns or propagates an exception.
        if sent.is_some() || g.delegate_pc.is_none() {
            stack.handled.append(&mut g.handled);
        }
        stack.running.push(owner);
        stack.frames.push(frame);
        if g.locals != Value::UNSET {
            stack.local_maps.push((stack.frames.len(), g.locals));
            g.locals = Value::UNSET;
        }
        g.state = GeneratorState::Running;
        Ok(next)
    }

    /// `ForIter` continues in the same dispatch loop.
    pub(super) fn enter_generator_loop(
        &mut self,
        owner: Value,
        result: u16,
    ) -> Result<bool, Raised> {
        if self.object::<Generator>(owner)?.state == GeneratorState::Closed {
            return Ok(false);
        }
        self.activate(owner, result, FrameKind::Generator, Some(Value::NONE))?;
        Ok(true)
    }

    pub(super) fn suspend_generator(
        &mut self,
        after: *const LinkedInstruction,
        send_reg: u16,
    ) -> Result<Frame, Raised> {
        let stack = &mut self.interpreter;
        let frame = stack.frames.last().ok_or_else(Raised::unset)?;
        let owner = *stack.running.last().ok_or_else(Raised::unset)?;
        let g = self
            .heap
            .get_mut::<Generator>(owner)
            .ok_or_else(Raised::unset)?;
        let index = frame.code().index_before(after);
        let regs = stack
            .stack
            .get_mut(frame.base..frame.end())
            .ok_or_else(Raised::unset)?;
        let count = stack.handled.len().saturating_sub(frame.exception_base());
        let old_capacity = g.handled.capacity();
        if count > old_capacity.saturating_sub(g.handled.len()) {
            stack.memory.reserve(&mut g.handled, count)?;
        }
        g.registers.copy_from_slice(regs);
        regs.fill(Value::UNSET);
        g.handled
            .extend(stack.handled.drain(frame.exception_base()..));
        g.pc = index.saturating_add(1);
        g.send_reg = send_reg;
        g.locals = stack.local_mapping().unwrap_or(Value::UNSET);
        g.state = GeneratorState::Suspended;
        g.needs_cleanup = !g.handled.is_empty() || frame.code().handler(index).is_some();
        let extra = g.handled.capacity().saturating_sub(old_capacity);
        if extra != 0 {
            let bytes = extra.saturating_mul(size_of::<Value>());
            stack.memory.transfer(bytes);
            self.heap.grew(bytes);
        }
        stack.running.pop();
        stack.pop_frame().ok_or_else(Raised::unset)
    }

    pub(super) fn release_running(&mut self) {
        if let Some(owner) = self.interpreter.running.pop() {
            self.heap.release_generator(owner);
        }
    }

    pub(crate) fn abandon_to(&mut self, depth: usize) {
        while self.interpreter.depth() > depth {
            if self
                .interpreter
                .pop_frame()
                .is_some_and(|frame| frame.kind.is_generator())
            {
                self.release_running();
            }
        }
    }

    pub(crate) fn resume(
        &mut self,
        owner: Value,
        input: ResumeInput,
    ) -> Result<ResumeResult, Raised> {
        let g = self.object::<Generator>(owner)?;
        let name = self.type_name(owner);
        match (g.state, input) {
            (GeneratorState::Closed, ResumeInput::Close) => {
                return Ok(ResumeResult::Returned(Value::NONE));
            }
            (GeneratorState::Closed, _) if self.type_of(owner) == TypeId::COROUTINE => {
                return Err(Self::coroutine_reuse());
            }
            (GeneratorState::Running, _) => {
                return Err(Raised::value_error(format!("{name} already executing")));
            }
            (GeneratorState::Closed, ResumeInput::Throw(exc, _)) => {
                return Err(self.raise_object(exc.ok_or_else(Raised::unset)?));
            }
            (GeneratorState::Closed, _) => return Ok(ResumeResult::Returned(Value::NONE)),
            (GeneratorState::Created, ResumeInput::Send(v)) if v != Value::NONE => {
                return Err(Raised::type_error(format!(
                    "can't send non-None value to a just-started {name}",
                )));
            }
            (GeneratorState::Created, ResumeInput::Close) => {
                self.heap.release_generator(owner);
                return Ok(ResumeResult::Returned(Value::NONE));
            }
            (GeneratorState::Created, ResumeInput::Throw(exc, _)) => {
                let exc = exc.ok_or_else(Raised::unset)?;
                let code = g.code;
                let next = self.object::<ExceptionObject>(exc)?.traceback;
                let tb = self.heap.try_alloc(Traceback {
                    code,
                    instruction: 0,
                    next,
                })?;
                self.object_mut::<ExceptionObject>(exc)?.traceback = tb;
                self.heap.release_generator(owner);
                return Err(self.raise_object(exc));
            }
            _ => {}
        }
        self.with_stack(|vm| {
            let depth = vm.interpreter.depth();
            let result = vm.run_generator(owner, input);
            vm.abandon_to(depth);
            result
        })
    }

    fn run_generator(&mut self, owner: Value, input: ResumeInput) -> Result<ResumeResult, Raised> {
        let closing = matches!(input, ResumeInput::Close);
        let (sent, exc, args) = match input {
            ResumeInput::Send(value) => (Some(value), None, [Value::UNSET; 3]),
            ResumeInput::Throw(exc, args) => (None, exc, args),
            ResumeInput::Close => (None, Some(self.generator_exit()?), [Value::UNSET; 3]),
        };
        let after = self.activate(owner, 0, FrameKind::GeneratorEntry, sent)?;
        let result = if sent.is_some() {
            self.execute()
        } else {
            match self.forward_exception(owner, exc, args, after) {
                Transfer::Caught => self.execute(),
                Transfer::Escaped(error) => Err(error),
            }
        };
        match result {
            Err(error) if closing && self.is_error(&error, ErrorKind::GeneratorExit) => {
                Ok(ResumeResult::Returned(Value::NONE))
            }
            Err(error) => Err(error),
            Ok(value) if self.object::<Generator>(owner)?.state == GeneratorState::Suspended => {
                if closing {
                    Err(Raised::new(
                        ErrorKind::RuntimeError,
                        format!("{} ignored GeneratorExit", self.type_name(owner)),
                    ))
                } else {
                    Ok(ResumeResult::Yielded(value))
                }
            }
            Ok(value) => Ok(ResumeResult::Returned(value)),
        }
    }
}
