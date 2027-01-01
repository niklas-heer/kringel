//! Runs Python files in `CPython` 3.12, with `kringel run`, and with `kringel compile`
//! and `kringel-run`, and compares them.

#![allow(
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "clippy.toml allows these in test functions, but not in their helpers"
)]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::thread;

use common::{folder, kringel_run};

const REPOSITORY: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
const THREADS: usize = 6;

/// What can be compared. The error output of `CPython` also has source lines.
#[derive(Debug, PartialEq, Eq)]
struct Outcome {
    output: String,
    exit_code: Option<i32>,
    /// The lines of the traceback that name a place.
    places: Vec<String>,
    exception: String,
}

struct Finished {
    outcome: Outcome,
    error_output: String,
}

impl Finished {
    fn describe(&self) -> String {
        let Outcome {
            output, exit_code, ..
        } = &self.outcome;
        format!("{output}{}exit code: {exit_code:?}", self.error_output)
    }
}

fn run(command: &mut Command) -> Finished {
    let output = command.output().unwrap();
    let error_output = String::from_utf8(output.stderr).unwrap();
    let places = error_output
        .lines()
        .filter(|line| line.starts_with("  File ") || line.starts_with("  [Previous line"))
        .map(str::to_owned)
        .collect();
    let last_line = error_output.lines().last().unwrap_or_default();
    let exception = last_line.split(':').next().unwrap_or_default();
    Finished {
        outcome: Outcome {
            output: String::from_utf8(output.stdout).unwrap(),
            exit_code: output.status.code(),
            places,
            exception: exception.to_owned(),
        },
        error_output,
    }
}

fn run_kringel(file: &Path) -> Finished {
    run(Command::new(env!("CARGO_BIN_EXE_kringel"))
        .arg("run")
        .arg(file))
}

fn run_cpython(file: &Path) -> Finished {
    // Without the site packages, it starts faster.
    let mut finished = run(Command::new("python3.12")
        .args(["-I", "-S", "-X", "utf8"])
        .arg(file));
    if cfg!(windows) {
        // There, CPython ends each line with two characters. Kringel writes the same everywhere.
        finished.outcome.output = finished.outcome.output.replace("\r\n", "\n");
    }
    finished
}

/// Compiles a file into the folder and runs it with `kringel-run`.
fn run_compiled(file: &Path, folder: &Path) -> Finished {
    let compiled = folder.join(file.file_stem().unwrap());
    let compiling = run(Command::new(env!("CARGO_BIN_EXE_kringel"))
        .arg("compile")
        .args([file, &compiled]));
    if compiling.outcome.exit_code != Some(0) {
        return compiling;
    }
    run(kringel_run().arg(compiled))
}

/// Checks that a program ends as its name says, and in the same way everywhere.
///
/// Without the first check, a typo in a program could stop it early in both
/// engines, and nobody would notice.
fn compare(file: &Path, compiled: &Path) -> Result<(), String> {
    let expected = run_cpython(file);
    let is_error = file
        .file_stem()
        .is_some_and(|name| name.to_string_lossy().starts_with("error_"));
    let exit_code = i32::from(is_error);
    if expected.outcome.exit_code != Some(exit_code) {
        let actual = expected.describe();
        return Err(format!(
            "CPython must end with exit code {exit_code}:\n{actual}"
        ));
    }
    for (command, actual) in [
        ("kringel run", run_kringel(file)),
        ("kringel-run", run_compiled(file, compiled)),
    ] {
        if actual.outcome != expected.outcome {
            return Err(format!(
                "CPython:\n{}\n{command}:\n{}",
                expected.describe(),
                actual.describe()
            ));
        }
    }
    Ok(())
}

/// Checks all files in a few threads and reports every failure.
fn check_all(files: &[PathBuf], check: impl Fn(&Path) -> Result<(), String> + Sync) {
    let waiting = Mutex::new(files.iter());
    let failures = Mutex::new(Vec::new());
    thread::scope(|scope| {
        for _ in 0..THREADS {
            scope.spawn(|| {
                loop {
                    let next = waiting.lock().unwrap().next();
                    let Some(file) = next else { break };
                    if let Err(problem) = check(file) {
                        let failure = format!("{}\n{problem}", file.display());
                        failures.lock().unwrap().push(failure);
                    }
                }
            });
        }
    });
    let failures = failures.into_inner().unwrap();
    assert!(
        failures.is_empty(),
        "{} of {} files failed\n\n{}",
        failures.len(),
        files.len(),
        failures.join("\n\n")
    );
}

/// Returns the Python files in a folder of the repository.
///
/// The paths are absolute, because `CPython` always shows them like that.
fn python_files(folder: &str) -> Vec<PathBuf> {
    let folder = Path::new(REPOSITORY).join(folder).canonicalize().unwrap();
    let files: Vec<_> = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "py"))
        .collect();
    assert_ne!(files.len(), 0);
    files
}

#[test]
fn programs_match_cpython() {
    let mut files = python_files("tests/python");
    let benchmarks = Path::new(REPOSITORY).join("evidence/benchmarks");
    let benchmarks = benchmarks.canonicalize().unwrap();
    files.extend(
        ["hello.py", "fib.py", "loop.py", "exceptions.py"].map(|name| benchmarks.join(name)),
    );
    let compiled = folder("compiled_programs");
    check_all(&files, |file| compare(file, &compiled));
}

/// Each of these files names the feature that Kringel does not support in its
/// first line, together with the line that uses it.
#[test]
fn unsupported_features_are_rejected() {
    let files = python_files("tests/unsupported");
    // This starts CPython only once.
    let check = "import sys\nfor name in sys.argv[1:]: compile(open(name).read(), name, 'exec')";
    let cpython = Command::new("python3.12")
        .args(["-I", "-S", "-X", "utf8", "-W", "ignore", "-c", check])
        .args(&files)
        .output()
        .unwrap();
    let problem = String::from_utf8(cpython.stderr).unwrap();
    assert_eq!(problem, "", "these files must be valid Python");

    check_all(&files, |file| {
        let source = fs::read_to_string(file).unwrap();
        let (line, feature) = source
            .lines()
            .next()
            .and_then(|line| line.strip_prefix("# Line "))
            .and_then(|line| line.split_once(": "))
            .ok_or("the first line must be '# Line NUMBER: FEATURE'")?;
        let expected = format!(
            "  File \"{}\", line {line}\nUnsupported: {feature} is not supported yet\n",
            file.display()
        );
        let actual = run_kringel(file);
        if actual.error_output == expected
            && actual.outcome.exit_code == Some(1)
            && actual.outcome.output.is_empty()
        {
            return Ok(());
        }
        Err(format!(
            "expected:\n{expected}\nKringel:\n{}",
            actual.describe()
        ))
    });
}

#[test]
fn threading_is_not_registered() {
    let [file] = write_sources("imports", [("no_threads", b"import threading\n")]);
    for run in [
        run_kringel(&file),
        run_compiled(&file, &folder("compiled_imports")),
    ] {
        assert_eq!(run.outcome.exit_code, Some(1));
        assert!(
            run.error_output
                .ends_with("ModuleNotFoundError: No module named 'threading'\n"),
            "{}",
            run.describe()
        );
    }
}

/// Writes source files and returns their paths.
fn write_sources<const COUNT: usize>(
    test: &str,
    sources: [(&str, &[u8]); COUNT],
) -> [PathBuf; COUNT] {
    let folder = folder(test);
    sources.map(|(name, bytes)| {
        let path = folder.join(name).with_extension("py");
        fs::write(&path, bytes).unwrap();
        path
    })
}

#[test]
fn source_encodings_match_cpython() {
    let files = write_sources(
        "encodings",
        [
            ("empty", b""),
            ("byte_order_mark", b"\xef\xbb\xbfprint('\xc3\xa9')\n"),
            ("mark_and_utf_8", b"\xef\xbb\xbf# coding: utf-8\nprint(1)\n"),
            ("utf8", b"# coding: utf8\nprint('\xc3\xa9')\n"),
            (
                "in_text",
                b"\n \t\x0c# vim: set fileencoding=UTF_8 :\nprint('\xc3\xa9')\n",
            ),
            ("utf_8_sig", b"#coding=utf-8-sig\nprint('\xc3\xa9')\n"),
            ("ascii", b"# coding: US-ASCII\nprint('e')\n"),
            // These name no encoding for CPython.
            (
                "after_code",
                b"x = 1\n# coding: latin-1\nprint('\xc3\xa9')\n",
            ),
            ("in_line_3", b"#\n#\n# coding: latin-1\nprint('\xc3\xa9')\n"),
            (
                "after_code_in_line",
                b"print('\xc3\xa9') # coding: latin-1\n",
            ),
            (
                "space_before_colon",
                b"# coding : latin-1\nprint('\xc3\xa9')\n",
            ),
            (
                "only_the_first",
                b"# coding: utf-8 coding: latin-1\n# coding: latin-1\nprint('\xc3\xa9')\n",
            ),
        ],
    );
    let compiled = folder("compiled_encodings");
    check_all(&files, |file| compare(file, &compiled));
}

#[test]
fn wrong_source_encodings_are_syntax_errors() {
    let files = write_sources(
        "wrong_encodings",
        [
            ("no_utf_8", b"x = 1\nprint('\xe9')\n"),
            ("not_as_named", b"# coding: utf-8\nx = 1\nprint('\xe9')\n"),
            ("not_ascii", b"# coding: ascii\nprint('\xc3\xa9')\n"),
            ("mark_and_ascii", b"\xef\xbb\xbf# coding: ascii\nprint(1)\n"),
            ("two_marks", b"\xef\xbb\xbf\xef\xbb\xbfprint(1)\n"),
            ("mark_and_utf8", b"\xef\xbb\xbf# coding: utf8\nprint(1)\n"),
        ],
    );
    check_all(&files, |file| {
        // CPython often leaves out the line, so that is not compared.
        for finished in [run_cpython(file), run_kringel(file)] {
            let outcome = &finished.outcome;
            if !outcome.output.is_empty()
                || outcome.exit_code != Some(1)
                || outcome.exception != "SyntaxError"
            {
                return Err(finished.describe());
            }
        }
        Ok(())
    });
}

#[test]
fn other_source_encodings_are_unsupported() {
    let files = write_sources(
        "other_encodings",
        [
            ("line_1", b"# -*- coding: latin-1 -*-\nprint('\xe9')\n"),
            (
                "line_2",
                b"#!/usr/bin/python\r\n# coding=cp1252\r\nprint('\xe9')\r\n",
            ),
            ("old_line_ends", b"#\r# coding: latin-1\rprint('\xe9')\r"),
            // The bytes are valid UTF-8, but CPython prints two characters.
            ("valid_utf_8", b"# coding: l1\nprint('\xc3\xa9')\n"),
            (
                "empty_name_first",
                b"# coding: \n# coding: latin-1\nprint('\xc3\xa9')\n",
            ),
        ],
    );
    check_all(&files, |file| {
        let actual = run_kringel(file);
        let outcome = &actual.outcome;
        if outcome.exception == "Unsupported"
            && outcome.exit_code == Some(1)
            && outcome.output.is_empty()
            && actual.error_output.contains("the source encoding '")
        {
            return Ok(());
        }
        Err(actual.describe())
    });
}
