//! Compile the bundled modules once so each script only pays for loading them.
use std::{env, error::Error, fs, path::PathBuf};

fn main() -> Result<(), Box<dyn Error>> {
    let output = PathBuf::from(env::var_os("OUT_DIR").ok_or("missing build directory")?);
    println!("cargo:rerun-if-changed=python");
    for entry in fs::read_dir("python")? {
        let path = entry?.path();
        if path.extension().is_some_and(|ext| ext == "py") {
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or("invalid module name")?;
            let program = kringel_compiler::compile(&fs::read_to_string(&path)?, name)?;
            fs::write(output.join(format!("{name}.kr")), program.to_bytes())?;
        }
    }
    Ok(())
}
