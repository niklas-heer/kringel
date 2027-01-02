//! Time repeated calls after linking a stored program and warming up the engine.

use std::{env, error::Error, fs, hint::black_box, time::Instant};

use kringel::{Engine, HostError, load};

type Rows = Vec<(u64, (bool, String))>;

fn measure<T>(
    label: &str,
    count: u32,
    mut work: impl FnMut() -> Result<T, HostError>,
) -> Result<(), HostError> {
    black_box(work()?);
    let start = Instant::now();
    for _ in 0..count {
        black_box(work()?);
    }
    let nanos = start.elapsed().as_nanos();
    println!("{label},{count},{nanos}");
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let path = env::args().nth(1).ok_or("missing compiled host_calls.py")?;
    let program = load(&fs::read(path)?)?;
    let mut vm = Engine::builder().build();
    vm.run(&program)?;
    let handle = vm.get("increment")?;
    if vm.call::<u64>("increment", (41,))? != 42 || vm.call_handle::<u64>(&handle, (41,))? != 42 {
        return Err("wrong increment result".into());
    }
    let rows: Rows = vm.call("nested", ())?;
    if rows.len() != 1000 || rows.last() != Some(&(999, (true, "value".to_owned()))) {
        return Err("wrong nested result".into());
    }
    drop(rows);
    println!("workload,iterations,total_ns");
    measure("name", 100_000, || vm.call::<u64>("increment", (41,)))?;
    measure("handle", 100_000, || vm.call_handle::<u64>(&handle, (41,)))?;
    measure("nested", 1000, || vm.call::<Rows>("nested", ()))?;
    measure("collect", 100, || Ok(vm.collect()?))?;
    let handles = (0..10_000)
        .map(|_| vm.get("increment"))
        .collect::<Result<Vec<_>, _>>()?;
    measure("collect_10000", 100, || Ok(vm.collect()?))?;
    drop(handles);
    vm.close()?;
    Ok(())
}
