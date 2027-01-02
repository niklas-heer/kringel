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
pub use kringel_compiler::{CompileError, CompileErrorKind, compile};
pub use kringel_vm::{
    Arguments, Bytes, ChainLink, ChainedError, ConversionError, EmptyTuple, Engine, EngineBuilder,
    ErrorKind, FromPython, Handle, HostError, IntoPython, Limit, PythonError, RunError, StopHandle,
    TraceEntry,
};
