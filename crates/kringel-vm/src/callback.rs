//! Reentry from a Rust callback shares the active Python stack and budget.

mod adapters;
#[cfg(test)]
mod tests;

use std::fmt;

use crate::convert::ConvertError;
use crate::error::Raised;
use crate::heap::HostFunction;
use crate::native::Keywords;
use crate::value::Value;
use crate::{Arguments, ErrorKind, FromPython, Handle, HostError, IntoPython, Vm};
pub use adapters::{Fallible, Infallible};

/// A callback can return a new error, or use `?` to propagate a Python exception.
/// The original exception stays alive without running its formatting methods.
#[derive(Debug)]
pub struct CallbackError(Failure);

#[derive(Debug)]
enum Failure {
    Python(Handle),
    New(ErrorKind, String),
    Stopped,
}

impl CallbackError {
    /// Raise a Python `ValueError` when the callback returns.
    #[must_use]
    pub fn value_error(message: impl Into<String>) -> Self {
        Self(Failure::New(ErrorKind::ValueError, message.into()))
    }

    /// Raise a Python `RuntimeError` when the callback returns.
    #[must_use]
    pub fn runtime_error(message: impl Into<String>) -> Self {
        Self(Failure::New(ErrorKind::RuntimeError, message.into()))
    }

    #[cold]
    const fn host_kind(error: &HostError) -> ErrorKind {
        match error {
            HostError::Conversion(e) if e.is_overflow() => ErrorKind::OverflowError,
            HostError::Conversion(_) | HostError::DuplicateKeyword(_) => ErrorKind::TypeError,
            HostError::UnknownGlobal(_) => ErrorKind::NameError,
            HostError::InvalidHandle | HostError::Registration(_) | HostError::Run(_) => {
                ErrorKind::RuntimeError
            }
        }
    }

    #[cold]
    fn host(error: &HostError) -> Self {
        Self(Failure::New(Self::host_kind(error), error.to_string()))
    }

    #[cold]
    fn capture(vm: &mut Vm, error: Raised) -> Self {
        let saved = vm.materialize(error).and_then(|value| {
            let interpreter = &mut vm.interpreter;
            interpreter.handles.insert(value, &mut interpreter.memory)
        });
        Self(match saved {
            Ok(handle) => Failure::Python(handle),
            Err(Raised::Stopped) => Failure::Stopped,
            Err(Raised::Error(_)) => Failure::New(ErrorKind::MemoryError, String::new()),
        })
    }

    #[cold]
    fn raise(self, vm: &mut Vm) -> Raised {
        match self.0 {
            Failure::Python(handle) => vm.interpreter.handles.resolve(&handle).map_or_else(
                |_| {
                    Raised::new(
                        ErrorKind::RuntimeError,
                        "exception belongs to another engine",
                    )
                },
                |value| vm.raise_object(value),
            ),
            Failure::New(kind, message) => Raised::new(kind, message),
            // A callback can store an error and return it on a later invocation.
            // A previous cancellation must not interrupt that new entry.
            Failure::Stopped if vm.check_stop().is_err() => Raised::Stopped,
            Failure::Stopped => {
                Raised::new(ErrorKind::RuntimeError, "the earlier call was stopped")
            }
        }
    }
}

impl fmt::Display for CallbackError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Failure::Python(_) => out.write_str("Python raised an exception"),
            Failure::New(kind, message) => write!(out, "{}: {message}", kind.class_name()),
            Failure::Stopped => out.write_str("the program was stopped"),
        }
    }
}

impl std::error::Error for CallbackError {}

/// Access to the current engine for the duration of a Rust callback.
/// Nested calls share exception handlers, cancellation and limits.
///
/// The context cannot outlive its callback.
///
/// ```compile_fail
/// use kringel_vm::Context;
/// fn keep<'vm>(ctx: &mut Context<'vm>, saved: &mut Option<&'vm mut Context<'vm>>) {
///     *saved = Some(ctx);
/// }
/// ```
///
/// Move an idle engine between threads. A callback runs on the thread
/// that entered Python, even when using scoped threads.
///
/// ```compile_fail,E0277
/// use kringel_vm::Context;
/// fn move_callback(ctx: &mut Context<'_>) {
///     std::thread::scope(|scope| {
///         scope.spawn(move || ctx.call::<()>("work", ()));
///     });
/// }
/// ```
pub struct Context<'a> {
    vm: &'a mut Vm,
    _thread: std::marker::PhantomData<*mut ()>,
}

impl<'vm> Context<'vm> {
    const fn new(vm: &'vm mut Vm) -> Self {
        Self {
            vm,
            _thread: std::marker::PhantomData,
        }
    }

    /// Check for cancellation during a long Rust operation.
    ///
    /// # Errors
    ///
    /// Returns an error if the enclosing operation must stop.
    pub fn check_stop(&self) -> Result<(), CallbackError> {
        self.vm
            .check_stop()
            .map_err(|_| CallbackError(Failure::Stopped))
    }

    /// Call a global by name, as with [`crate::Engine::call`].
    ///
    /// # Errors
    ///
    /// Propagates Python exceptions, argument and result errors and stops.
    pub fn call<R: FromPython>(
        &mut self,
        name: &str,
        args: impl Arguments,
    ) -> Result<R, CallbackError> {
        self.call_kw(name, args, std::iter::empty::<(&str, ())>())
    }

    /// Call a retained object.
    ///
    /// # Errors
    ///
    /// As for [`Self::call`]. Rejects handles from other engines.
    pub fn call_handle<R: FromPython>(
        &mut self,
        handle: &Handle,
        args: impl Arguments,
    ) -> Result<R, CallbackError> {
        self.call_handle_kw(handle, args, std::iter::empty::<(&str, ())>())
    }

    /// Call a global with additional keyword arguments.
    ///
    /// # Errors
    ///
    /// As for [`Self::call`]. Rejects repeated keyword names.
    pub fn call_kw<'a, R: FromPython>(
        &mut self,
        name: &str,
        args: impl Arguments,
        keywords: impl IntoIterator<Item = (&'a str, impl IntoPython)>,
    ) -> Result<R, CallbackError> {
        self.check_stop()?;
        let callee = self
            .vm
            .host_global(name)
            .map_err(|error| CallbackError::host(&error))?;
        self.invoke(callee, args, keywords)
    }

    /// Call a retained object with additional keyword arguments.
    ///
    /// # Errors
    ///
    /// As for [`Self::call_kw`]. Rejects handles from other engines.
    pub fn call_handle_kw<'a, R: FromPython>(
        &mut self,
        handle: &Handle,
        args: impl Arguments,
        keywords: impl IntoIterator<Item = (&'a str, impl IntoPython)>,
    ) -> Result<R, CallbackError> {
        self.check_stop()?;
        let callee = self
            .vm
            .interpreter
            .handles
            .resolve(handle)
            .map_err(|error| CallbackError::host(&error))?;
        self.invoke(callee, args, keywords)
    }

    fn invoke<'a, R: FromPython>(
        &mut self,
        callee: Value,
        args: impl Arguments,
        keywords: impl IntoIterator<Item = (&'a str, impl IntoPython)>,
    ) -> Result<R, CallbackError> {
        self.vm
            .with_reserved_registers(1, &[], |vm, slot| {
                match vm.invoke(callee, args, keywords, slot) {
                    Ok(result) => Ok(result),
                    Err(ConvertError::Raised(error)) => Err(CallbackError::capture(vm, error)),
                    Err(ConvertError::Host(error)) => Err(CallbackError::host(&error)),
                }
            })
            .map_err(|error| CallbackError::capture(self.vm, error))?
    }
}

type Body = dyn FnMut(&mut Vm, &[Value]) -> Result<Value, Raised> + Send;

// Only the adapters below can construct this slot. A closure owns host data
// and handles. The collector traces the latter through the engine's root table.
pub struct CallbackSlot(Option<Box<Body>>);

/// A type-erased callback, before its module has been installed.
pub struct Callback {
    arity: usize,
    slot: CallbackSlot,
}

impl Callback {
    pub(crate) fn install(
        self,
        vm: &Vm,
        module: &str,
        name: &str,
        params: Option<&[&str]>,
    ) -> Result<Value, Raised> {
        let names = match params {
            Some(params) => {
                let items = params
                    .iter()
                    .map(|name| vm.heap.alloc_str(name))
                    .collect::<Result<Vec<_>, _>>()?;
                vm.heap.alloc_tuple(&items)?
            }
            None => Value::NONE,
        };
        vm.heap.try_alloc(HostFunction {
            name: vm.heap.alloc_str(name)?,
            module: vm.heap.alloc_str(module)?,
            names,
            arity: self.arity,
            callback: self.slot,
        })
    }
}

impl Vm {
    pub(crate) fn call_host_function(
        &mut self,
        callee: Value,
        start: usize,
        count: usize,
        keywords: Keywords,
    ) -> Result<Value, Raised> {
        self.check_stop()?;
        let mut args = [Value::UNSET; 4];
        let function = self.object::<HostFunction>(callee)?;
        let args = args.get_mut(..function.arity).ok_or_else(Raised::unset)?;
        let positional = args
            .get_mut(..count)
            .ok_or_else(|| Raised::type_error("too many positional arguments"))?;
        for (index, item) in positional.iter_mut().enumerate() {
            *item = self.interpreter.register(start.saturating_add(index));
            if *item == Value::UNSET {
                return Err(Raised::unset());
            }
        }
        let mut offset = 0;
        while let Some((key, value, next)) = keywords.next(self, offset) {
            let name = self
                .heap
                .str(key)
                .ok_or_else(|| Raised::type_error("keywords must be strings"))?
                .as_str();
            let target = self.tuple(function.names).and_then(|names| {
                names
                    .iter()
                    .position(|&n| self.heap.str(n).is_some_and(|s| s.as_str() == name))
            });
            let slot = target
                .and_then(|index| args.get_mut(index))
                .ok_or_else(|| {
                    Raised::type_error(format!("unexpected keyword argument '{name}'"))
                })?;
            if *slot != Value::UNSET {
                return Err(Raised::type_error(format!(
                    "multiple values for argument '{name}'"
                )));
            }
            *slot = value;
            offset = next;
        }
        if let Some(index) = args.iter().position(|&value| value == Value::UNSET) {
            return Err(Raised::type_error(format!(
                "missing argument at position {index}"
            )));
        }
        // Keep the callable and arguments alive even when a nested call
        // clears its module or grows the stack. Never borrow the heap across it.
        self.with_registers(1, &[callee], |vm, _| {
            vm.with_registers(args.len(), args, |vm, _| vm.invoke_callback(callee, args))
        })
    }

    fn invoke_callback(&mut self, callee: Value, args: &[Value]) -> Result<Value, Raised> {
        use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
        let mut callback = self
            .object_mut::<HostFunction>(callee)?
            .callback
            .0
            .take()
            .ok_or_else(|| {
                Raised::new(ErrorKind::RuntimeError, "Rust callback is already running")
            })?;
        // Restore the closure before propagating a panic to an unwinding host.
        let result = catch_unwind(AssertUnwindSafe(|| callback(self, args)));
        self.object_mut::<HostFunction>(callee)?.callback.0 = Some(callback);
        let value = result.unwrap_or_else(|panic| resume_unwind(panic));
        self.check_stop()?;
        value
    }
}

impl crate::Module {
    /// Add a positional Rust function with up to four owned arguments.
    ///
    /// # Errors
    ///
    /// Rejects an empty, reserved or duplicate member name.
    pub fn function<A>(
        &mut self,
        name: &str,
        function: impl Infallible<A>,
    ) -> Result<(), HostError> {
        let callback = function.wrap();
        self.add(name, move |vm, module, member| {
            Ok(callback.install(vm, module, member, None)?)
        })
    }

    /// Add a Rust function that can call Python and raise exceptions.
    /// The copied parameter names accept positional or keyword arguments.
    /// The callback must leave room on the Rust stack for any nested calls.
    ///
    /// # Errors
    ///
    /// Rejects invalid member names, an incorrect parameter count and empty
    /// or duplicate parameter names.
    pub fn try_function<A>(
        &mut self,
        name: &str,
        parameters: &[&str],
        function: impl Fallible<A>,
    ) -> Result<(), HostError> {
        let callback = function.wrap();
        if callback.arity != parameters.len() {
            return Err(HostError::Registration(
                "wrong number of callback parameter names".into(),
            ));
        }
        let mut names = Vec::with_capacity(parameters.len());
        for &parameter in parameters {
            if parameter.is_empty() || names.iter().any(|name| name == parameter) {
                return Err(HostError::Registration(
                    "expected unique, nonempty callback parameter names".into(),
                ));
            }
            names.push(parameter.to_owned());
        }
        self.add(name, move |vm, module, member| {
            let parameters = names.iter().map(String::as_str).collect::<Vec<_>>();
            Ok(callback.install(vm, module, member, Some(&parameters))?)
        })
    }
}
