//! The engine that runs compiled Kringel programs.

mod budget;
mod builtins;
mod callback;
mod convert;
mod error;
mod format;
mod handle;
mod heap;
mod host;
mod int;
mod interpreter;
mod memory;
mod module;
mod native;
mod protocol;
mod table;
mod types;
mod value;
mod vm;

#[cfg(test)]
mod tests;

use std::io::{self, Write};
use std::marker::PhantomData;
use std::sync::Arc;

use kringel_bytecode::{CompileError, CompileMode, VerifiedProgram};

pub use callback::{CallbackError, Context};
pub use convert::{Arguments, Bytes, ConversionError, EmptyTuple, FromPython, IntoPython};
pub use error::{ChainLink, ChainedError, ErrorKind, Limit, PythonError, RunError, TraceEntry};
pub use handle::{Handle, HostError};
use heap::Interrupt;
pub use module::Module;
use vm::{Options, Vm};

/// A compiler accepts source text, a filename and a grammar.
pub type Compiler = fn(&str, &str, CompileMode) -> Result<VerifiedProgram, CompileError>;

/// The public crate selects the compiler when it names its engine type.
/// Only construction depends on that choice. The VM stores a function pointer.
pub trait CompilerProvider {
    const COMPILER: Option<Compiler>;
}

impl CompilerProvider for () {
    const COMPILER: Option<Compiler> = None;
}

/// An engine built directly from the VM has no compiler.
pub type Engine = ConfiguredEngine<()>;
pub type EngineBuilder = ConfiguredBuilder<()>;

/// Runs programs, one after another.
///
/// Programs run in the same module share globals. There is one limit: Kringel
/// does not have all built-in functions yet, and the compiler rejects a program
/// that reads a missing one, such as `open`, without assigning it. So a program
/// cannot read an `open` that only an earlier program defined.
///
/// Several engines share nothing. An engine can move to another thread, but only one thread can use it
/// at a time.
pub struct ConfiguredEngine<C>(Vm, PhantomData<C>);

impl<C: CompilerProvider> ConfiguredEngine<C> {
    #[must_use]
    pub fn builder() -> ConfiguredBuilder<C> {
        ConfiguredBuilder {
            provider: PhantomData,
            modules: Vec::new(),
            options: Options {
                output: Box::new(io::stdout()),
                // The default of CPython.
                recursion_limit: 1000,
                collect_always: false,
            },
            step_limit: None,
            memory_limit: usize::MAX,
            program_limit: 4096,
            stack_budget: vm::STACK_BUDGET,
        }
    }

    /// Exposes the installed compiler for tests in the public crate.
    #[doc(hidden)]
    #[must_use]
    pub const fn compiler(&self) -> Option<Compiler> {
        self.0.compiler
    }

    /// Runs a program to its end.
    ///
    /// The engine can run other programs afterwards, even after an error. The
    /// global names keep their values. Each run restores the module docstring
    /// and executes the body. The engine retains the linked code and constants
    /// until it is dropped and reuses them for clones of the same program.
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
    /// Returns `RunError::Limit(Limit::Programs)` before running a new program
    /// when the engine reaches its [program limit](EngineBuilder::program_limit).
    ///
    /// Returns [`RunError::Limit`] when the engine exceeds its
    /// [step budget](EngineBuilder::step_limit) or [memory budget](EngineBuilder::memory_limit).
    ///
    /// If a stop is pending when the program raises an exception, the engine
    /// returns the exception. It copies stored text without calling Python.
    /// Messages that need Python formatting read `<exception formatting stopped>`.
    /// The request is used up and does not stop the next program.
    pub fn run(&mut self, program: &VerifiedProgram) -> Result<(), RunError> {
        self.0.run(program)
    }

    /// Runs pending generator cleanup, including generators still held by globals.
    /// Dropping the engine without calling this method never executes Python.
    /// The stack requirements of [`Self::run`] also apply here.
    ///
    /// # Errors
    ///
    /// Returns the first cleanup failure, or [`RunError::Stopped`] if interrupted.
    pub fn close(mut self) -> Result<(), RunError> {
        self.0.close()
    }

    /// Creates a handle that can stop a running program from another thread.
    #[must_use]
    pub fn stop_handle(&self) -> StopHandle {
        StopHandle(Arc::clone(self.0.interrupt()))
    }
}

/// Settings for a new [`Engine`].
pub struct ConfiguredBuilder<C, const FALLIBLE: bool = false> {
    modules: Vec<Module>,
    provider: PhantomData<C>,
    options: Options,
    step_limit: Option<u64>,
    memory_limit: usize,
    program_limit: usize,
    stack_budget: usize,
}

impl<C: CompilerProvider, const FALLIBLE: bool> ConfiguredBuilder<C, FALLIBLE> {
    /// Sets where `print` writes to. The default is standard output.
    #[must_use]
    pub fn output(mut self, output: impl Write + Send + 'static) -> Self {
        self.options.output = Box::new(output);
        self
    }

    /// Sets how many functions can run at once, including the module body. The
    /// default is 1000, as in `CPython`.
    #[must_use]
    pub const fn recursion_limit(mut self, frames: usize) -> Self {
        self.options.recursion_limit = frames;
        self
    }

    /// Reduces the Rust stack allowance for nested calls. The default and
    /// maximum are 1 MiB. Zero rejects every guarded call with `RecursionError`.
    ///
    /// The engine measures stack use from the outer Rust entry. Allow another
    /// 1 MiB of headroom for the caller and for work between checks. This
    /// setting cannot limit how much stack a host function uses on its own.
    #[must_use]
    pub fn rust_stack_limit(mut self, bytes: usize) -> Self {
        self.stack_budget = bytes.min(vm::STACK_BUDGET);
        self
    }

    /// Sets how many program and module pairs the engine can retain. The default is 4096.
    /// Clones share a slot. Loading the same bytes again takes a new slot.
    /// At the limit the engine can still run previously linked programs.
    /// This bounds the number of programs. Their sizes can vary.
    #[must_use]
    pub const fn program_limit(mut self, programs: usize) -> Self {
        self.program_limit = programs;
        self
    }

    /// Collects garbage at every opportunity. This is slow.
    // Tests in other crates need this, so it is public but not documented.
    #[doc(hidden)]
    #[must_use]
    pub const fn collect_always(mut self, yes: bool) -> Self {
        self.options.collect_always = yes;
        self
    }

    /// Registers a module when building the engine. Add parents before children.
    /// After this call, `build` returns a result.
    #[must_use]
    pub fn module(mut self, module: Module) -> ConfiguredBuilder<C, true> {
        self.modules.push(module);
        self.fallible()
    }

    /// Limits each entry from Rust to this many execution steps. The counter
    /// starts fresh on the next entry. A callback that calls Python shares
    /// its caller's budget. A blocking callback must check for stops itself.
    ///
    /// Each instruction, handler transfer, native iteration and finalizer
    /// costs one step. Zero rejects the first step. Exceeding the limit
    /// returns [`RunError::Limit`] with [`Limit::Steps`]. Python cannot catch it.
    /// After this call, `build` returns a result.
    #[must_use]
    pub fn step_limit(mut self, steps: u64) -> ConfiguredBuilder<C, true> {
        self.step_limit = Some(steps);
        self.fallible()
    }

    /// Limits storage retained by this engine in bytes, starting at setup.
    /// The budget persists across calls. It includes linked code, objects,
    /// backing buffers, stack slots, caches and roots. When a buffer grows,
    /// both the old and new allocations must fit until the copy completes.
    ///
    /// This does not bound process memory. It excludes allocator overhead,
    /// thread stacks, host inputs and outputs, writer buffers, Rust closure
    /// captures and temporary workspace such as the compiler's scratch space.
    ///
    /// After this call, `build` returns a result. Exceeding the budget returns
    /// [`RunError::Limit`] with [`Limit::Memory`]. Python cannot catch it.
    #[must_use]
    pub fn memory_limit(mut self, bytes: usize) -> ConfiguredBuilder<C, true> {
        self.memory_limit = bytes;
        self.fallible()
    }

    fn fallible(self) -> ConfiguredBuilder<C, true> {
        ConfiguredBuilder {
            modules: self.modules,
            provider: self.provider,
            options: self.options,
            step_limit: self.step_limit,
            memory_limit: self.memory_limit,
            program_limit: self.program_limit,
            stack_budget: self.stack_budget,
        }
    }

    fn create(self) -> Result<ConfiguredEngine<C>, RunError> {
        interpreter::verify_tail_calls();
        let mut vm = Vm::try_new(self.options, self.memory_limit)?;
        vm.interpreter.program_limit = self.program_limit;
        vm.stack_budget = self.stack_budget;
        vm.step_limit = self.step_limit;
        vm.compiler = C::COMPILER;
        Ok(ConfiguredEngine(vm, PhantomData))
    }
}

impl<C: CompilerProvider> ConfiguredBuilder<C> {
    /// Creates an [`Engine`] with the chosen settings.
    ///
    /// # Panics
    ///
    /// Panics on the first call in a process if `kringel-vm` was compiled with tail-call
    /// dispatch enabled but the final binary dropped the tail calls (for example, when a
    /// host crate builds with `opt-level = 0` and LTO enabled, which overrides this crate's
    /// optimization level). Build the host with `opt-level = 1` or higher, or disable tail
    /// calls with `RUSTFLAGS="--cfg kringel_no_tail_calls"`.
    #[must_use]
    pub fn build(self) -> ConfiguredEngine<C> {
        self.create()
            .unwrap_or_else(|_| std::alloc::handle_alloc_error(std::alloc::Layout::new::<Vm>()))
    }
}

impl<C: CompilerProvider> ConfiguredBuilder<C, true> {
    /// Builds the engine and registers the modules in order.
    ///
    /// # Errors
    ///
    /// Returns a memory limit error if setup exceeds the budget.
    /// Drops the engine if any [registration](ConfiguredEngine::register) fails.
    pub fn build(mut self) -> Result<ConfiguredEngine<C>, HostError> {
        let modules = std::mem::take(&mut self.modules);
        let mut engine = self.create()?;
        for module in modules {
            engine.register(module)?;
        }
        Ok(engine)
    }
}

/// Stops the program of one engine.
#[derive(Debug, Clone)]
pub struct StopHandle(Arc<Interrupt>);

impl StopHandle {
    /// Makes [`Engine::run`] return [`RunError::Stopped`] soon. A few long operations
    /// finish first, such as sorting a list of plain numbers or strings.
    ///
    /// If no program is running, this stops the next one. So a request that comes
    /// just after [`Engine::run`] has returned can stop the next run.
    pub fn stop(&self) {
        self.0.request_stop();
    }
}
