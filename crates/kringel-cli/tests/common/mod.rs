//! What both test files need to start `kringel-run`.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::{env, fs};

/// Returns the command `kringel-run`.
///
/// It is built on its own, as it is for the measurements. In one build with
/// `kringel`, Cargo would give it the parser too.
pub fn kringel_run() -> Command {
    static PATH: OnceLock<PathBuf> = OnceLock::new();
    let path = PATH.get_or_init(|| {
        let target = Path::new(env!("CARGO_TARGET_TMPDIR")).parent().unwrap();
        let output = cargo()
            .args(["build", "--locked", "-p", "kringel-runner", "--target-dir"])
            .arg(target)
            .output()
            .unwrap();
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{error}");
        let name = format!("kringel-run{}", env::consts::EXE_SUFFIX);
        target.join("debug").join(name)
    });
    Command::new(path)
}

/// Returns the Cargo that runs this test.
pub fn cargo() -> Command {
    let mut command = Command::new(env::var_os("CARGO").unwrap());
    command.current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    command
}

/// Creates an empty folder for the files of one test.
pub fn folder(test: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("kringel-cli")
        .join(test);
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}
