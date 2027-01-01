//! Checks the commands `kringel` and `kringel-run`, and what they depend on.

#![allow(
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "clippy.toml allows these in test functions, but not in their helpers"
)]

mod common;

use std::fs;
use std::io::{self, BufRead, BufReader, Read};
#[cfg(unix)]
use std::net::Shutdown;
#[cfg(unix)]
use std::os::fd::OwnedFd;
#[cfg(unix)]
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use common::{cargo, folder, kringel_run};

const FIB: &str = include_str!("../../../evidence/benchmarks/fib.py");
const HELLO: &str = include_str!("../../../evidence/benchmarks/hello.py");

fn kringel() -> Command {
    Command::new(env!("CARGO_BIN_EXE_kringel"))
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).unwrap()
}

/// Compiles a program and returns the path of the compiled file.
fn compiled(test: &str, source: &str) -> PathBuf {
    let folder = folder(test);
    fs::write(folder.join("app.py"), source).unwrap();
    let output = kringel()
        .current_dir(&folder)
        .args(["compile", "app.py", "app.kringel"])
        .output()
        .unwrap();
    assert_result(&output, 0, "", "");
    folder.join("app.kringel")
}

#[track_caller]
fn assert_result(output: &Output, code: i32, stdout: &str, stderr: &str) {
    assert_eq!(text(&output.stderr), stderr);
    assert_eq!(text(&output.stdout), stdout);
    assert_eq!(output.status.code(), Some(code));
}

/// Checks for exit code 1 and an error that is not a panic. Returns the error.
#[track_caller]
fn assert_fails(output: &Output) -> String {
    let error = text(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{error}");
    assert_ne!(error, "");
    assert!(!error.contains("panicked"), "{error}");
    error
}

#[test]
fn compile_then_run() {
    let file = compiled("compile_then_run", FIB);
    let output = kringel_run().arg(&file).output().unwrap();
    assert_result(&output, 0, "196418\n", "");
    let output = kringel().arg("run").arg(&file).output().unwrap();
    assert_result(&output, 0, "196418\n", "");
}

/// Here, calls go through Rust code. So the stack of the main thread decides whether the
/// program gets its error or ends the process. On Windows, `build.rs` makes that stack larger.
#[test]
fn endless_recursion_through_built_in_code() {
    let source = "def f(x): return sorted([x, x], key=f)\nf(1)\n";
    let file = compiled("endless_recursion", source);
    let small = kringel_run().arg(&file).output().unwrap();
    let full = kringel().arg("run").arg(&file).output().unwrap();
    for output in [small, full] {
        let error = assert_fails(&output);
        assert!(error.contains("\nRecursionError: "), "{error}");
    }
}

#[test]
fn damaged_file() {
    let file = compiled("damaged_file", FIB);
    let bytes = fs::read(&file).unwrap();
    let damaged = file.with_file_name("damaged.kringel");
    let expected = |command: &str| {
        let path = damaged.display();
        format!("{command}: {path}: this compiled Kringel file ends too early\n")
    };
    for length in [4, bytes.len() / 2, bytes.len() - 1] {
        fs::write(&damaged, &bytes[..length]).unwrap();
        let output = kringel_run().arg(&damaged).output().unwrap();
        assert_result(&output, 1, "", &expected("kringel-run"));
        // The first four bytes are enough to not take it for Python source.
        let output = kringel().arg("run").arg(&damaged).output().unwrap();
        assert_result(&output, 1, "", &expected("kringel"));
    }
}

#[test]
fn unusable_files() {
    let folder = folder("unusable_files");
    fs::write(folder.join("app.py"), HELLO).unwrap();
    let source = kringel_run()
        .current_dir(&folder)
        .arg("app.py")
        .output()
        .unwrap();
    let error = "kringel-run: app.py: this is not a compiled Kringel file\n";
    assert_result(&source, 1, "", error);

    let missing = kringel_run().arg("missing").output().unwrap();
    assert!(assert_fails(&missing).starts_with("kringel-run: missing: "));
    let missing = kringel().args(["run", "missing"]).output().unwrap();
    assert!(assert_fails(&missing).starts_with("kringel: missing: "));
    let no_folder = kringel()
        .current_dir(&folder)
        .args(["compile", "app.py", "missing/app.kringel"])
        .output()
        .unwrap();
    assert!(assert_fails(&no_folder).starts_with("kringel: missing/app.kringel: "));
}

#[test]
fn a_compile_error_keeps_the_old_output() {
    let folder = folder("a_compile_error_keeps_the_old_output");
    fs::write(
        folder.join("app.py"),
        "x = 1\ntry: x\nexcept* Exception: x\n",
    )
    .unwrap();
    fs::write(folder.join("app.kringel"), "old").unwrap();
    let output = kringel()
        .current_dir(&folder)
        .args(["compile", "app.py", "app.kringel"])
        .output()
        .unwrap();
    let error = "  File \"app.py\", line 2\nUnsupported: except* is not supported yet\n";
    assert_result(&output, 1, "", error);
    assert_eq!(fs::read(folder.join("app.kringel")).unwrap(), b"old");
}

/// In an earlier format, compiled files started with these letters.
#[test]
fn a_script_can_start_with_krng() {
    let folder = folder("a_script_can_start_with_krng");
    let file = folder.join("app.py");
    fs::write(&file, "KRNG = 1\nprint(KRNG)\n").unwrap();
    let output = kringel().arg("run").arg(&file).output().unwrap();
    assert_result(&output, 0, "1\n", "");
}

#[test]
#[cfg(unix)]
fn compile_does_not_replace_the_source() {
    let folder = folder("compile_does_not_replace_the_source");
    let source = folder.join("app.py");
    fs::write(&source, HELLO).unwrap();
    fs::hard_link(&source, folder.join("hard_link")).unwrap();
    std::os::unix::fs::symlink("app.py", folder.join("symbolic_link")).unwrap();
    for name in ["app.py", "./app.py", "hard_link", "symbolic_link"] {
        let output = kringel()
            .current_dir(&folder)
            .args(["compile", "app.py", name])
            .output()
            .unwrap();
        let error = format!("kringel: {name}: this is the source file, so it is not replaced\n");
        assert_result(&output, 1, "", &error);
        assert_eq!(fs::read_to_string(&source).unwrap(), HELLO);
    }
}

#[test]
fn wrong_usage() {
    let assert_usage = |mut command: Command, arguments: &[&str]| {
        let output = command.args(arguments).output().unwrap();
        assert_eq!(output.status.code(), Some(2), "{arguments:?}");
        assert!(text(&output.stderr).starts_with("usage: "));
        assert_eq!(text(&output.stdout), "");
    };
    for arguments in [&[][..], &["a", "b"]] {
        assert_usage(kringel_run(), arguments);
    }
    for arguments in [
        &[][..],
        &["run"],
        &["run", "a", "b"],
        &["compile", "a"],
        &["compile", "a", "b", "c"],
        &["other", "a"],
    ] {
        assert_usage(kringel(), arguments);
    }
}

#[test]
fn an_error_comes_after_the_output() {
    let file = compiled(
        "an_error_comes_after_the_output",
        "print('first')\n1 // 0\n",
    );
    // Both streams go into the same pipe.
    let (mut reader, writer) = io::pipe().unwrap();
    let mut command = kringel_run();
    command
        .arg(file)
        .stdout(writer.try_clone().unwrap())
        .stderr(writer);
    let mut child = command.spawn().unwrap();
    // The command still holds the writers, and the reader waits for all of them.
    drop(command);
    let mut both = String::new();
    reader.read_to_string(&mut both).unwrap();
    assert_eq!(child.wait().unwrap().code(), Some(1));
    assert_eq!(
        both,
        "first\nTraceback (most recent call last):\n  File \"app.py\", line 2, in <module>\n\
         ZeroDivisionError: integer division or modulo by zero\n"
    );
}

#[test]
fn closed_output() {
    let source = "i = 0\nwhile i < 100000:\n print(i)\n i += 1\n";
    let file = compiled("closed_output", source);
    let mut child = kringel_run()
        .arg(file)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    // This also closes the pipe.
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert_eq!(line, "0\n");
    let error = assert_fails(&child.wait_with_output().unwrap());
    // The number and the text after it come from the system.
    let errors = error.matches("BrokenPipeError: [Errno ").count();
    assert_eq!(errors, 1, "one error: {error}");
    let last_line = error.lines().last().unwrap_or_default();
    assert!(last_line.starts_with("BrokenPipeError: "), "{error}");
}

/// An output that nobody can read.
///
/// It is no pipe without a reader. On macOS, another test that starts a program at the same
/// time could hand the reader to it, and then writing would work. `shutdown` closes the
/// connection for everyone.
#[cfg(unix)]
fn closed_from_the_start() -> Stdio {
    let (reader, writer) = UnixStream::pair().unwrap();
    reader.shutdown(Shutdown::Both).unwrap();
    OwnedFd::from(writer).into()
}

#[test]
#[cfg(unix)]
fn output_that_was_closed_from_the_start() {
    let run = |name: &str, source: &str| {
        let file = compiled(name, source);
        let output = kringel_run()
            .arg(file)
            .stdout(closed_from_the_start())
            .output()
            .unwrap();
        assert_fails(&output)
    };
    // So little output is only written at the end.
    let error = run("closed_at_the_end", HELLO);
    assert_eq!(
        error,
        "kringel-run: cannot write the output: Broken pipe (os error 32)\n"
    );
    let error = run("closed_before_an_error", "print('hi')\n1 // 0\n");
    assert!(!error.contains("Broken pipe"), "{error}");
    assert!(error.ends_with("ZeroDivisionError: integer division or modulo by zero\n"));
}

#[test]
#[cfg(unix)]
fn closed_error_output() {
    let file = compiled("closed_error_output", "1 // 0\n");
    let status = kringel_run()
        .arg(file)
        .stderr(closed_from_the_start())
        .status()
        .unwrap();
    // A panic would end with a signal or with 101.
    assert_eq!(status.code(), Some(1));
}

/// Returns the names of the packages that `cargo tree` lists.
fn packages(arguments: &[&str]) -> Vec<String> {
    let output = cargo()
        .args(["tree", "--locked", "--prefix", "none", "--format", "{p}"])
        .args(arguments)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", text(&output.stderr));
    text(&output.stdout)
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .map(str::to_owned)
        .collect()
}

#[test]
fn runner_has_no_parser() {
    let packages = packages(&["-p", "kringel-runner", "-e", "normal"]);
    assert!(packages.iter().any(|name| name == "kringel-vm"));
    assert!(!packages.iter().any(|name| name.contains("ruff")));
}

#[test]
fn no_c_dependencies() {
    let packages = packages(&["--workspace", "-e", "all", "--target", "all"]);
    assert!(packages.iter().any(|name| name == "ruff_python_parser"));
    for builder in ["cc", "cmake", "bindgen"] {
        assert!(!packages.iter().any(|name| name == builder), "{builder}");
    }
}

#[test]
fn both_commands_close_generators_after_a_python_failure() {
    let source = r"
def g():
    try:
        yield 1
    finally:
        print('cleanup')
        raise ValueError('secondary')

it = g()
print(next(it))
raise KeyError('primary')
";
    let file = compiled("generator_shutdown", source);
    let small = kringel_run().arg(&file).output().unwrap();
    let full = kringel().arg("run").arg(&file).output().unwrap();
    for output in [small, full] {
        let error = assert_fails(&output);
        assert!(error.contains("ValueError: secondary"), "{error}");
        assert!(error.ends_with("KeyError: 'primary'\n"), "{error}");
        assert_eq!(text(&output.stdout), "1\ncleanup\n");
    }
}
