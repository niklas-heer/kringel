//! Compiles and runs a Python file: `run FILE`.
//!
//! `scripts/compare_random.py` uses this until there is a command line tool.

use std::error::Error;
use std::process::ExitCode;
use std::{env, fs};

use kringel_compiler::compile;
use kringel_vm::Engine;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let file = env::args().nth(1).ok_or("usage: run FILE")?;
    let program = compile(&fs::read_to_string(&file)?, &file)?;
    Engine::builder().build().run(&program)?;
    Ok(())
}
