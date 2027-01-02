//! Runs programs as a command does. `kringel-run` and `kringel run` share this.

use std::ffi::OsStr;
use std::fs;
use std::io::{self, BufWriter, IsTerminal, Write};
use std::path::Path;
use std::process::ExitCode;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use kringel::{Engine, VerifiedProgram};

/// Reads a file. The error names the file.
///
/// # Errors
///
/// Returns an error if the file cannot be read.
pub fn read(command: &str, file: &OsStr) -> Result<Vec<u8>, String> {
    fs::read(file).map_err(|error| file_error(command, file, &error.to_string()))
}

/// Describes a problem with a file.
#[must_use]
pub fn file_error(command: &str, file: &OsStr, problem: &str) -> String {
    format!("{command}: {}: {problem}", Path::new(file).display())
}

/// Runs a program and writes all its output.
///
/// # Errors
///
/// Returns the traceback if the program fails, or an error if the output cannot
/// be written.
pub fn run(command: &str, program: &VerifiedProgram) -> Result<(), String> {
    run_with_limits(command, program, None)
}

/// Runs a stored program with optional limits on steps and retained bytes.
///
/// # Errors
///
/// Reports setup failures, execution errors and output errors.
pub fn run_with_limits(
    command: &str,
    program: &VerifiedProgram,
    limits: Option<(u64, usize)>,
) -> Result<(), String> {
    let output = Output::new();
    let builder = Engine::builder().output(output.clone());
    let mut engine = match limits {
        Some((steps, bytes)) => builder
            .step_limit(steps)
            .memory_limit(bytes)
            .build()
            .map_err(|error| error.to_string())?,
        None => builder.build(),
    };
    let result = engine.run(program);
    let shutdown = engine.close();
    // The caller prints the error, which must come after the output.
    let flushed = output.lock().flush();
    // If `print` failed, flushing fails for the same reason. One error is enough.
    if result.is_err()
        && let Err(error) = &shutdown
    {
        print_error(format!(
            "Exception ignored during generator cleanup: {error}"
        ));
    }
    result.and(shutdown).map_err(|error| error.to_string())?;
    flushed.map_err(|error| format!("{command}: cannot write the output: {error}"))
}

/// Prints the error, if there is one, and returns the exit code.
pub fn finish(result: Result<(), String>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            print_error(error);
            ExitCode::FAILURE
        }
    }
}

/// Prints how to use the command and returns the exit code.
pub fn wrong_usage(usage: &str) -> ExitCode {
    print_error(usage.to_owned());
    ExitCode::from(2)
}

fn print_error(mut text: String) {
    text.push('\n');
    // `eprintln!` would panic if nobody can read the error.
    let _ = io::stderr().write_all(text.as_bytes());
}

/// Standard output, which the engine and [`run`] both use.
///
/// If standard output exists but is not open for writing, as with `1< FILE`, the
/// output is lost without an error. Rust's standard library ignores that error,
/// while `CPython` raises an `OSError`.
#[derive(Clone)]
struct Output(Arc<Mutex<Box<dyn Write + Send>>>);

impl Output {
    fn new() -> Self {
        let stdout = io::stdout();
        // On a terminal, each line must appear at once, as in CPython. Rust's
        // standard output does that already.
        let writer: Box<dyn Write + Send> = if stdout.is_terminal() {
            Box::new(stdout)
        } else {
            Box::new(BufWriter::new(stdout))
        };
        Self(Arc::new(Mutex::new(writer)))
    }

    fn lock(&self) -> MutexGuard<'_, Box<dyn Write + Send>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Write for Output {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.lock().write(bytes)
    }

    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.lock().write_all(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.lock().flush()
    }
}
