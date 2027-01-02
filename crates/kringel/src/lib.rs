//! A small Python engine for Rust programs.
//!
//! [`load`] reads a compiled file, and an [`Engine`] runs it. That needs no
//! parser. With the `compiler` feature, `compile` turns Python source into a
//! program.
//!
//! This prototype runs Python 3.12 functions and classes, including exception classes.
//! [`PythonError`] owns the traceback and the visible chain of earlier exceptions.

pub use kringel_bytecode::{LoadError, VerifiedProgram, load};
#[cfg(feature = "compiler")]
pub use kringel_compiler::{CompileError, CompileErrorKind, SyntaxLocation, compile};
pub use kringel_vm::{
    Arguments, Bytes, CallbackError, ChainLink, ChainedError, Context, ConversionError, EmptyTuple,
    ErrorKind, FromPython, Handle, HostError, IntoPython, Limit, Module, PythonError, RunError,
    StopHandle, TraceEntry,
};

/// Selects the compiler for engines built through this crate.
#[doc(hidden)]
pub struct Features;

impl kringel_vm::CompilerProvider for Features {
    #[cfg(feature = "compiler")]
    const COMPILER: Option<kringel_vm::Compiler> = Some(kringel_compiler::compile_with_mode);
    #[cfg(not(feature = "compiler"))]
    const COMPILER: Option<kringel_vm::Compiler> = None;
}

/// Runs verified programs and retains their globals between calls.
pub type Engine = kringel_vm::ConfiguredEngine<Features>;
/// Settings for a new [`Engine`].
///
/// The default builder returns an [`Engine`] directly. Adding a module,
/// a step limit or a memory limit produces an `EngineBuilder<true>`.
/// Its `build()` returns `Result<Engine, HostError>`.
///
/// ```
/// use kringel::{Engine, EngineBuilder};
/// let settings: EngineBuilder<true> = Engine::builder().step_limit(100);
/// let engine = settings.build()?;
/// # Ok::<(), kringel::HostError>(())
/// ```
pub type EngineBuilder<const FALLIBLE: bool = false> =
    kringel_vm::ConfiguredBuilder<Features, FALLIBLE>;
