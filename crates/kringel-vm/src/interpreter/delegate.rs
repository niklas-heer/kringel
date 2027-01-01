//! A suspended Send owns its delegate until completion or exception transfer.
//! Native children run above the delegating frame, including during throw and close.

use std::io::{self, Write};

use kringel_bytecode::{FunctionKind, Instruction};

use super::items::check_set;
use super::unwind::Transfer;
use super::{FrameKind, LinkedInstruction, ResumeResult};
use crate::error::{ErrorKind, Raised};
use crate::heap::{CoroutineWrapper, ExceptionObject, Generator, GeneratorState, TypeId};
use crate::native::Keywords;
use crate::types::Special;
use crate::types::generator::normalize_throw;
use crate::value::Value;
use crate::vm::Vm;

impl Vm {
    pub(super) fn coroutine_reuse() -> Raised {
        Raised::new(
            ErrorKind::RuntimeError,
            "cannot reuse already awaited coroutine",
        )
    }

    pub(super) fn prepare_delegate(&mut self, value: Value, mode: u16) -> Result<Value, Raised> {
        check_set(value)?;
        if self.type_of(value) == TypeId::COROUTINE {
            if mode == 0 {
                return Err(Raised::type_error(
                    "cannot 'yield from' a coroutine object in a non-coroutine generator",
                ));
            }
            if self.object::<Generator>(value)?.delegate_pc.is_some() {
                return Err(Raised::new(
                    ErrorKind::RuntimeError,
                    "coroutine is being awaited already",
                ));
            }
            return Ok(value);
        }
        if mode == 0 {
            return self.get_iter(value);
        }
        let Some(iterator) = self
            .call_special_in_registers(value, Special::Await, &[])?
            .into_option()
        else {
            let name = self.type_name(value);
            if matches!(mode, 2 | 3) {
                let method = if mode == 2 { "__aenter__" } else { "__aexit__" };
                return Err(Raised::type_error(format!(
                    "'async with' received an object from {method} that does not implement __await__: {name}"
                )));
            }
            return Err(Raised::type_error(format!(
                "object {name} can't be used in 'await' expression"
            )));
        };
        if self.type_of(iterator) == TypeId::COROUTINE {
            return Err(Raised::type_error("__await__() returned a coroutine"));
        }
        if !self.has_special(iterator, Special::Next) {
            return Err(Raised::type_error(format!(
                "__await__() returned non-iterator of type '{}'",
                self.type_name(iterator)
            )));
        }
        Ok(iterator)
    }

    fn native_delegate(&self, value: Value) -> Option<Value> {
        if self.heap.get::<Generator>(value).is_some() {
            Some(value)
        } else {
            self.heap
                .get::<CoroutineWrapper>(value)
                .map(|wrapper| wrapper.owner)
        }
    }

    fn running_owner(&self) -> Result<Value, Raised> {
        self.interpreter
            .running
            .last()
            .copied()
            .ok_or_else(Raised::unset)
    }

    /// The caller has saved the completion jump. A yield skips that jump.
    ///
    /// Keep both transitions out of the dispatch handlers and return errors
    /// before dispatch. The release stack probe in `tests/tail_calls.rs`
    /// caught a retained Rust frame per yield with the inline match arms.
    #[inline(never)]
    pub(super) fn send_delegate(
        &mut self,
        ins: Instruction,
        delegate: Value,
        sent: Value,
    ) -> Result<(), Raised> {
        check_set(delegate)?;
        check_set(sent)?;
        let frame = self.interpreter.frames.last().ok_or_else(Raised::unset)?;
        let pc = frame.code().index_before(frame.next);
        if frame.code().kind != FunctionKind::Coroutine
            && self.type_of(delegate) == TypeId::COROUTINE
        {
            return Err(Raised::type_error(
                "cannot 'yield from' a coroutine object in a non-coroutine generator",
            ));
        }
        let owner = self.running_owner()?;
        let g = self
            .heap
            .get_mut::<Generator>(owner)
            .ok_or_else(Raised::unset)?;
        g.delegate = delegate;
        g.delegate_pc = Some(pc);
        if let Some(child) = self.native_delegate(delegate) {
            match self.object::<Generator>(child)?.state {
                GeneratorState::Closed if self.type_of(child) == TypeId::COROUTINE => {
                    return Err(Self::coroutine_reuse());
                }
                GeneratorState::Closed => {
                    return self.finish_send(ins.a, ResumeResult::Returned(Value::NONE));
                }
                GeneratorState::Created if sent != Value::NONE => {
                    return Err(Raised::type_error(format!(
                        "can't send non-None value to a just-started {}",
                        self.type_name(child)
                    )));
                }
                _ => {}
            }
            self.activate(child, ins.a, FrameKind::Delegate, Some(sent))?;
            return Ok(());
        }
        let step = if sent == Value::NONE {
            self.step_in_registers(delegate)
        } else {
            let name = self.intern("send");
            self.get_attr_in_registers(delegate, name)
                .and_then(|method| self.call_values(method, None, &[sent], Keywords::None))
                .map(ResumeResult::Yielded)
        };
        let result = self.consume_return(step)?;
        self.finish_send(ins.a, result)
    }

    fn consume_return(
        &mut self,
        step: Result<ResumeResult, Raised>,
    ) -> Result<ResumeResult, Raised> {
        match step {
            Err(error) if self.is_error(&error, ErrorKind::StopIteration) => {
                let exc = self.materialize(error)?;
                Ok(ResumeResult::Returned(
                    self.object::<ExceptionObject>(exc)?.value,
                ))
            }
            other => other,
        }
    }

    #[inline(never)]
    pub(super) fn finish_send(&mut self, result: u16, step: ResumeResult) -> Result<(), Raised> {
        let owner = self.running_owner()?;
        let g = self
            .heap
            .get_mut::<Generator>(owner)
            .ok_or_else(Raised::unset)?;
        let has_handler = g.handled.iter().any(|&v| v != Value::NONE);
        if !g.handled.is_empty() {
            self.interpreter.handled.append(&mut g.handled);
        }
        if g.closing != Value::UNSET {
            let delegate = g.delegate;
            let exit = g.clear_delegate();
            return match step {
                ResumeResult::Returned(_) => {
                    if has_handler {
                        self.attach_context(exit);
                    }
                    Err(self.raise_object(exit))
                }
                ResumeResult::Yielded(_) => {
                    let child = self.native_delegate(delegate).unwrap_or(delegate);
                    Err(Raised::new(
                        ErrorKind::RuntimeError,
                        format!("{} ignored GeneratorExit", self.type_name(child)),
                    ))
                }
            };
        }
        let frame = self
            .interpreter
            .frames
            .last_mut()
            .ok_or_else(Raised::unset)?;
        let value = match step {
            ResumeResult::Yielded(value) => {
                frame.next = frame.next.wrapping_add(1);
                value
            }
            ResumeResult::Returned(value) => {
                g.clear_delegate();
                value
            }
        };
        check_set(value)?;
        let dest = frame.base.saturating_add(usize::from(result));
        self.interpreter.set_register(dest, value);
        Ok(())
    }

    pub(super) fn generator_exit(&self) -> Result<Value, Raised> {
        let args = self.heap.alloc_tuple(&[])?;
        Ok(self.alloc_as(ExceptionObject::new(args), TypeId::GENERATOR_EXIT))
    }

    /// Descend iteratively. Every parent waits at its completion jump, just
    /// as for a normal send. Only the leaf receives the injected exception.
    pub(super) fn forward_exception(
        &mut self,
        mut owner: Value,
        mut exc: Option<Value>,
        args: [Value; 3],
        mut after: *const LinkedInstruction,
    ) -> Transfer {
        let closing = exc.is_some_and(|e| self.is_instance(e, TypeId::GENERATOR_EXIT));
        let [kind, ..] = args;
        let mut fresh_exit = kind == Value::UNSET;
        let failure = loop {
            // A fresh GeneratorExit can see its caller, even when the
            // generator is suspended in a delegation with no local handler.
            if fresh_exit && let Some(exit) = exc {
                self.attach_context(exit);
            }
            let Some(g) = self.heap.get::<Generator>(owner) else {
                break Raised::unset();
            };
            let Some(pc) = g.delegate_pc else {
                let (Some(exc), Some(frame)) = (exc, self.interpreter.frames.last()) else {
                    break Raised::unset();
                };
                // An explicit throw chains only to the receiving handler.
                if !fresh_exit
                    && self
                        .interpreter
                        .handled
                        .iter()
                        .skip(frame.exception_base())
                        .any(|&v| v != Value::NONE)
                {
                    self.attach_context(exc);
                }
                break self.raise_object(exc);
            };
            let delegate = g.delegate;
            let Some(frame) = self.interpreter.frames.last_mut() else {
                break Raised::unset();
            };
            let code = frame.code();
            let Ok(index) = usize::try_from(pc) else {
                break Raised::unset();
            };
            let Some(send) = code.instructions.get(index) else {
                break Raised::unset();
            };
            let send = send.instruction();
            after = code
                .instructions
                .as_ptr()
                .wrapping_add(index.saturating_add(1));
            frame.next = after;
            let Some(child) = self.native_delegate(delegate) else {
                return self.forward_iterator(delegate, exc, args, send, after);
            };
            // The constructor may itself resume or close the child. Check
            // its state again after normalization, before moving its frame.
            if exc.is_none()
                && self
                    .heap
                    .get::<Generator>(child)
                    .is_some_and(|g| g.delegate_pc.is_none())
            {
                exc = match normalize_throw(self, args) {
                    Ok(value) => Some(value),
                    Err(error) => break error,
                };
            }
            if self
                .heap
                .get::<Generator>(child)
                .is_some_and(|g| g.state == GeneratorState::Closed)
            {
                if !closing && self.type_of(child) == TypeId::COROUTINE {
                    break Self::coroutine_reuse();
                }
                let Some(exc) = exc else {
                    break Raised::unset();
                };
                let error = self.raise_object(exc);
                return self.finish_forward(Err(error), send, after);
            }
            if closing {
                let (Some(parent), Some(exit)) = (self.heap.get_mut::<Generator>(owner), exc)
                else {
                    break Raised::unset();
                };
                parent.closing = exit;
                exc = match self.generator_exit() {
                    Ok(exit) => Some(exit),
                    Err(error) => break error,
                };
                fresh_exit = true;
            }
            after = match self.activate(child, send.a, FrameKind::Delegate, None) {
                Ok(next) => next,
                Err(error) => break error,
            };
            owner = child;
        };
        self.unwind(failure, after, false)
    }

    fn forward_iterator(
        &mut self,
        delegate: Value,
        exc: Option<Value>,
        args: [Value; 3],
        send: Instruction,
        after: *const LinkedInstruction,
    ) -> Transfer {
        // Only GeneratorExit is constructed before looking up the method.
        let original = exc.map(|exit| self.raise_object(exit));
        let closing = original.is_some();
        let name = self.intern(if closing { "close" } else { "throw" });
        let method = match self.find_attr_in_registers(delegate, name) {
            Ok(found) => found.into_option(),
            Err(Raised::Stopped) => return Transfer::Escaped(Raised::Stopped),
            Err(error) if closing => {
                // A failed close lookup is unraisable. A failing close call
                // below instead replaces the exception in the delegator.
                let error = self.run_error(error);
                if matches!(error, crate::error::RunError::Stopped) {
                    return Transfer::Escaped(Raised::Stopped);
                }
                let _ = writeln!(io::stderr(), "Exception ignored looking up close: {error}");
                None
            }
            Err(error) => return self.reject_forward(error, after, send.c),
        };
        let Some(method) = method else {
            let error = match original {
                Some(error) => error,
                None => match normalize_throw(self, args) {
                    Ok(value) => self.raise_object(value),
                    Err(error) => return self.reject_forward(error, after, send.c),
                },
            };
            return self.unwind(error, after, false);
        };
        if let Some(original) = original {
            let error = self
                .call_values(method, None, &[], Keywords::None)
                .err()
                .unwrap_or(original);
            return self.unwind(error, after, false);
        }
        let count = args.iter().take_while(|&&v| v != Value::UNSET).count();
        let given = args.get(..count).unwrap_or_default();
        let step = self
            .call_values(method, None, given, Keywords::None)
            .map(ResumeResult::Yielded);
        self.finish_forward(step, send, after)
    }

    // A failed throw lookup or invalid arguments leave the delegator at
    // the same suspended yield. Its caller receives the error instead.
    fn reject_forward(
        &mut self,
        error: Raised,
        after: *const LinkedInstruction,
        send_reg: u16,
    ) -> Transfer {
        match self.suspend_generator(after.wrapping_add(2), send_reg) {
            Err(error) => Transfer::Escaped(error),
            Ok(frame) if frame.kind.is_entry() => Transfer::Escaped(error),
            Ok(_) => match self.interpreter.frames.last() {
                Some(caller) => self.unwind(error, caller.next, false),
                None => Transfer::Escaped(error),
            },
        }
    }

    fn finish_forward(
        &mut self,
        step: Result<ResumeResult, Raised>,
        send: Instruction,
        after: *const LinkedInstruction,
    ) -> Transfer {
        match self
            .consume_return(step)
            .and_then(|step| self.finish_send(send.a, step))
        {
            Ok(()) => Transfer::Caught,
            Err(error) => self.unwind(error, after, false),
        }
    }
}
