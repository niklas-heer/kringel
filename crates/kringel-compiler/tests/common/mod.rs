//! What several test files need.

use std::io::Write;
use std::process::{Command, Stdio};

use kringel_compiler::{CompileError, compile};

/// Prints the `SyntaxError` for each source.
#[allow(dead_code, reason = "not every test file needs this")]
pub const ERRORS: &str = r#"
import sys, warnings
warnings.simplefilter("ignore")
results = []
for source in sys.stdin.buffer.read().decode().split("\0"):
    try:
        compile(source, "app.py", "exec")
        results.append("no error")
    except SyntaxError as error:
        results.append(f"line {error.lineno}: {type(error).__name__}: {error.msg}")
sys.stdout.buffer.write("\0".join(results).encode())
"#;

/// Prints the line in the module body that fails.
#[allow(dead_code, reason = "not every test file needs this")]
pub const FAILING_LINES: &str = r#"
import sys, traceback, warnings
warnings.simplefilter("ignore")
results = []
for source in sys.stdin.buffer.read().decode().split("\0"):
    try:
        exec(compile(source, "app.py", "exec"), {})
        results.append("no error")
    except Exception as error:
        results.append(str(traceback.extract_tb(error.__traceback__)[1].lineno))
sys.stdout.buffer.write("\0".join(results).encode())
"#;

/// Returns the error for a source that must not compile.
pub fn error(source: &str) -> CompileError {
    match compile(source, "app.py") {
        Err(error) => error,
        Ok(_) => panic!("this must not compile: {source:?}"),
    }
}

/// Describes an error like the scripts for [`python`] do.
pub fn describe(error: &CompileError) -> String {
    let text = error.to_string();
    format!("line {}: {}", error.line, text.lines().last().unwrap())
}

/// Runs a script in one `python3.12` process and returns a result for each source.
///
/// The script gets the sources from its input and prints the results. Null bytes
/// separate them.
pub fn python(script: &str, sources: &[&str]) -> Vec<String> {
    let mut python = Command::new("python3.12")
        .args(["-I", "-c", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("this test needs python3.12");
    let mut input = python.stdin.take().unwrap();
    input.write_all(sources.join("\0").as_bytes()).unwrap();
    drop(input);
    let output = python.wait_with_output().unwrap();
    assert!(output.status.success());
    let results = String::from_utf8(output.stdout).unwrap();
    let results: Vec<String> = results.split('\0').map(str::to_owned).collect();
    assert_eq!(results.len(), sources.len());
    results
}
