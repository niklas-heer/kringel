//! The engine that runs compiled Kringel programs.

mod builtins;
mod error;
mod heap;
mod int;
mod interpreter;
mod types;
mod value;

use std::io::{self, Write};
use std::sync::Arc;

use kringel_bytecode::VerifiedProgram;

pub use error::{ErrorKind, PythonError, RunError, TraceEntry};
use heap::Interrupt;
use interpreter::{Interpreter, Options};

/// Runs programs, one after another.
///
/// Programs in one engine see the same global names. Several engines share
/// nothing. An engine can move to another thread, but only one thread can use it
/// at a time.
pub struct Engine(Interpreter);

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
    /// global names keep their values.
    ///
    /// # Errors
    ///
    /// Returns [`RunError::Python`] if the program raises an exception, and
    /// [`RunError::Stopped`] after a request to stop. A request from before the
    /// call counts too. It ends when this returns [`RunError::Stopped`].
    pub fn run(&mut self, program: &VerifiedProgram) -> Result<(), RunError> {
        self.0.run(program)
    }

    /// Creates a handle that can stop a running program from another thread.
    #[must_use]
    pub fn stop_handle(&self) -> StopHandle {
        StopHandle(self.0.interrupt())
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
        Engine(Interpreter::new(self.0))
    }
}

/// Stops the program of one engine.
#[derive(Debug, Clone)]
pub struct StopHandle(Arc<Interrupt>);

impl StopHandle {
    /// Makes [`Engine::run`] return [`RunError::Stopped`] soon. If no program is
    /// running, this stops the next one.
    pub fn stop(&self) {
        self.0.request_stop();
    }
}
