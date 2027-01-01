//! Gives the program the stack that the engine needs.

use std::env;

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    // The main thread of a Windows program has 1 MB unless the file asks for more. The engine
    // needs 2 MB. Linux and macOS use 8 MB, so nested programs get equally far everywhere.
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let argument = match env::var("CARGO_CFG_TARGET_ENV").as_deref() {
            Ok("msvc") => "/STACK:8388608",
            _ => "-Wl,--stack,8388608",
        };
        println!("cargo::rustc-link-arg-bins={argument}");
    }
}
