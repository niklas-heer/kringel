//! Enables direct-threaded tail-call dispatch only on targets and profiles where LLVM is
//! known to compile every handler transition as a sibling tail call.

use std::env;

fn main() {
    println!("cargo::rustc-check-cfg=cfg(kringel_tail_calls)");
    println!("cargo::rustc-check-cfg=cfg(kringel_no_tail_calls)");
    println!("cargo::rerun-if-changed=build.rs");

    let arch_ok = matches!(
        env::var("CARGO_CFG_TARGET_ARCH").as_deref(),
        Ok("aarch64" | "x86_64")
    );
    let not_windows = env::var_os("CARGO_CFG_WINDOWS").is_none()
        && env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows");
    let opt_level = env::var("OPT_LEVEL").unwrap_or_default();
    println!("cargo::rustc-env=KRINGEL_OPT_LEVEL={opt_level}");
    // Exclude opt-level 0 and 1: at opt-level 1 with fat LTO, LLVM missed sibling tail calls.
    let opt_ok = matches!(opt_level.as_str(), "2" | "3" | "s" | "z");
    let no_debug_assertions = env::var_os("CARGO_CFG_DEBUG_ASSERTIONS").is_none();
    let no_miri = env::var_os("CARGO_CFG_MIRI").is_none();
    let rustflags = env::var("CARGO_ENCODED_RUSTFLAGS").unwrap_or_default();
    let blocked_by_flags = env::var_os("CARGO_CFG_SANITIZE").is_some()
        || rustflags.contains("sanitizer=")
        || rustflags.contains("opt-level")
        || rustflags.contains("no-prepopulate-passes");
    let not_disabled = env::var_os("CARGO_CFG_KRINGEL_NO_TAIL_CALLS").is_none();

    let enabled = arch_ok
        && not_windows
        && opt_ok
        && no_debug_assertions
        && no_miri
        && !blocked_by_flags
        && not_disabled;

    println!(
        "cargo::rustc-env=KRINGEL_TAIL_CALLS_BLOCKED_BY_FLAGS={}",
        u8::from(blocked_by_flags)
    );
    println!(
        "cargo::rustc-env=KRINGEL_TAIL_CALLS_EXPECTED={}",
        u8::from(enabled)
    );
    if enabled {
        println!("cargo::rustc-cfg=kringel_tail_calls");
    }
}
