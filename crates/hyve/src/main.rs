//! The `hyve` command (`docs/01-dx-and-dsl.md` §2). `cargo install hyve`
//! installs it; the commands themselves are in `hyve-cli`.

#[cfg(not(target_arch = "wasm32"))]
fn main() -> std::process::ExitCode {
    hyve_cli::run()
}

/// The command runs Cargo and the frameworks' tools, which a wasm32 host
/// does not have.
#[cfg(target_arch = "wasm32")]
fn main() {}
