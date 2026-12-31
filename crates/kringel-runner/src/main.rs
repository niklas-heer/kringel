//! Runs a compiled program: `kringel-run COMPILED`.
//!
//! This program has no parser. Its size and speed are measured.

use std::env;
use std::ffi::OsStr;
use std::process::ExitCode;

use kringel::load;
use kringel_runner::{file_error, finish, read, run, wrong_usage};

const COMMAND: &str = "kringel-run";

fn main() -> ExitCode {
    let mut arguments = env::args_os().skip(1);
    let (Some(file), None) = (arguments.next(), arguments.next()) else {
        return wrong_usage("usage: kringel-run COMPILED");
    };
    finish(run_file(&file))
}

fn run_file(file: &OsStr) -> Result<(), String> {
    let bytes = read(COMMAND, file)?;
    let program = load(&bytes).map_err(|error| file_error(COMMAND, file, &error.to_string()))?;
    run(COMMAND, &program)
}
