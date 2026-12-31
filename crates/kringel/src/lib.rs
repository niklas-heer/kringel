//! A small Python engine for Rust programs.
//!
//! [`load`] reads a compiled file, and an [`Engine`] runs it. That needs no
//! parser. With the `compiler` feature, `compile` turns Python source into a
//! program.
//!
//! This is a prototype. It runs only a small part of Python 3.12.

pub use kringel_bytecode::{LoadError, VerifiedProgram, load};
#[cfg(feature = "compiler")]
pub use kringel_compiler::{CompileError, CompileErrorKind, compile};
pub use kringel_vm::{
    Engine, EngineBuilder, ErrorKind, PythonError, RunError, StopHandle, TraceEntry,
};
