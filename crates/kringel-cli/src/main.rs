//! The command line tool: `kringel compile SOURCE OUTPUT` and `kringel run FILE`.

mod source;

use std::ffi::{OsStr, OsString};
use std::process::ExitCode;
use std::{env, fs};

use kringel::{LoadError, VerifiedProgram, compile, load};
use kringel_runner::{file_error, finish, read, run, wrong_usage};

const COMMAND: &str = "kringel";
const USAGE: &str = "\
usage: kringel compile SOURCE OUTPUT
       kringel run FILE

FILE can be Python source or a compiled file.";

fn main() -> ExitCode {
    let arguments: Vec<OsString> = env::args_os().skip(1).collect();
    match arguments.as_slice() {
        [command, source, output] if command == "compile" => finish(compile_file(source, output)),
        [command, file] if command == "run" => finish(run_file(file)),
        _ => wrong_usage(USAGE),
    }
}

fn compile_file(source: &OsStr, output: &OsStr) -> Result<(), String> {
    let program = compile_source(&read(COMMAND, source)?, source)?;
    fs::write(output, program.program().to_bytes())
        .map_err(|error| file_error(COMMAND, output, &error.to_string()))
}

fn run_file(file: &OsStr) -> Result<(), String> {
    let bytes = read(COMMAND, file)?;
    let program = match load(&bytes) {
        // The first four bytes are not those of a compiled file.
        Err(LoadError::NotKringel) => compile_source(&bytes, file)?,
        result => result.map_err(|error| file_error(COMMAND, file, &error.to_string()))?,
    };
    run(COMMAND, &program)
}

fn compile_source(bytes: &[u8], file: &OsStr) -> Result<VerifiedProgram, String> {
    // Errors show the path as the user wrote it.
    let file_name = file.to_string_lossy();
    source::decode(bytes, &file_name)
        .and_then(|text| compile(text, &file_name))
        .map_err(|error| error.to_string())
}
