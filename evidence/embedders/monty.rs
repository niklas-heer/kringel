use monty::MontyRun;
use monty_types::{CompileOptions, PrintWriter, ResourceTracker};
fn main() {
    let src = std::fs::read_to_string(std::env::args().nth(1).unwrap()).unwrap();
    let mut r = match MontyRun::new(src, "m.py", vec![], CompileOptions::default()) { Ok(r) => r, Err(e) => { eprintln!("{e}"); std::process::exit(1) } };
    if let Err(e) = r.run(vec![], ResourceTracker::default(), PrintWriter::Stdout) { eprintln!("{e}"); std::process::exit(1) }
}
