//! Runs the small programs in `tests/cases` and compares them with `CPython` 3.12.
//!
//! Each file holds many programs, separated by lines with `# ---`. A program matches if
//! its output is the same, and its error, such as `TypeError: 'int' object is not
//! iterable`. There is one file for each part of the language, and one program for each
//! rule.
//!
//! The comments at the start of a program can hold one of these lines:
//!
//! - `# type only`: the message of the error can be different.
//! - `# waits for: name`: Kringel does not support something yet. The program must fail
//!   because of that, so nobody can forget to remove the line.
//!
//! Every program runs a second time with a collection at every possible place. If
//! built-in code keeps a value where the collector does not see it, that run fails.

#![allow(
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "clippy.toml allows these in test functions, but not in their helpers"
)]

use std::io::{self, BufRead, Read, Write};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::{fs, thread};

use kringel::{CompileErrorKind, Engine, ErrorKind, RunError};

const REPOSITORY: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
const THREADS: usize = 6;
const SEPARATOR: &str = "# ---";

struct Case {
    file: PathBuf,
    /// The first line of the program in the file.
    line: usize,
    source: String,
    type_only: bool,
    waits_for: Option<String>,
}

/// How a program ended.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Outcome {
    output: String,
    /// `Type: message`, or empty.
    error: String,
}

impl Outcome {
    fn error_type(&self) -> &str {
        self.error.split(':').next().unwrap_or_default()
    }

    fn describe(&self) -> String {
        format!("{}{}", self.output, self.error)
    }
}

/// What Kringel does with a program.
enum Run {
    Ended(Outcome),
    /// It needs something that Kringel does not support yet.
    Unsupported,
}

#[derive(Clone, Default)]
struct Output(Arc<Mutex<Vec<u8>>>);

impl Write for Output {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Splits a file into its programs. `scripts/run_cases.py` does the same.
fn split(file: &Path) -> Vec<Case> {
    let source = fs::read_to_string(file).unwrap();
    let mut programs = vec![(1, Vec::new())];
    for (line, number) in source.split('\n').zip(1_usize..) {
        if line == SEPARATOR {
            programs.push((number.strict_add(1), Vec::new()));
        } else {
            programs.last_mut().unwrap().1.push(line);
        }
    }
    programs
        .into_iter()
        .map(|(line, lines)| {
            let comments = || lines.iter().take_while(|line| line.starts_with('#'));
            Case {
                file: file.to_owned(),
                line,
                source: lines.join("\n"),
                type_only: comments().any(|&line| line == "# type only"),
                waits_for: comments()
                    .find_map(|line| line.strip_prefix("# waits for: "))
                    .map(str::to_owned),
            }
        })
        .collect()
}

/// Runs all programs in `CPython`. The outcomes are in the order of the programs.
fn run_cpython(files: &[PathBuf], cases: &[Case]) -> Vec<Outcome> {
    let script = Path::new(REPOSITORY).join("scripts/run_cases.py");
    let output = Command::new("python3.12")
        // Without the site packages, it starts faster.
        .args(["-I", "-S", "-W", "ignore"])
        .arg(script)
        .args(files)
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{error}");
    let mut results = output.stdout.as_slice();
    let outcomes: Vec<Outcome> = cases
        .iter()
        .map(|case| {
            let mut header = String::new();
            results.read_line(&mut header).unwrap();
            let numbers: Vec<usize> = header
                .split_whitespace()
                .map(|number| number.parse().unwrap())
                .collect();
            let &[file, line, output, error] = numbers.as_slice() else {
                panic!(
                    "CPython stopped before {}:{}",
                    case.file.display(),
                    case.line
                );
            };
            assert_eq!((files.get(file), line), (Some(&case.file), case.line));
            let mut read = |length: usize| {
                let mut text = String::new();
                let length = u64::try_from(length).unwrap();
                results
                    .by_ref()
                    .take(length)
                    .read_to_string(&mut text)
                    .unwrap();
                text
            };
            Outcome {
                output: read(output),
                error: read(error),
            }
        })
        .collect();
    let mut rest = String::new();
    results.read_to_string(&mut rest).unwrap();
    assert_eq!(rest, "");
    outcomes
}

fn run_kringel(case: &Case, collect_always: bool) -> Run {
    let file = case.file.to_string_lossy();
    let program = match kringel::compile(&case.source, &file) {
        Ok(program) => program,
        Err(error) if error.kind == CompileErrorKind::Unsupported => return Run::Unsupported,
        Err(error) => {
            // The first line of the text names the place.
            let text = error.to_string();
            let (_, error) = text.split_once('\n').unwrap();
            return Run::Ended(Outcome {
                output: String::new(),
                error: error.to_owned(),
            });
        }
    };
    let output = Output::default();
    let mut engine = Engine::builder()
        .output(output.clone())
        .collect_always(collect_always)
        .build();
    let error = match engine.run(&program) {
        Ok(()) => String::new(),
        Err(RunError::Python(error)) if error.kind == ErrorKind::NotImplementedError => {
            return Run::Unsupported;
        }
        Err(RunError::Python(error)) => {
            let name = error.kind.class_name();
            if error.message.is_empty() {
                name.to_owned()
            } else {
                format!("{name}: {}", error.message)
            }
        }
        Err(error) => error.to_string(),
    };
    let output = output.0.lock().unwrap().clone();
    Run::Ended(Outcome {
        output: String::from_utf8(output).unwrap(),
        error,
    })
}

/// Compares one run of a program with `CPython`.
fn compare(case: &Case, expected: &Outcome, collect_always: bool) -> Result<(), String> {
    let run = panic::catch_unwind(AssertUnwindSafe(|| run_kringel(case, collect_always)));
    let actual = match (run, &case.waits_for) {
        (Ok(Run::Unsupported), Some(_)) => return Ok(()),
        (Ok(Run::Ended(actual)), Some(feature)) => {
            return Err(format!(
                "This does not wait for {feature} any more, so remove that line. Kringel:\n{}",
                actual.describe()
            ));
        }
        (Ok(Run::Unsupported), None) => {
            return Err("This needs something that Kringel does not support yet.".to_owned());
        }
        (Ok(Run::Ended(actual)), None) => actual,
        (Err(_), _) => return Err("Kringel panicked.".to_owned()),
    };
    let is_same_error = if case.type_only {
        actual.error_type() == expected.error_type()
    } else {
        actual.error == expected.error
    };
    if is_same_error && actual.output == expected.output {
        return Ok(());
    }
    Err(format!(
        "CPython:\n{}\nKringel:\n{}",
        expected.describe(),
        actual.describe()
    ))
}

fn check(case: &Case, expected: &Outcome) -> Result<(), String> {
    for collect_always in [false, true] {
        compare(case, expected, collect_always).map_err(|problem| {
            let mode = if collect_always {
                " (with a collection at every possible place)"
            } else {
                ""
            };
            format!("{}:{}{mode}\n{problem}", case.file.display(), case.line)
        })?;
    }
    Ok(())
}

#[test]
fn cases_match_cpython() {
    let folder = Path::new(REPOSITORY).join("tests/cases");
    let mut files: Vec<PathBuf> = fs::read_dir(folder.canonicalize().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "py"))
        .collect();
    files.sort();
    let cases: Vec<Case> = files.iter().flat_map(|file| split(file)).collect();
    assert_ne!(cases.len(), 0);
    let outcomes = run_cpython(&files, &cases);

    let waiting = Mutex::new(cases.iter().zip(&outcomes));
    let failures = Mutex::new(Vec::new());
    thread::scope(|scope| {
        for _ in 0..THREADS {
            scope.spawn(|| {
                loop {
                    let next = waiting.lock().unwrap().next();
                    let Some((case, expected)) = next else { break };
                    if let Err(failure) = check(case, expected) {
                        failures.lock().unwrap().push(failure);
                    }
                }
            });
        }
    });
    let mut failures = failures.into_inner().unwrap();
    failures.sort();
    assert!(
        failures.is_empty(),
        "{} of {} programs failed\n\n{}",
        failures.len(),
        cases.len(),
        failures.join("\n\n")
    );
}
