//! Handled exceptions and transfers to a handler or the nearest Rust entry.

use kringel_bytecode::{ExceptionHandler, FunctionKind, Op};

use super::items::check_set;
use super::{Code, Interpreter, LinkedInstruction};
use crate::error::{ErrorKind, Raised};
use crate::heap::{ExceptionObject, Generator, Traceback, Type, TypeId};
use crate::value::Value;
use crate::vm::Vm;

pub(super) enum Transfer {
    Caught,
    Escaped(Raised),
}

fn invalid_depth() -> Raised {
    Raised::new(ErrorKind::RuntimeError, "invalid exception stack depth")
}

impl Interpreter {
    #[inline]
    pub(super) fn exception_depth(&self) -> u32 {
        // push_exception bounds the total as well as each frame's share.
        u32::try_from(self.handled.len()).unwrap_or(u32::MAX)
    }

    pub(super) fn push_exception(&mut self, value: Value) -> Result<(), Raised> {
        let frame = self.frames.last().ok_or_else(invalid_depth)?;
        let depth = self.handled.len().saturating_sub(frame.exception_base());
        if depth >= frame.code().instructions.len() || self.exception_depth() == u32::MAX {
            return Err(invalid_depth());
        }
        self.memory.reserve(&mut self.handled, 1)?;
        self.handled.push(value);
        Ok(())
    }

    pub(super) fn pop_exception(&mut self) -> Result<Value, Raised> {
        let frame = self.frames.last().ok_or_else(invalid_depth)?;
        if self.handled.len() <= frame.exception_base() {
            return Err(invalid_depth());
        }
        self.handled.pop().ok_or_else(invalid_depth)
    }

    fn catch(&mut self, handler: ExceptionHandler, exc: Value) -> Result<(), Raised> {
        let frame = self.frames.last().ok_or_else(invalid_depth)?;
        let keep = frame
            .exception_base()
            .saturating_add(usize::from(handler.keep));
        if keep > self.handled.len() {
            return Err(invalid_depth());
        }
        self.handled.truncate(keep);
        self.push_exception(exc)?;
        let frame = self.frames.last_mut().ok_or_else(invalid_depth)?;
        frame.next = frame
            .code()
            .instructions
            .as_ptr()
            .wrapping_add(usize::try_from(handler.target).map_err(|_| invalid_depth())?);
        let register = frame.base.saturating_add(usize::from(handler.exc));
        self.set_register(register, exc);
        Ok(())
    }
}

impl Code {
    pub(super) fn handler(&self, index: u32) -> Option<ExceptionHandler> {
        let end = self.handlers.partition_point(|h| h.start <= index);
        self.handlers
            .get(end.checked_sub(1)?)
            .copied()
            .filter(|h| index < h.end)
    }

    fn failure_index(&self, after: *const LinkedInstruction) -> u32 {
        let index = self.index_before(after);
        if self
            .instructions
            .get(usize::try_from(index).unwrap_or(usize::MAX))
            .is_some_and(|ins| ins.instruction().op == Op::KeywordNames)
        {
            index.saturating_sub(1)
        } else {
            index
        }
    }
}

impl Vm {
    fn exception_type(&self, value: Value) -> Option<TypeId> {
        let id = self.heap.get::<Type>(value)?.id;
        self.is_subclass(id, TypeId::BASE_EXCEPTION).then_some(id)
    }

    pub(super) fn check_exception(&mut self, exc: Value, classes: Value) -> Result<Value, Raised> {
        check_set(exc)?;
        check_set(classes)?;
        if self.heap.get::<ExceptionObject>(exc).is_none() {
            return Err(Raised::type_error("expected an exception"));
        }
        if let Some(tuple) = self.tuple(classes) {
            self.charge_items(tuple.len())?;
        }
        let mut matched = false;
        // Python validates the entire tuple even when its first member matches.
        for &class in self
            .tuple(classes)
            .unwrap_or_else(|| std::slice::from_ref(&classes))
        {
            let id = self.exception_type(class).ok_or_else(|| {
                Raised::type_error(
                    "catching classes that do not inherit from BaseException is not allowed",
                )
            })?;
            matched |= self.is_instance(exc, id);
        }
        Ok(Value::bool(matched))
    }

    fn normalize_exception(&mut self, value: Value, message: &str) -> Result<Value, Raised> {
        check_set(value)?;
        if self.heap.get::<ExceptionObject>(value).is_some() {
            return Ok(value);
        }
        if self.exception_type(value).is_none() {
            return Err(Raised::type_error(message));
        }
        let instance = self.call(value, &[])?;
        if self.heap.get::<ExceptionObject>(instance).is_none() {
            let name = self.type_name(instance).to_owned();
            let class = self.repr(value)?;
            return Err(Raised::type_error(format!(
                "calling {} should have returned an instance of BaseException, not '{}'",
                crate::types::str::read(self, class)?.as_str(),
                name
            )));
        }
        Ok(instance)
    }

    pub(super) fn explicit_raise(
        &mut self,
        value: Value,
        cause: Option<Value>,
    ) -> Result<Value, Raised> {
        if let Some(cause) = cause {
            check_set(cause)?;
        }
        let exc = self.normalize_exception(value, "exceptions must derive from BaseException")?;
        if let Some(cause) = cause {
            let cause = if cause == Value::NONE {
                cause
            } else {
                self.with_roots(&[exc], |vm| {
                    vm.normalize_exception(cause, "exception causes must derive from BaseException")
                })?
            };
            let object = self.object_mut::<ExceptionObject>(exc)?;
            object.cause = cause;
            object.suppress_context = true;
        }
        self.attach_context(exc);
        Ok(exc)
    }

    pub(super) fn reraise(&mut self, pop: bool) -> Result<Value, Raised> {
        let exc = if pop {
            self.interpreter.pop_exception()?
        } else {
            self.active_error()
        };
        if exc == Value::NONE {
            return Err(Raised::new(
                ErrorKind::RuntimeError,
                "No active exception to reraise",
            ));
        }
        Ok(exc)
    }

    /// Materialize while the active context is visible. No Python code or
    /// collection runs until a handler or a rooted failure owns the value.
    #[cold]
    #[inline(never)]
    pub(super) fn unwind(
        &mut self,
        error: Raised,
        after: *const LinkedInstruction,
        mut reraised: bool,
    ) -> Transfer {
        if matches!(error, Raised::Stopped) {
            return Transfer::Escaped(error);
        }
        let mut exc = match self.materialize(error) {
            Ok(exc) => exc,
            Err(error) => return self.escape_entry(error),
        };
        let mut after = Some(after);
        while let Some(frame) = self.interpreter.frames.last() {
            let code = frame.code();
            let instruction = code.failure_index(after.take().unwrap_or(frame.next));
            // The fast property path pushes a Python frame directly. On
            // failure its caller still holds the original receiver and site.
            if self.is_instance(exc, TypeId::ATTRIBUTE_ERROR)
                && let Ok(index) = usize::try_from(instruction)
                && let Some(ins) = code.instructions.get(index).map(|op| op.instruction())
                && matches!(ins.op, Op::GetAttr | Op::LoadMethod)
                && let Some(site) = code.sites.get(usize::from(ins.c))
            {
                let object = self
                    .interpreter
                    .register(frame.base.saturating_add(usize::from(ins.b)));
                let name = match self.symbol_value(site.name) {
                    Ok(name) => name,
                    Err(error) => return self.escape_entry(error),
                };
                if let Some(error) = self.heap.get_mut::<ExceptionObject>(exc) {
                    error.fill_lookup_details(object, name);
                }
            }
            let kind = frame.kind;
            let coroutine = code.kind == FunctionKind::Coroutine;
            let handler = code.handler(instruction);
            let code_id = code.id;
            if kind.is_generator()
                && let Some(&owner) = self.interpreter.running.last()
                && let Some(g) = self.heap.get_mut::<Generator>(owner)
                && g.delegate_pc == Some(instruction)
            {
                let has_handler = g.handled.iter().any(|&v| v != Value::NONE);
                self.interpreter.handled.append(&mut g.handled);
                let closing = g.clear_delegate();
                if closing != Value::UNSET && self.is_instance(exc, TypeId::GENERATOR_EXIT) {
                    exc = closing;
                }
                if has_handler {
                    self.attach_context(exc);
                }
            }
            if !reraised && let Some(object) = self.heap.get::<ExceptionObject>(exc) {
                let traceback = match self.heap.try_alloc(Traceback {
                    code: code_id,
                    instruction,
                    next: object.traceback,
                }) {
                    Ok(value) => value,
                    Err(error) => return Transfer::Escaped(error),
                };
                if let Some(object) = self.heap.get_mut::<ExceptionObject>(exc) {
                    object.traceback = traceback;
                }
            }
            reraised = false;
            if let Some(handler) = handler {
                if let Err(error) = self.charge_step() {
                    return Transfer::Escaped(error);
                }
                return match self.interpreter.catch(handler, exc) {
                    Ok(()) => Transfer::Caught,
                    Err(error) => self.escape_entry(error),
                };
            }
            self.interpreter.pop_frame();
            if kind.is_generator() {
                self.release_running();
                if self.is_instance(exc, TypeId::STOP_ITERATION) {
                    let message = if coroutine {
                        "coroutine raised StopIteration"
                    } else {
                        "generator raised StopIteration"
                    };
                    let failure = Raised::new(ErrorKind::RuntimeError, message);
                    let converted = match self.materialize(failure) {
                        Ok(value) => value,
                        Err(error) if kind.is_entry() => return Transfer::Escaped(error),
                        Err(error) => return self.escape_entry(error),
                    };
                    if let Some(object) = self.heap.get_mut::<ExceptionObject>(converted) {
                        object.cause = exc;
                        object.context = exc;
                        object.suppress_context = true;
                    }
                    exc = converted;
                }
            }
            if kind.is_entry() {
                break;
            }
        }
        Transfer::Escaped(self.raise_object(exc))
    }

    fn escape_entry(&mut self, error: Raised) -> Transfer {
        while let Some(frame) = self.interpreter.pop_frame() {
            if frame.kind.is_generator() {
                self.release_running();
            }
            if frame.kind.is_entry() {
                break;
            }
        }
        Transfer::Escaped(error)
    }
}
