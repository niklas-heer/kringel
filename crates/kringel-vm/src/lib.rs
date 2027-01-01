//! The engine that runs compiled Kringel programs.

mod builtins;
mod error;
mod format;
mod heap;
mod int;
mod interpreter;
#[cfg_attr(
    not(test),
    allow(dead_code, reason = "later instructions and types use the rest")
)]
mod native;
#[cfg_attr(
    not(test),
    allow(dead_code, reason = "later instructions and types use the rest")
)]
mod protocol;
mod table;
#[cfg_attr(
    not(test),
    allow(dead_code, reason = "later instructions and types use the rest")
)]
mod types;
#[allow(
    unfulfilled_lint_expectations,
    reason = "value.rs expects some constants to be unused, and that is no longer true"
)]
mod value;
#[cfg_attr(
    not(test),
    allow(dead_code, reason = "later instructions and types use the rest")
)]
mod vm;

#[cfg(test)]
mod tests;

use std::io::{self, Write};
use std::sync::Arc;

use kringel_bytecode::VerifiedProgram;

pub use error::{ErrorKind, PythonError, RunError, TraceEntry};
use heap::Interrupt;
use vm::{Options, Vm};

/// Runs programs, one after another.
///
/// Programs in one engine see the same global names. There is one limit: Kringel
/// does not have all built-in functions yet, and the compiler rejects a program
/// that reads a missing one, such as `open`, without assigning it. So a program
/// cannot read an `open` that only an earlier program defined.
///
/// Several engines share nothing. An engine can move to another thread, but only one thread can use it
/// at a time.
pub struct Engine(Vm);

impl Engine {
    #[must_use]
    pub fn builder() -> EngineBuilder {
        EngineBuilder(Options {
            output: Box::new(io::stdout()),
            // The default of CPython.
            recursion_limit: 1000,
            collect_always: false,
        })
    }

    /// Runs a program to its end.
    ///
    /// The engine can run other programs afterwards, even after an error. The
    /// global names keep their values. Each call loads the program again and keeps
    /// it until the engine is dropped, so the memory use grows with every call.
    ///
    /// # Stack size
    ///
    /// **The thread needs a stack of at least 2 MB**, most of it still free. Threads that Rust
    /// starts have that much by default, but not all others: the main thread on Windows has
    /// 1 MB, and threads that other code starts on macOS often have 512 KB.
    ///
    /// Nested calls inside built-in functions, such as `repr` of a list in a list, can use 1 MB.
    /// Then the program gets a `RecursionError`. If the stack is too small for that, such a
    /// program ends the whole process. To be sure, run the engine in a thread from
    /// [`std::thread::Builder::stack_size`].
    ///
    /// # Errors
    ///
    /// Returns [`RunError::Python`] if the program raises an exception, and
    /// [`RunError::Stopped`] after a request to stop. A request from before the
    /// call counts too. One that comes at the very end also gives
    /// [`RunError::Stopped`], although the program has done everything by then.
    ///
    /// If there is an exception and a request, this returns the exception. In every
    /// case the request is used up and does not stop the next program.
    pub fn run(&mut self, program: &VerifiedProgram) -> Result<(), RunError> {
        self.0.run(program)
    }

    /// Creates a handle that can stop a running program from another thread.
    #[must_use]
    pub fn stop_handle(&self) -> StopHandle {
        StopHandle(Arc::clone(self.0.interrupt()))
    }
}

/// Settings for a new [`Engine`].
pub struct EngineBuilder(Options);

impl EngineBuilder {
    /// Sets where `print` writes to. The default is standard output.
    #[must_use]
    pub fn output(mut self, output: impl Write + Send + 'static) -> Self {
        self.0.output = Box::new(output);
        self
    }

    /// Sets how many functions can run at once, including the module body. The
    /// default is 1000, as in `CPython`.
    #[must_use]
    pub const fn recursion_limit(mut self, frames: usize) -> Self {
        self.0.recursion_limit = frames;
        self
    }

    /// Collects garbage at every opportunity. This is slow.
    // Tests in other crates need this, so it is public but not documented.
    #[doc(hidden)]
    #[must_use]
    pub const fn collect_always(mut self, yes: bool) -> Self {
        self.0.collect_always = yes;
        self
    }

    #[must_use]
    pub fn build(self) -> Engine {
        Engine(Vm::new(self.0))
    }
}

/// Stops the program of one engine.
#[derive(Debug, Clone)]
pub struct StopHandle(Arc<Interrupt>);

impl StopHandle {
    /// Makes [`Engine::run`] return [`RunError::Stopped`] soon. A single long
    /// operation, such as a huge power, finishes first.
    ///
    /// If no program is running, this stops the next one. So a request that comes
    /// just after [`Engine::run`] has returned can stop the next run.
    pub fn stop(&self) {
        self.0.request_stop();
    }
}
