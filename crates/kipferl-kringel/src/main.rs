//! An opt-in host for Kipferl's script and compatibility runner interfaces.

mod files;
mod paths;

use std::{env, error::Error, fs, io, process::ExitCode};

use kringel::{CallbackError, Context, Engine, Module, load};
use kringel_compiler::{CompileMode, compile_with_mode};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const USAGE: &str = "usage: kipferl-kringel [--allow-files] [-c CODE | FILE] [ARGS...] | --check-syntax [--] FILE... | --version";
macro_rules! bundled {
    ($name:literal) => {
        include_bytes!(concat!(env!("OUT_DIR"), "/", $name, ".py.kr"))
    };
}

const MODULES: &[(&str, &[u8])] = &[
    ("argparse", bundled!("argparse")),
    ("bisect", bundled!("bisect")),
    ("contextlib", bundled!("contextlib")),
    ("csv", bundled!("csv")),
    ("heapq", bundled!("heapq")),
    ("io", bundled!("io")),
    ("itertools", bundled!("itertools")),
    ("json", bundled!("json")),
];

fn main() -> ExitCode {
    match run() {
        Ok(status) => ExitCode::from(status),
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<u8> {
    let mut arguments = env::args_os()
        .skip(1)
        .map(|arg| arg.into_string().map_err(|_| "arguments must be UTF-8"))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let files = arguments.first().is_some_and(|s| s == "--allow-files");
    if files {
        arguments.remove(0);
    }
    let Some((first, rest)) = arguments.split_first() else {
        return Err(USAGE.into());
    };
    match first.as_str() {
        "--version" if rest.is_empty() => {
            println!("kipferl-kringel {}", env!("CARGO_PKG_VERSION"));
            Ok(0)
        }
        "--version" => Err(USAGE.into()),
        "--check-syntax" => {
            let paths = if let Some((flag, paths)) = rest.split_first()
                && flag == "--"
            {
                paths
            } else {
                rest
            };
            if !(1..=1024).contains(&paths.len()) {
                return Err(USAGE.into());
            }
            for path in paths {
                compile_with_mode(&read_source(path)?, path, CompileMode::Statements)?;
            }
            Ok(0)
        }
        "-c" => {
            let (source, tail) = rest.split_first().ok_or(USAGE)?;
            let mut argv = vec![first.clone()];
            argv.extend_from_slice(tail);
            execute(source, "<string>", argv, false, files)
        }
        path => execute(&read_source(path)?, path, arguments.clone(), true, files),
    }
}

fn read_source(path: &str) -> Result<String> {
    use io::Read;
    const MAX: u32 = 128 * 1024 * 1024;
    let metadata = fs::metadata(path).map_err(|error| format!("{path}: {error}"))?;
    if !metadata.is_file() || metadata.len() > u64::from(MAX) {
        return Err(format!("{path}: expected a regular file of at most 128 MiB").into());
    }
    let file = fs::File::open(path)?;
    let mut source = String::new();
    if file.take(u64::from(MAX) + 1).read_to_string(&mut source)? > usize::try_from(MAX)? {
        return Err(format!("{path}: source exceeds 128 MiB").into());
    }
    Ok(source)
}

fn execute(
    source: &str,
    filename: &str,
    argv: Vec<String>,
    script: bool,
    files: bool,
) -> Result<u8> {
    let mut engine = Engine::builder().build();
    let result = run_main(&mut engine, source, filename, argv, script, files);
    let cleanup = engine.close();
    let status = result?;
    cleanup?;
    Ok(status)
}

fn run_main(
    engine: &mut Engine,
    source: &str,
    filename: &str,
    argv: Vec<String>,
    script: bool,
    files: bool,
) -> Result<u8> {
    let mut system = system(argv)?;
    if files {
        files::register(&mut system)?;
    }
    let sys = engine.register(system)?;
    engine.run_in(&sys, &load(bundled!("sys"))?)?;
    let main = engine.register(Module::new("__main__"))?;
    engine.run(&load(bundled!("host"))?)?;
    engine.call::<()>("_remember", ("__main__", main))?;
    if files {
        let os = engine.register(paths::module()?)?;
        engine.run_in(&os, &load(bundled!("os"))?)?;
        engine.call::<()>("_remember", ("os", os))?;
        let pathlib = engine.register(Module::new("pathlib"))?;
        engine.run_in(&pathlib, &load(bundled!("pathlib"))?)?;
        engine.call::<()>("_remember", ("pathlib", pathlib))?;
    }
    for &(name, bytes) in MODULES {
        let handle = engine.register(Module::new(name))?;
        engine.run_in(&handle, &load(bytes)?)?;
        engine.call::<()>("_remember", (name, handle))?;
    }
    Ok(engine.call("_start", (source, filename, script))?)
}

fn output(
    mut writer: impl io::Write + Send + 'static,
) -> impl FnMut(&mut Context<'_>, String) -> std::result::Result<usize, CallbackError> + Send {
    move |_, text| {
        writer
            .write_all(text.as_bytes())
            .and_then(|()| writer.flush())
            .map_err(|err| CallbackError::runtime_error(err.to_string()))?;
        Ok(text.chars().count())
    }
}

fn system(argv: Vec<String>) -> Result<Module> {
    let mut sys = Module::new("sys");
    sys.value("argv", argv)?;
    sys.value(
        "platform",
        match env::consts::OS {
            "macos" => "darwin",
            "windows" => "win32",
            other => other,
        },
    )?;
    sys.value("maxsize", isize::MAX)?;
    sys.value(
        "byteorder",
        if cfg!(target_endian = "little") {
            "little"
        } else {
            "big"
        },
    )?;
    sys.value(
        "executable",
        env::current_exe()?.to_string_lossy().into_owned(),
    )?;
    sys.try_function("_out", &["text"], output(io::stdout()))?;
    sys.try_function("_err", &["text"], output(io::stderr()))?;
    sys.try_function("_line", &[], |_: &mut Context<'_>| {
        let mut line = String::new();
        io::stdin()
            .read_line(&mut line)
            .map_err(|err| CallbackError::runtime_error(err.to_string()))?;
        Ok(line)
    })?;
    Ok(sys)
}
