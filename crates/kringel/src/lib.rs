//! A small Python engine for Rust programs.
//!
//! [`load`] reads a compiled file, and an [`Engine`] runs it. That needs no
//! parser. With the `compiler` feature, `compile` turns Python source into a
//! program.
//!
//! This is a prototype. It runs functions, classes and the built-in types of Python 3.12, but
//! not exceptions, generators, `async`, `match` and imports yet.

pub use kringel_bytecode::{LoadError, VerifiedProgram, load};
#[cfg(feature = "compiler")]
pub use kringel_compiler::{CompileError, CompileErrorKind, compile};
pub use kringel_vm::{
    ChainLink, ChainedError, Engine, EngineBuilder, ErrorKind, PythonError, RunError, StopHandle,
    TraceEntry,
};
