//! Runs the small programs in `tests/cases` and compares them with `CPython` 3.12.
//!
//! Each file holds many programs, separated by lines with `# ---`. A program matches if
//! its output is the same, and its error, such as `TypeError: 'int' object is not
//! iterable`. There is one file for each part of the language, and one program for each
//! rule.
//!
//! The comments at the start of a program can hold these lines:
//!
//! - `# raises: TypeError`: the program ends with this error. Without the line, an error in
//!   `CPython` counts as a mistake in the program, such as a misspelled name.
//! - `# type only`: the message of the error can be different.
//! - `# waits for: name`: Kringel does not support `name` yet. The program must stop with the
//!   message `name is not supported yet`, and its output until then must be right. Once it
//!   works or stops at something else, the line is outdated and the test fails.
//!
//! A program must print something or end with an error. Otherwise it checks nothing.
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
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;
use std::{env, fs, process, thread};

use kringel::{CompileErrorKind, Engine, ErrorKind, RunError};

const REPOSITORY: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
const THREADS: usize = 6;
const SEPARATOR: &str = "# ---";

/// How long one program can run. Under a second is normal, but a busy computer needs much
/// longer for a collection at every place. The slower build for `mise run asan` sets more
/// seconds with `KRINGEL_CASE_SECONDS`.
static TIME_LIMIT: LazyLock<Duration> = LazyLock::new(|| {
    let seconds = env::var("KRINGEL_CASE_SECONDS").map_or(30, |text| text.parse().unwrap());
    Duration::from_secs(seconds)
});

/// The end of every message about something that Kringel does not support yet.
const UNSUPPORTED: &str = " is not supported yet";

struct Case {
    file: PathBuf,
    /// The first line of the program in the file.
    line: usize,
    source: String,
    /// The type of the error that ends the program.
    raises: Option<String>,
    type_only: bool,
    waits_for: Option<String>,
}

impl Case {
    fn place(&self) -> String {
        format!("{}:{}", self.file.display(), self.line)
    }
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

    /// What `CPython` shows on other systems, if this is its result on Windows.
    ///
    /// Two details depend on the system: how deep calls in C can go, and the size of a C
    /// `long`, which decides the type of the iterator of a range.
    fn without_details_of_windows(&self) -> Self {
        let long_range = "9223372036854775805] <class 'longrange_iterator'>";
        let range = "9223372036854775805] <class 'range_iterator'>";
        Self {
            output: self.output.replace(long_range, range),
            error: self.error.replace(" while calling a Python object", ""),
        }
    }

    fn describe(&self) -> String {
        format!("{}{}", self.output, self.error)
    }
}

/// What Kringel does with a program.
enum Run {
    Ended(Outcome),
    /// It needs something that Kringel does not support yet. The error is only the message.
    Unsupported(Outcome),
    TimeLimit,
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
            let value = |name| {
                let found = comments().find_map(|line| line.strip_prefix(name));
                found.map(str::to_owned)
            };
            Case {
                file: file.to_owned(),
                line,
                source: lines.join("\n"),
                raises: value("# raises: "),
                type_only: comments().any(|&line| line == "# type only"),
                waits_for: value("# waits for: "),
            }
        })
        .collect()
}

/// Runs all programs in `CPython`. The outcomes are in the order of the programs.
fn run_cpython(files: &[PathBuf], cases: &[Case]) -> Vec<Outcome> {
    let script = Path::new(REPOSITORY).join("scripts/run_cases.py");
    let output = Command::new("python3.12")
        // Without the site packages, it starts faster.
        .args(["-I", "-S", "-X", "utf8", "-W", "ignore"])
        .arg(script)
        .args(files)
        .output()
        .unwrap();
    let problem = String::from_utf8_lossy(&output.stderr);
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
                panic!("CPython stopped in {}\n{problem}", case.place());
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
    assert!(output.status.success(), "{problem}");
    outcomes
}

fn run_kringel(case: &Case, collect_always: bool) -> Run {
    let file = case.file.to_string_lossy();
    // Nothing can stop the compiler, but the limit still names the program.
    let compile = || kringel::compile(&case.source, &file);
    let program = match with_time_limit(case, || (), compile) {
        Ok(program) => program,
        Err(error) if error.kind == CompileErrorKind::Unsupported => {
            return Run::Unsupported(Outcome {
                output: String::new(),
                error: error.message,
            });
        }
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
    let stop = engine.stop_handle();
    let result = with_time_limit(case, || stop.stop(), || engine.run(&program));
    let output = String::from_utf8(output.0.lock().unwrap().clone()).unwrap();
    let error = match result {
        Ok(()) => String::new(),
        Err(RunError::Python(error))
            if error.kind == Some(ErrorKind::NotImplementedError)
                && error.message.ends_with(UNSUPPORTED) =>
        {
            let error = error.message;
            return Run::Unsupported(Outcome { output, error });
        }
        Err(RunError::Python(error)) => {
            let name = error.type_name;
            if error.message.is_empty() {
                name
            } else {
                format!("{name}: {}", error.message)
            }
        }
        Err(error @ RunError::Limit(_)) => error.to_string(),
        // Nothing else asks for that.
        Err(RunError::Stopped) => return Run::TimeLimit,
    };
    Run::Ended(Outcome { output, error })
}

/// Calls `stop` if `run` takes too long. If that does not help, this ends the tests.
#[expect(
    clippy::exit,
    reason = "a thread that does not end cannot be stopped alone"
)]
fn with_time_limit<R>(case: &Case, stop: impl FnOnce() + Send, run: impl FnOnce() -> R) -> R {
    let (running, ended) = mpsc::channel::<()>();
    let is_late = move || ended.recv_timeout(*TIME_LIMIT) == Err(RecvTimeoutError::Timeout);
    thread::scope(|scope| {
        scope.spawn(move || {
            if !is_late() {
                return;
            }
            stop();
            if is_late() {
                let place = case.place();
                // The test framework hides `eprintln!` and shows it only at the end.
                let _ = writeln!(io::stderr(), "{place}\nKringel ignores a request to stop.");
                process::exit(1);
            }
        });
        // The other thread waits until this is dropped, also after a panic.
        let _running = running;
        run()
    })
}

/// Finds mistakes in the program itself. They would make both engines agree on nothing.
fn check_program(case: &Case, expected: &Outcome) -> Result<(), String> {
    let error = expected.error_type();
    if error == "TimeLimit" {
        return Err(format!("CPython did not end within {:?}.", *TIME_LIMIT));
    }
    match case.raises.as_deref() {
        None if !error.is_empty() => Err(format!(
            "CPython ends with an error. If the program is right, add `# raises: {error}` to \
             its comments. CPython:\n{}",
            expected.describe()
        )),
        Some(raises) if raises != error => Err(format!(
            "CPython does not end with the error `{raises}`. CPython:\n{}",
            expected.describe()
        )),
        None if case.type_only => Err("`# type only` needs `# raises:`.".to_owned()),
        None if expected.output.is_empty() => {
            Err("This program prints nothing, so it checks nothing.".to_owned())
        }
        _ => Ok(()),
    }
}

/// Checks a program that Kringel could not finish.
fn check_unsupported(case: &Case, expected: &Outcome, actual: &Outcome) -> Result<(), String> {
    let name = actual.error.strip_suffix(UNSUPPORTED);
    let name = name.unwrap_or(&actual.error);
    let Some(waits_for) = &case.waits_for else {
        return Err(format!(
            "Kringel does not support something yet. Until it does, add `# waits for: {name}` to \
             the comments."
        ));
    };
    if !expected.output.starts_with(&actual.output) {
        return Err(format!(
            "The output is wrong before Kringel stops because of `{name}`.\n{}",
            show_both(expected, actual)
        ));
    }
    if waits_for != name {
        return Err(format!(
            "The line `# waits for: {waits_for}` is outdated. Kringel stops because of `{name}`."
        ));
    }
    Ok(())
}

fn show_both(expected: &Outcome, actual: &Outcome) -> String {
    format!(
        "CPython:\n{}\nKringel:\n{}",
        expected.describe(),
        actual.describe()
    )
}

/// Compares one run of a program with `CPython`.
fn compare(case: &Case, expected: &Outcome, collect_always: bool) -> Result<(), String> {
    let run = panic::catch_unwind(AssertUnwindSafe(|| run_kringel(case, collect_always)));
    let actual = match run {
        Ok(Run::Ended(actual)) => actual,
        Ok(Run::Unsupported(actual)) => return check_unsupported(case, expected, &actual),
        Ok(Run::TimeLimit) => return Err(format!("Kringel did not end within {:?}.", *TIME_LIMIT)),
        Err(_) => return Err("Kringel panicked.".to_owned()),
    };
    let is_same_error = if case.type_only {
        actual.error_type() == expected.error_type()
    } else {
        actual.error == expected.error
    };
    if !is_same_error || actual.output != expected.output {
        return Err(show_both(expected, &actual));
    }
    case.waits_for.as_ref().map_or(Ok(()), |feature| {
        Err(format!(
            "The line `# waits for: {feature}` is outdated. The program works, so remove the line."
        ))
    })
}

fn check(case: &Case, expected: &Outcome) -> Result<(), String> {
    check_program(case, expected).map_err(|problem| format!("{}\n{problem}", case.place()))?;
    for collect_always in [false, true] {
        compare(case, expected, collect_always).map_err(|problem| {
            let mode = if collect_always {
                " (with a collection at every possible place)"
            } else {
                ""
            };
            format!("{}{mode}\n{problem}", case.place())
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
                    let mut result = check(case, expected);
                    if cfg!(windows) && result.is_err() {
                        result = check(case, &expected.without_details_of_windows());
                    }
                    if let Err(failure) = result {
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
