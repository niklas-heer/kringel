//! Linux resident memory while a host repeatedly runs stored Python.
//! Start a new process for each workload. The caller supplies compiled files.

use std::{env, error::Error, fs, io};

use kringel::{Engine, load};

fn sample(stage: &str) -> io::Result<()> {
    let status = fs::read_to_string("/proc/self/status")?;
    let kib = |key| {
        status
            .lines()
            .find_map(|line| line.strip_prefix(key))
            .and_then(|value| value.split_ascii_whitespace().next())
            .ok_or_else(|| io::Error::other("missing process memory counter"))
    };
    println!(
        "{stage} {} {} {}",
        kib("VmRSS:")?,
        kib("VmHWM:")?,
        kib("RssAnon:")?
    );
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = env::args().skip(1);
    let mode = args.next().ok_or("missing workload")?;
    let bytes = fs::read(args.next().ok_or("missing program")?)?;
    let program = load(&bytes)?;
    let small = load(&fs::read(args.next().ok_or("missing small program")?)?)?;
    let mut engine = Engine::builder().output(io::sink()).build();
    let mut handles = Vec::new();
    println!("stage resident_KiB peak_KiB anonymous_KiB");
    sample("start")?;
    match mode.as_str() {
        "distinct" => {
            for _ in 0..4096 {
                engine.run(&load(&bytes)?)?;
            }
        }
        "same" => {
            for _ in 0..10_000 {
                engine.run(&program)?;
            }
        }
        "handles" => {
            engine.run(&program)?;
            for _ in 0..10_000 {
                handles.push(engine.get("f")?);
            }
            engine.collect()?;
        }
        "burst" => engine.run(&program)?,
        _ => return Err("unknown workload".into()),
    }
    sample("work")?;
    drop(handles);
    engine.collect()?;
    sample("collected")?;
    if mode != "distinct" {
        for _ in 0..1_000 {
            engine.run(&small)?;
        }
        engine.collect()?;
        sample("small")?;
    }
    engine.close()?;
    sample("closed")?;
    Ok(())
}
