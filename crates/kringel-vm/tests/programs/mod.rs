//! Builds small programs by hand. The unit tests of the interpreter use it too.

#![allow(
    clippy::unwrap_used,
    reason = "clippy.toml allows this in test functions, but not in their helpers"
)]

use std::io::{self, Write};
use std::sync::{Arc, Mutex};

use kringel_bytecode::{
    Constant, Function, Instruction, LineEntry, Op, Program, VerifiedProgram, load,
};

pub const fn abc(op: Op, a: u16, b: u16, c: u16) -> Instruction {
    Instruction::abc(op, a, b, c)
}

pub const fn wide(op: Op, a: u16, value: i32) -> Instruction {
    Instruction::wide(op, a, value)
}

/// Creates a function whose instructions are all in line 1.
pub fn function(
    name: &str,
    parameters: u16,
    locals: &[&str],
    registers: u16,
    instructions: Vec<Instruction>,
) -> Function {
    Function {
        name: name.to_owned(),
        qualified_name: name.to_owned(),
        doc: None,
        kind: kringel_bytecode::FunctionKind::Plain,
        handlers: Vec::new(),
        positional_only: 0,
        positional: parameters,
        keyword_only: 0,
        has_rest: false,
        has_keywords: false,
        registers,
        locals: locals.iter().map(|&local| local.to_owned()).collect(),
        first_free: registers,
        free: Vec::new(),
        sites: Vec::new(),
        instructions,
        lines: vec![LineEntry { start: 0, line: 1 }],
    }
}

pub fn module(registers: u16, instructions: Vec<Instruction>) -> Function {
    function("<module>", 0, &[], registers, instructions)
}

/// Sends the program through the file format, like a real one.
pub fn program(
    globals: &[&str],
    constants: Vec<Constant>,
    functions: Vec<Function>,
) -> VerifiedProgram {
    program_with_names(globals, &[], constants, functions)
}

pub fn program_with_names(
    globals: &[&str],
    names: &[&str],
    constants: Vec<Constant>,
    functions: Vec<Function>,
) -> VerifiedProgram {
    let program = Program {
        file_name: "app.py".to_owned(),
        globals: globals.iter().map(|&name| name.to_owned()).collect(),
        names: names.iter().map(|&name| name.to_owned()).collect(),
        constants,
        functions,
    };
    load(&program.to_bytes()).unwrap()
}

/// `def fib(n): return n if n < 2 else fib(n - 1) + fib(n - 2)`, for global 0.
pub fn fib_function() -> Function {
    function(
        "fib",
        1,
        &["n"],
        4,
        vec![
            wide(Op::LoadInt, 1, 2),
            abc(Op::Lt, 1, 0, 1),
            wide(Op::JumpIfFalse, 1, 1),
            abc(Op::Return, 0, 0, 0),
            wide(Op::LoadGlobal, 1, 0),
            wide(Op::LoadInt, 2, 1),
            abc(Op::Sub, 2, 0, 2),
            abc(Op::Call, 1, 1, 1),
            wide(Op::LoadGlobal, 2, 0),
            wide(Op::LoadInt, 3, 2),
            abc(Op::Sub, 3, 0, 3),
            abc(Op::Call, 2, 2, 1),
            abc(Op::Add, 1, 1, 2),
            abc(Op::Return, 1, 0, 0),
        ],
    )
}

/// `print(fib(n))`
pub fn fib(n: i32) -> VerifiedProgram {
    program(
        &["fib", "print"],
        vec![],
        vec![
            module(
                3,
                vec![
                    wide(Op::MakeFunction, 0, 1),
                    wide(Op::StoreGlobal, 0, 0),
                    wide(Op::LoadGlobal, 0, 1),
                    wide(Op::LoadGlobal, 1, 0),
                    wide(Op::LoadInt, 2, n),
                    abc(Op::Call, 1, 1, 1),
                    abc(Op::Call, 0, 0, 1),
                    abc(Op::Return, 0, 0, 0),
                ],
            ),
            fib_function(),
        ],
    )
}

/// Keeps what a program prints.
#[derive(Clone, Default)]
pub struct Output {
    bytes: Arc<Mutex<Vec<u8>>>,
}

impl Output {
    /// Returns the text since the last call.
    pub fn take(&self) -> String {
        String::from_utf8(std::mem::take(&mut *self.bytes.lock().unwrap())).unwrap()
    }
}

impl Write for Output {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.bytes.lock().unwrap().write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
