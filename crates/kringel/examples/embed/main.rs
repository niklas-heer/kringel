//! Register a Rust closure, then call Python in two independent engines.
//! With the compiler disabled, supply a compiled copy of greet.py.

use std::{error::Error, thread};

mod tools;
use kringel::{ErrorKind, HostError, RunError, VerifiedProgram};
use tools::engine;

type Result<T> = std::result::Result<T, Box<dyn Error>>;
type Reply = (u64, String);

fn program() -> Result<VerifiedProgram> {
    if let Some(path) = std::env::args_os().nth(1) {
        return Ok(kringel::load(&std::fs::read(path)?)?);
    }
    #[cfg(feature = "compiler")]
    return Ok(kringel::compile(include_str!("greet.py"), "greet.py")?);
    #[cfg(not(feature = "compiler"))]
    Err("pass a compiled copy of greet.py or enable the compiler feature".into())
}

fn main() -> Result<()> {
    let code = program()?;
    let mut first = engine("A: ".into(), &code)?;
    let mut second = engine("B: ".into(), &code)?;
    let reply: Reply = first.call("greet", ("Ada",))?;
    println!("{reply:?}");
    let greet = first.get("greet")?;
    first.collect()?;
    println!("{:?}", first.call_handle::<Reply>(&greet, ("",))?);
    println!("{:?}", first.call_handle::<Reply>(&greet, ("Ada",))?);
    if !matches!(
        second.call_handle::<Reply>(&greet, ("Ada",)),
        Err(HostError::InvalidHandle)
    ) {
        return Err("a handle crossed engines".into());
    }
    thread::spawn(move || -> std::result::Result<(), HostError> {
        println!("{:?}", second.call::<Reply>("greet", ("Ada",))?);
        Ok(second.close()?)
    })
    .join()
    .map_err(|_| "worker panicked")??;
    match first.call::<()>("fail", ()) {
        Err(HostError::Run(RunError::Python(error)))
            if error.kind == Some(ErrorKind::LookupError) =>
        {
            println!("{error}");
        }
        _ => return Err("expected LookupError".into()),
    }
    println!("{:?}", first.call::<Reply>("greet", ("Ada",))?);
    first.close()?;
    Ok(())
}
