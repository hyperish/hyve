//! What `hyve build` gives the page's release build so that it ships small
//! (`docs/01-dx-and-dsl.md` §2, "페이지 크기").
//!
//! The page and the server are often one package (`fullstack`), so the
//! release profile cannot make one small without making the other slow.
//! The flags go instead to every `wasm32-unknown-unknown` compile of the
//! framework stages' `build`, and only there: Cargo adds
//! `CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS` to that target's compiles
//! and to nothing built for the host (the server, a desktop app, the
//! executable serge runs to list routes, build scripts, macros).
//!
//! Measured on the notes app of `apps/hyve-stack-bench` (serge 0.1.2): the
//! page went from 697 KiB (194.9 KiB gzip, 152.1 KiB brotli) to 427 KiB
//! (148.8 KiB gzip, 125.8 KiB brotli). Most of it is the symbol names
//! `strip` takes out; `opt-level=z` takes 15 KiB gzip more once
//! `codegen-units=1` lets it see the whole crate. Fat LTO added nothing,
//! and `wasm-opt -Oz` after these made the gzip slightly larger.

use std::path::{Path, PathBuf};

/// The variable Cargo reads the flags from.
pub(crate) const VAR: &str = "CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS";

/// Each flag, with the `[profile.release]` keys and `CARGO_PROFILE_RELEASE_*`
/// variables through which a project chooses that setting itself.
const FLAGS: [(&str, &[&str]); 3] = [
    ("-C opt-level=z", &["opt-level"]),
    ("-C codegen-units=1", &["codegen-units"]),
    // Names are what a stack trace in the browser shows; a project that
    // asks for debug information keeps them.
    ("-C strip=symbols", &["strip", "debug"]),
];

/// The value of [`VAR`] for the framework stages of a release `hyve build`
/// in the workspace at `root`, `env` being the environment: the flags the
/// project does not choose itself, before any it already gives the target
/// (so that its own win). None when it chooses them all, or when flags
/// set here would be ignored or would replace its own:
/// - `RUSTFLAGS` or `CARGO_ENCODED_RUSTFLAGS` set: Cargo then reads no
///   other flags;
/// - `build.rustflags` (in a `.cargo/config.toml` Cargo reads, or
///   `CARGO_BUILD_RUSTFLAGS`): Cargo reads it only when no target flags are
///   set, so setting [`VAR`] would drop it;
/// - a manifest or Cargo configuration hyve cannot read.
pub(crate) fn flags(root: &Path, env: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let set = |name: &str| env(name).is_some_and(|v| !v.trim().is_empty());
    if set("RUSTFLAGS") || set("CARGO_ENCODED_RUSTFLAGS") || set("CARGO_BUILD_RUSTFLAGS") {
        return None;
    }
    for file in config_files(root, env) {
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        if sets_build_rustflags(&text)? {
            return None;
        }
    }
    let manifest = std::fs::read_to_string(root.join("Cargo.toml")).ok()?;
    let chosen = release_keys(&manifest)?;
    let ours: Vec<&str> = FLAGS
        .iter()
        .filter(|(_, keys)| {
            !keys.iter().any(|key| {
                chosen.iter().any(|c| c == key)
                    || set(&format!(
                        "CARGO_PROFILE_RELEASE_{}",
                        key.replace('-', "_").to_uppercase()
                    ))
            })
        })
        .map(|(flag, _)| *flag)
        .collect();
    if ours.is_empty() {
        return None;
    }
    let mut value = ours.join(" ");
    if let Some(theirs) = env(VAR).filter(|v| !v.trim().is_empty()) {
        value.push(' ');
        value.push_str(theirs.trim());
    }
    Some(value)
}

/// The Cargo configuration files a `cargo` run in `root` reads: `.cargo/`
/// in `root` and every folder above it, then the Cargo home.
fn config_files(root: &Path, env: &dyn Fn(&str) -> Option<String>) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = root.ancestors().map(|d| d.join(".cargo")).collect();
    let home = env("CARGO_HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            env(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
                .filter(|h| !h.is_empty())
                .map(|h| Path::new(&h).join(".cargo"))
        });
    if let Some(home) = home {
        if !dirs.contains(&home) {
            dirs.push(home);
        }
    }
    dirs.iter()
        .flat_map(|d| [d.join("config.toml"), d.join("config")])
        .collect()
}

/// Whether a Cargo configuration sets `build.rustflags`; none when it
/// cannot be read and mentions rustflags at all.
fn sets_build_rustflags(text: &str) -> Option<bool> {
    match crate::manifest::keys_under(text, "build") {
        Ok(keys) => Some(keys.iter().any(|k| k == "rustflags")),
        Err(_) if text.contains("rustflags") => None,
        Err(_) => Some(false),
    }
}

/// The settings the manifest chooses in `[profile.release]`, its
/// per-package and build-script tables included (`opt-level` for
/// `package.notes.opt-level`); none when those tables cannot be read.
/// The rest of the manifest is not read: hyve cannot read `[[bin]]`.
fn release_keys(manifest: &str) -> Option<Vec<String>> {
    let keys = crate::manifest::keys_under(manifest, "profile.release").ok()?;
    Some(
        keys.iter()
            .filter_map(|k| k.rsplit('.').next().map(str::to_owned))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn project(manifest: &str, config: Option<&str>) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("Cargo.toml"), manifest).unwrap();
        if let Some(config) = config {
            std::fs::create_dir_all(dir.path().join(".cargo")).unwrap();
            std::fs::write(dir.path().join(".cargo/config.toml"), config).unwrap();
        }
        dir
    }

    fn with(dir: &Path, vars: &[(&str, &str)]) -> Option<String> {
        // The Cargo home is the project's own folder: the machine's
        // configuration plays no part.
        let mut env: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        env.entry("CARGO_HOME".into())
            .or_insert_with(|| dir.join("cargo-home").display().to_string());
        flags(dir, &|k| env.get(k).cloned())
    }

    const PACKAGE: &str = "[package]\nname = \"notes\"\nversion = \"0.1.0\"\n";

    #[test]
    fn a_project_that_chooses_nothing_gets_all_three() {
        let d = project(PACKAGE, None);
        assert_eq!(
            with(d.path(), &[]).as_deref(),
            Some("-C opt-level=z -C codegen-units=1 -C strip=symbols")
        );
        // Target flags of its own stay, after ours.
        let d = project(
            PACKAGE,
            Some("[target.wasm32-unknown-unknown]\nrustflags = [\"--cfg\", \"x\"]\n"),
        );
        assert_eq!(
            with(d.path(), &[(VAR, "--cfg getrandom_backend=\"wasm_js\"")]).as_deref(),
            Some(
                "-C opt-level=z -C codegen-units=1 -C strip=symbols --cfg getrandom_backend=\"wasm_js\""
            )
        );
    }

    #[test]
    fn the_manifests_hyve_init_writes_are_read() {
        // `[[bin]]`, which hyve cannot read, is not in the way.
        let manifest = "[package]\nname = \"notes\"\n\n[features]\nserver = []\n\n\
                        [lib]\ncrate-type = [\"cdylib\", \"rlib\"]\n\n[[bin]]\n\
                        name = \"notes-server\"\npath = \"src/bin/server.rs\"\n\
                        required-features = [\"server\"]\n\n[dependencies]\nserge = \"=0.1.2\"\n";
        let d = project(manifest, None);
        assert_eq!(
            with(d.path(), &[]).as_deref(),
            Some("-C opt-level=z -C codegen-units=1 -C strip=symbols")
        );
        let d = project(
            &format!("{manifest}\n[profile.release]\nstrip = \"debuginfo\"\n"),
            None,
        );
        assert_eq!(
            with(d.path(), &[]).as_deref(),
            Some("-C opt-level=z -C codegen-units=1")
        );
        // Dotted keys in a table above, and before the first header.
        let d = project(
            &format!("{manifest}\n[profile]\nrelease.opt-level = 2\n"),
            None,
        );
        assert_eq!(
            with(d.path(), &[]).as_deref(),
            Some("-C codegen-units=1 -C strip=symbols")
        );
        let d = project(
            &format!("profile.release.codegen-units = 8\n{manifest}"),
            None,
        );
        assert_eq!(
            with(d.path(), &[]).as_deref(),
            Some("-C opt-level=z -C strip=symbols")
        );
        // A quoted package name.
        let d = project(
            &format!("{manifest}\n[profile.release.package.\"*\"]\nopt-level = 3\n"),
            None,
        );
        assert_eq!(
            with(d.path(), &[]).as_deref(),
            Some("-C codegen-units=1 -C strip=symbols")
        );
        // The profile tables themselves unreadable: nothing is set.
        let d = project(
            &format!("{manifest}\n[profile.release]\nopt-level = \"\"\"\nz\n\"\"\"\n"),
            None,
        );
        assert_eq!(with(d.path(), &[]), None);
    }

    #[test]
    fn what_a_project_chooses_itself_is_left_to_it() {
        let d = project(
            &format!("{PACKAGE}\n[profile.release]\nopt-level = 3\ndebug = true\n"),
            None,
        );
        assert_eq!(with(d.path(), &[]).as_deref(), Some("-C codegen-units=1"));
        let d = project(
            &format!("{PACKAGE}\n[profile.release.package.notes]\ncodegen-units = 4\n"),
            None,
        );
        assert_eq!(
            with(d.path(), &[]).as_deref(),
            Some("-C opt-level=z -C strip=symbols")
        );
        let d = project(PACKAGE, None);
        assert_eq!(
            with(d.path(), &[("CARGO_PROFILE_RELEASE_OPT_LEVEL", "s")]).as_deref(),
            Some("-C codegen-units=1 -C strip=symbols")
        );
        let d = project(
            &format!(
                "{PACKAGE}\n[profile.release]\nopt-level = \"s\"\ncodegen-units = 1\nstrip = false\n"
            ),
            None,
        );
        assert_eq!(with(d.path(), &[]), None);
    }

    #[test]
    fn nothing_is_set_where_it_would_be_ignored_or_drop_a_projects_flags() {
        let d = project(PACKAGE, None);
        for var in [
            "RUSTFLAGS",
            "CARGO_ENCODED_RUSTFLAGS",
            "CARGO_BUILD_RUSTFLAGS",
        ] {
            assert_eq!(with(d.path(), &[(var, "-C target-cpu=mvp")]), None, "{var}");
        }
        // Empty is not set.
        assert!(with(d.path(), &[("RUSTFLAGS", "")]).is_some());
        let d = project(PACKAGE, Some("[build]\nrustflags = [\"--cfg\", \"x\"]\n"));
        assert_eq!(with(d.path(), &[]), None);
        // In a folder above, or in the Cargo home.
        let above = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(above.path().join(".cargo")).unwrap();
        std::fs::write(
            above.path().join(".cargo/config.toml"),
            "build.rustflags = [\"--cfg\", \"x\"]\n",
        )
        .unwrap();
        std::fs::create_dir_all(above.path().join("notes")).unwrap();
        std::fs::write(above.path().join("notes/Cargo.toml"), PACKAGE).unwrap();
        assert_eq!(with(&above.path().join("notes"), &[]), None);
        let home = tempfile::tempdir().unwrap();
        std::fs::write(
            home.path().join("config.toml"),
            "[build]\nrustflags = \"--cfg x\"\n",
        )
        .unwrap();
        let d = project(PACKAGE, None);
        assert_eq!(
            with(
                d.path(),
                &[("CARGO_HOME", &home.path().display().to_string())]
            ),
            None
        );
        // A configuration hyve cannot read that may set them.
        let d = project(
            PACKAGE,
            Some("[build]\nrustflags = \"\"\"\n--cfg x\n\"\"\"\n"),
        );
        assert_eq!(with(d.path(), &[]), None);
        // One that cannot set them is no reason.
        let d = project(PACKAGE, Some("[env]\nNOTE = \"\"\"\nmore\n\"\"\"\n"));
        assert!(with(d.path(), &[]).is_some());
        // Nor are target flags, which Cargo joins with ours.
        let d = project(
            PACKAGE,
            Some("[target.'cfg(target_arch = \"wasm32\")']\nrustflags = [\"--cfg\", \"x\"]\n"),
        );
        assert!(with(d.path(), &[]).is_some());
    }
}
