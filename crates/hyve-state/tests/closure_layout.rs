//! `sig()` reinterprets a handle as a closure (`src/callable.rs`). The size
//! and alignment check behind it runs when the code is compiled, so a closure
//! with another layout fails the build instead of the first call.
//!
//! Each test builds a fixture that includes `src/callable.rs` with the
//! `rustc` that runs this test (`cargo check` would not evaluate the check).

// Spawning `rustc` is not possible under Miri or on wasm32.
#![cfg(not(any(miri, all(target_arch = "wasm32", target_os = "unknown"))))]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn build(fixture: &str) -> (Output, PathBuf) {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(format!("{fixture}.rs"));
    let binary = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("{fixture}{}", std::env::consts::EXE_SUFFIX));
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let output = Command::new(rustc)
        .args(["--edition", "2024", "--crate-name", fixture, "-o"])
        .arg(&binary)
        .arg(&source)
        .output()
        .expect("run rustc");
    (output, binary)
}

#[test]
fn a_closure_with_another_layout_fails_the_build() {
    let (output, _) = build("wide_closure");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "the fixture built:\n{stderr}");
    assert!(
        stderr.contains("E0080")
            && stderr.contains("hyve-state: unexpected closure layout for callable signal handles"),
        "the build failed for another reason:\n{stderr}"
    );
}

#[test]
fn a_handle_shaped_like_a_signal_builds_and_reads() {
    let (output, binary) = build("handle_closure");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let run = Command::new(&binary).output().expect("run the fixture");
    assert!(run.status.success());
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "42");
}
