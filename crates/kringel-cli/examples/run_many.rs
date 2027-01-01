//! Runs many programs, each in a new engine, for `scripts/compare_random.py`.
//!
//! Usage: `run_many [--always] SECONDS`. `--always` collects garbage at every possible place.
//! A program that takes longer than SECONDS gets the error `TimeLimit`.
//!
//! Standard input holds the programs, each after a line with its length in bytes. For each
//! one, standard output gets a line with the lengths of the output and of the error, and then
//! both texts. If a program ends this process, the reader knows which one it was.

#![allow(
    clippy::panic,
    clippy::unwrap_used,
    reason = "this is a tool for tests, and a panic shows the mistake"
)]

use std::io::{self, BufRead, BufReader, Read, Write};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use std::{env, process, thread};

use kringel::{Engine, RunError, compile};

/// The name in tracebacks. No such file exists, so `CPython` shows no source lines either.
const FILE_NAME: &str = "random_program.py";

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

fn main() {
    let mut arguments: Vec<String> = env::args().skip(1).collect();
    let collect_always = arguments
        .first()
        .is_some_and(|argument| argument == "--always");
    if collect_always {
        arguments.remove(0);
    }
    let [seconds] = arguments.as_slice() else {
        panic!("usage: run_many [--always] SECONDS");
    };
    let limit = Duration::from_secs(seconds.parse().unwrap());

    let mut input = BufReader::new(io::stdin());
    let mut results = io::stdout();
    let mut length = String::new();
    while input.read_line(&mut length).unwrap() != 0 {
        let mut source = vec![0; length.trim_end().parse().unwrap()];
        input.read_exact(&mut source).unwrap();
        length.clear();
        let source = String::from_utf8(source).unwrap();
        let (output, error) = run(&source, collect_always, limit);
        writeln!(results, "{} {}", output.len(), error.len()).unwrap();
        results.write_all(&output).unwrap();
        results.write_all(error.as_bytes()).unwrap();
        results.flush().unwrap();
    }
}

fn run(source: &str, collect_always: bool, limit: Duration) -> (Vec<u8>, String) {
    let program = match compile(source, FILE_NAME) {
        Ok(program) => program,
        Err(error) => return (Vec::new(), error.to_string()),
    };
    let output = Output::default();
    let mut engine = Engine::builder()
        .output(output.clone())
        .collect_always(collect_always)
        .build();
    let stop = engine.stop_handle();
    let (running, ended) = mpsc::channel::<()>();
    let result = thread::scope(|scope| {
        scope.spawn(move || {
            let is_late = || ended.recv_timeout(limit) == Err(RecvTimeoutError::Timeout);
            if is_late() {
                stop.stop();
                if is_late() {
                    eprintln!("this program ignores a request to stop");
                    process::abort();
                }
            }
        });
        // The other thread waits until this is dropped, also after a panic.
        let _running = running;
        engine.run(&program)
    });
    let error = match result {
        Ok(()) => String::new(),
        Err(RunError::Stopped) => "TimeLimit".to_owned(),
        Err(error) => error.to_string(),
    };
    let output = output.0.lock().unwrap().clone();
    (output, error)
}
