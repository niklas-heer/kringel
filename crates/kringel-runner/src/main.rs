//! Runs a compiled program: `kringel-run [--limits STEPS BYTES] COMPILED`.
//!
//! This program has no parser. Its size and speed are measured.

use std::env;
use std::ffi::OsStr;
use std::process::ExitCode;

use kringel::load;
use kringel_runner::{file_error, finish, read, run_with_limits, wrong_usage};

const COMMAND: &str = "kringel-run";

fn main() -> ExitCode {
    let mut arguments = env::args_os().skip(1);
    let usage = || wrong_usage("usage: kringel-run [--limits STEPS BYTES] COMPILED");
    let Some(first) = arguments.next() else {
        return usage();
    };
    let (file, limits) = if first == "--limits" {
        let steps = arguments.next().and_then(|s| s.to_str()?.parse().ok());
        let bytes = arguments.next().and_then(|s| s.to_str()?.parse().ok());
        let (Some(steps), Some(bytes), Some(file)) = (steps, bytes, arguments.next()) else {
            return usage();
        };
        (file, Some((steps, bytes)))
    } else {
        (first, None)
    };
    if arguments.next().is_some() {
        return usage();
    }
    finish(run_file(&file, limits))
}

fn run_file(file: &OsStr, limits: Option<(u64, usize)>) -> Result<(), String> {
    let bytes = read(COMMAND, file)?;
    let program = load(&bytes).map_err(|error| file_error(COMMAND, file, &error.to_string()))?;
    run_with_limits(COMMAND, &program, limits)
}
