//! The CLI common contract (`docs/01-dx-and-dsl.md` §2), against throwaway
//! workspaces. Nested `cargo` runs are offline and use their own target
//! directory.
//!
//! The executable under test is this package's own: `cargo install hyve`
//! installs it.

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};

fn temp(files: &[(&str, &str)]) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let d = std::env::temp_dir().join(format!(
        "hyve-cli-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&d);
    for (name, text) in files {
        let path = d.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn hyve(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_hyve"))
        .args(args)
        .current_dir(dir)
        .env("CARGO_TARGET_DIR", dir.join("target"))
        .env("CARGO_NET_OFFLINE", "true")
        .output()
        .unwrap()
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn package(name: &str, lib: &str) -> [(String, String); 2] {
    [
        (
            "Cargo.toml".into(),
            format!(
                "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n"
            ),
        ),
        ("src/lib.rs".into(), lib.into()),
    ]
}

fn crate_dir(name: &str, lib: &str) -> PathBuf {
    let files = package(name, lib);
    temp(
        &files
            .iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect::<Vec<_>>(),
    )
}

#[test]
fn help_and_version() {
    let d = temp(&[]);
    let o = hyve(&d, &["--version"]);
    assert!(o.status.success());
    assert_eq!(
        String::from_utf8_lossy(&o.stdout).trim(),
        concat!("hyve ", env!("CARGO_PKG_VERSION"))
    );
    // The overview: one line per command, and no colour into a pipe.
    let help = String::from_utf8_lossy(&hyve(&d, &["--help"]).stdout).into_owned();
    assert!(help.contains("Usage: hyve <command>"), "{help}");
    for command in ["init", "dev", "test", "build", "lint", "codegen", "update"] {
        assert!(
            help.lines()
                .any(|line| line.trim_start().starts_with(command)),
            "{command}: {help}"
        );
    }
    assert!(!help.contains("not in this release"), "{help}");
    assert!(!help.contains('\u{1b}'), "{help:?}");
    // Bare `hyve` shows the same and is not an error.
    let o = hyve(&d, &[]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(String::from_utf8_lossy(&o.stdout), help);
    assert!(stderr(&o).is_empty(), "{}", stderr(&o));
    // A command's own page has its options.
    for args in [["dev", "--help"], ["help", "dev"]] {
        let o = hyve(&d, &args);
        assert!(o.status.success(), "{}", stderr(&o));
        let page = String::from_utf8_lossy(&o.stdout).into_owned();
        for option in ["--web", "--native", "--no-install", "--verbose"] {
            assert!(page.contains(option), "{option}: {page}");
        }
    }
    let page = String::from_utf8_lossy(&hyve(&d, &["init", "--help"]).stdout).into_owned();
    for option in ["--template", "--platforms", "--yes", "--force"] {
        assert!(page.contains(option), "{option}: {page}");
    }
    assert!(
        !d.join("Cargo.toml").exists(),
        "`init --help` writes nothing"
    );
}

#[test]
fn unknown_commands_and_options_are_usage_errors() {
    let d = temp(&[]);
    let o = hyve(&d, &["tset"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(
        stderr(&o).contains("unknown command `tset`")
            && stderr(&o).contains("did you mean `hyve test`?"),
        "{}",
        stderr(&o)
    );

    let o = hyve(&d, &["test", "--relase"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(
        stderr(&o).contains("did you mean `--release`?"),
        "{}",
        stderr(&o)
    );
    assert_eq!(
        hyve(&d, &["build", "--release"]).status.code(),
        Some(2),
        "build is optimized by default; --release is unknown"
    );
    assert_eq!(hyve(&d, &["codegen", "--fix"]).status.code(), Some(2));
    assert_eq!(hyve(&d, &["dev", "--desktop"]).status.code(), Some(2));
    let o = hyve(&d, &["preview", "--web"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(
        stderr(&o).contains("renamed to `hyve dev`"),
        "{}",
        stderr(&o)
    );
    assert_eq!(hyve(&d, &["lint", "--fix"]).status.code(), Some(2));
}

#[test]
fn unknown_templates_are_usage_errors() {
    let d = temp(&[]);
    let o = hyve(&d, &["init", "--template", "fullstak"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(
        stderr(&o).contains("did you mean `fullstack`?"),
        "{}",
        stderr(&o)
    );
    assert_eq!(hyve(&d, &["init", "--template"]).status.code(), Some(2));
}

#[test]
fn lint_runs_format_and_clippy_on_the_workspace() {
    let d = crate_dir("linted", "pub fn answer() -> i32 {\n    42\n}\n");
    let clean = hyve(&d, &["lint"]);
    assert!(clean.status.success(), "{}", stderr(&clean));
    std::fs::write(d.join("src/lib.rs"), "pub fn unformatted()->i32{3}\n").unwrap();
    assert!(!hyve(&d, &["lint"]).status.success());
    std::fs::write(
        d.join("src/lib.rs"),
        "pub fn answer() -> i32 {\n    return 42;\n}\n",
    )
    .unwrap();
    let clippy = hyve(&d, &["lint"]);
    assert!(!clippy.status.success());
    assert!(stderr(&clippy).contains("return"), "{}", stderr(&clippy));
}

#[test]
fn init_writes_a_template_and_never_overwrites() {
    let d = temp(&[]);
    // Nobody can be asked here (no terminal), so the defaults are used and
    // said: a full-stack app for the web. The directory names the package.
    let o = hyve(&d, &["init", "notes-app"]);
    assert!(o.status.success(), "{}", stderr(&o));
    let next = String::from_utf8_lossy(&o.stdout).into_owned();
    assert!(
        next.contains("Created notes-app") && next.contains("full-stack app for web"),
        "{next}"
    );
    assert!(next.contains("the defaults"), "{next}");
    // What to type next, each on a line of its own, with no option to know.
    let typed: Vec<&str> = next.lines().map(str::trim).collect();
    assert!(typed.contains(&"cd notes-app"), "{next}");
    assert!(
        typed.iter().any(|line| line.starts_with("hyve dev  ")),
        "{next}"
    );
    assert!(!next.contains('\u{1b}'), "no colour into a pipe: {next:?}");
    assert!(
        !next.contains(&*d.to_string_lossy()),
        "paths are relative: {next}"
    );
    let app = d.join("notes-app");
    let manifest = std::fs::read_to_string(app.join("Cargo.toml")).unwrap();
    assert!(manifest.contains("name = \"notes-app\""), "{manifest}");
    // Nothing of a platform nobody chose.
    assert!(!app.join("ios").exists(), "no iOS project unless chosen");
    assert!(!app.join("src/main.rs").exists(), "no desktop executable");
    assert!(
        manifest.contains("web = true") && manifest.contains("desktop = false"),
        "{manifest}"
    );
    for absent in ["metadata.ios", "metadata.android", "metadata.packager"] {
        assert!(!manifest.contains(absent), "{absent}: {manifest}");
    }
    assert!(
        manifest.contains("[package.metadata.orbic.server]"),
        "{manifest}"
    );
    assert!(manifest.contains("[package.metadata.serge]"), "{manifest}");
    for f in [
        "hyve.toml",
        ".gitignore",
        "migrations/0001_notes.sql",
        "src/notes.rs",
        "src/bin/server.rs",
    ] {
        assert!(app.join(f).is_file(), "{f}");
    }

    // A second run refuses, names the files, and writes nothing.
    std::fs::write(app.join("src/lib.rs"), "// mine\n").unwrap();
    let o = hyve(&d, &["init", "notes-app"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(
        stderr(&o).contains("already exist")
            && stderr(&o).contains("src/lib.rs")
            && stderr(&o).contains("--force"),
        "{}",
        stderr(&o)
    );
    assert_eq!(
        std::fs::read_to_string(app.join("src/lib.rs")).unwrap(),
        "// mine\n"
    );
    // `--force` overwrites.
    let o = hyve(&d, &["init", "--force", "notes-app"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert_ne!(
        std::fs::read_to_string(app.join("src/lib.rs")).unwrap(),
        "// mine\n"
    );

    // The other templates, in the working directory.
    let svc = d.join("svc");
    std::fs::create_dir(&svc).unwrap();
    let o = hyve(&svc, &["init", "--template", "orbic-service"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(svc.join("migrations/0001_notes.sql").is_file());
    assert!(!svc.join("src/notes.rs").exists());
    let o = hyve(&d, &["init", "--template", "serge-app", "ui"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(
        !d.join("ui/hyve.toml").exists(),
        "a UI-only app needs no hyve.toml"
    );

    assert!(!d.join("ui/ios").exists() && !d.join("ui/src/main.rs").exists());

    // The platforms that were asked for, and only those.
    let o = hyve(
        &d,
        &[
            "init",
            "phone",
            "--template",
            "serge-app",
            "--platforms",
            "ios,desktop",
        ],
    );
    assert!(o.status.success(), "{}", stderr(&o));
    let said = String::from_utf8_lossy(&o.stdout).into_owned();
    assert!(said.contains("UI app for desktop, ios"), "{said}");
    assert!(!said.contains("the defaults"), "{said}");
    let manifest = std::fs::read_to_string(d.join("phone/Cargo.toml")).unwrap();
    assert!(d.join("phone/ios/App.xcodeproj/project.pbxproj").is_file());
    assert!(d.join("phone/src/main.rs").is_file());
    assert!(
        manifest.contains("web = false")
            && manifest.contains("desktop = true")
            && manifest.contains("[package.metadata.ios]")
            && !manifest.contains("wasm-bindgen")
            && !manifest.contains("metadata.android"),
        "{manifest}"
    );
    let o = hyve(&d, &["init", "tv", "--platforms", "web,tvos"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(
        stderr(&o).contains("unknown platform `tvos`"),
        "{}",
        stderr(&o)
    );
    let o = hyve(
        &d,
        &[
            "init",
            "api",
            "--template",
            "orbic-service",
            "--platforms",
            "web",
        ],
    );
    assert_eq!(o.status.code(), Some(2));
    assert!(!d.join("tv").exists() && !d.join("api").exists());

    // A directory that cannot name a package.
    let o = hyve(&d, &["init", "1app"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(!d.join("1app").exists());
}

#[test]
fn commands_outside_a_workspace_fail() {
    let d = temp(&[]);
    for cmd in ["test", "build", "codegen"] {
        let o = hyve(&d, &[cmd]);
        assert_eq!(o.status.code(), Some(1), "{cmd}");
        assert!(
            stderr(&o).contains("no Cargo workspace here"),
            "{cmd}: {}",
            stderr(&o)
        );
    }
}

#[test]
fn test_and_build_exit_codes_follow_cargo() {
    let pass = crate_dir("passing", "#[test]\nfn ok() {}\n");
    let o = hyve(&pass, &["test", "--", "--quiet"]);
    assert!(o.status.success(), "{}", stderr(&o));
    // Run from a subdirectory: the enclosing workspace is found.
    assert!(hyve(&pass.join("src"), &["test"]).status.success());

    let fail = crate_dir("failing", "#[test]\nfn broken() { panic!(\"no\") }\n");
    let o = hyve(&fail, &["test"]);
    assert_eq!(o.status.code(), Some(101), "cargo test's own exit code");

    let o = hyve(&pass, &["build"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(pass.join("target/release").is_dir(), "optimized by default");
    let o = hyve(&pass, &["build", "--debug", "-p", "passing"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(pass.join("target/debug").is_dir());
    let o = hyve(&pass, &["build", "-p", "nope"]);
    assert_ne!(o.status.code(), Some(0));

    let broken = crate_dir("broken", "pub fn f() -> u32 { \"x\" }\n");
    assert_eq!(
        hyve(&broken, &["build", "--debug"]).status.code(),
        Some(101)
    );
}

#[test]
fn test_enables_declared_server_features_for_selected_packages() {
    let d = temp(&[
        (
            "Cargo.toml",
            "[workspace]\nmembers = [\"notes-app\", \"ui\"]\nexclude = [\"legacy\"]\nresolver = \"3\"\n",
        ),
        (
            "notes-app/Cargo.toml",
            r#"
[package]
name = "notes-app"
version = "0.1.0"
edition = "2024"
[features]
server = []
sqlite = []
[package.metadata.orbic.server]
features = ["server", "sqlite"]
"#,
        ),
        ("notes-app/src/lib.rs", ""),
        (
            "notes-app/tests/notes.rs",
            "#![cfg(all(feature = \"server\", feature = \"sqlite\"))]\n#[test] fn notes() {}",
        ),
        (
            "ui/Cargo.toml",
            r#"
[package]
name = "ui"
version = "0.1.0"
edition = "2024"
[features]
server = []
[dependencies]
legacy = { package = "notes-app", path = "../legacy" }
"#,
        ),
        (
            "ui/src/lib.rs",
            "#[cfg(feature = \"server\")] compile_error!(\"unexpected server feature\");\n#[test] fn renders() {}",
        ),
        (
            "legacy/Cargo.toml",
            "[package]\nname = \"notes-app\"\nversion = \"0.0.1\"\nedition = \"2024\"",
        ),
        ("legacy/src/lib.rs", "#[test] fn legacy() {}"),
    ]);

    for (args, expected) in [
        (vec!["test"], vec!["notes", "renders"]),
        (
            vec!["test", "-p", "notes-*", "--", "--exact", "notes"],
            vec!["notes"],
        ),
        (vec!["test", "-p", "ui"], vec!["renders"]),
        (vec!["test", "-p", "notes-app@0.0.1"], vec!["legacy"]),
    ] {
        let o = hyve(&d, &args);
        assert!(o.status.success(), "{args:?}: {}", stderr(&o));
        let stdout = String::from_utf8_lossy(&o.stdout);
        for test in ["notes", "renders", "legacy"] {
            assert_eq!(
                stdout.contains(&format!("test {test} ... ok")),
                expected.contains(&test),
                "{args:?}: {stdout}"
            );
        }
    }
}

#[test]
fn codegen_without_frameworks_has_nothing_to_do() {
    let d = crate_dir("plain", "");
    assert!(hyve(&d, &["codegen"]).status.success());
    assert!(hyve(&d, &["codegen", "--check"]).status.success());
}

#[test]
#[ignore = "requires oasdiff v1.41.0 on PATH or HYVE_OASDIFF"]
fn lint_compares_a_fresh_export_against_the_released_api() {
    let root = crate_dir("api_fixture", "");
    let mut toml = std::fs::read_to_string(root.join("Cargo.toml")).unwrap();
    toml.push_str("\n[workspace.metadata.hyve.api]\nbaseline='released.json'\npackage='api_fixture'\nexample='contract'\n");
    std::fs::write(root.join("Cargo.toml"), toml).unwrap();
    std::fs::create_dir_all(root.join("examples")).unwrap();
    std::fs::write(
        root.join("examples/contract.rs"),
        "fn main() {\n    println!(\"{}\", include_str!(\"../current.json\"));\n}\n",
    )
    .unwrap();
    std::fs::write(root.join("src/lib.rs"), "\n").unwrap();
    let base = r#"{"openapi":"3.1.0","info":{"title":"Notes","version":"1.0.0"},"paths":{"/notes":{"get":{"parameters":[],"responses":{"200":{"description":"OK"}}}}}}"#;
    std::fs::write(root.join("released.json"), base).unwrap();
    let optional=base.replace(r#""parameters":[]"#,r#""parameters":[{"name":"search","in":"query","required":false,"schema":{"type":"string"}}]"#);
    std::fs::write(root.join("current.json"), &optional).unwrap();
    let passing = hyve(&root, &["lint"]);
    assert!(passing.status.success(), "{}", stderr(&passing));
    std::fs::write(
        root.join("current.json"),
        optional.replace("\"required\":false", "\"required\":true"),
    )
    .unwrap();
    for args in [
        vec!["lint"],
        vec!["lint", "--schema", "released.json", "current.json"],
    ] {
        let failing = hyve(&root, &args);
        assert_eq!(failing.status.code(), Some(1));
        let diagnostic = format!(
            "{}{}",
            String::from_utf8_lossy(&failing.stdout),
            stderr(&failing)
        );
        assert!(
            diagnostic.contains("search") && diagnostic.contains("/notes"),
            "{diagnostic}"
        );
    }
}

/// A workspace whose member depends on `orbic` (and `serge`) at the given
/// versions, through local stand-ins.
fn framework_workspace(orbic: &str, serge: Option<&str>) -> PathBuf {
    let serge_dep = serge.map_or(String::new(), |_| "serge = { path = \"serge\" }\n".into());
    let mut files = vec![
        (
            "Cargo.toml".to_owned(),
            format!(
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\norbic = {{ path = \"orbic\" }}\n{serge_dep}\n[workspace]\n"
            ),
        ),
        ("src/lib.rs".to_owned(), String::new()),
        (
            "orbic/Cargo.toml".to_owned(),
            format!("[package]\nname = \"orbic\"\nversion = \"{orbic}\"\nedition = \"2024\"\n"),
        ),
        ("orbic/src/lib.rs".to_owned(), String::new()),
    ];
    if let Some(v) = serge {
        files.push((
            "serge/Cargo.toml".to_owned(),
            format!("[package]\nname = \"serge\"\nversion = \"{v}\"\nedition = \"2024\"\n"),
        ));
        files.push(("serge/src/lib.rs".to_owned(), String::new()));
    }
    temp(
        &files
            .iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect::<Vec<_>>(),
    )
}

/// A stand-in `hyve-<framework>` that reports `version` and `stages` and
/// logs each stage it runs to `log`.
#[cfg(unix)]
fn fake_tool(bin: &Path, framework: &str, version: &str, stages: &[&str], exit: i32) {
    use std::os::unix::fs::PermissionsExt;
    let path = bin.join(format!("hyve-{framework}"));
    let script = format!(
        "#!/bin/sh\nif [ \"$1\" = stages ]; then printf '%s\\n' {version} {stages}; exit 0; fi\necho \"{framework} $*\" >> \"$HYVE_FAKE_LOG\"\nexit {exit}\n",
        stages = stages.join(" ")
    );
    std::fs::create_dir_all(bin).unwrap();
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(unix)]
fn hyve_with_tools(dir: &Path, bin: &Path, args: &[&str]) -> (Output, String) {
    let log = dir.join("stages.log");
    let _ = std::fs::remove_file(&log);
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let o = Command::new(env!("CARGO_BIN_EXE_hyve"))
        .args(args)
        .current_dir(dir)
        .env("PATH", path)
        .env("HYVE_FAKE_LOG", &log)
        .env("CARGO_TARGET_DIR", dir.join("target"))
        .env("CARGO_NET_OFFLINE", "true")
        .output()
        .unwrap();
    (o, std::fs::read_to_string(&log).unwrap_or_default())
}

#[cfg(unix)]
#[test]
fn codegen_and_build_call_the_framework_stages() {
    let d = framework_workspace("0.1.0", Some("0.2.0"));
    let bin = d.join("bin");
    fake_tool(&bin, "orbic", "0.1.0", &["codegen"], 0);
    fake_tool(&bin, "serge", "0.2.0", &["build"], 0);

    let (o, log) = hyve_with_tools(&d, &bin, &["codegen"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(
        log, "orbic codegen\n",
        "only the stages a tool provides, in order"
    );
    let (o, log) = hyve_with_tools(&d, &bin, &["codegen", "--check"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(log, "orbic codegen --check\n");
    let (o, log) = hyve_with_tools(&d, &bin, &["build", "--debug"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(log, "orbic codegen\nserge build --debug\n");
    let (o, log) = hyve_with_tools(&d, &bin, &["build", "--debug", "-p", "ap*"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(log, "orbic codegen\nserge build --debug -p app\n");
    // The selected framework receives the UI target flags. Without a tool
    // providing the stage there is no local app or server to run.
    let (o, log) = hyve_with_tools(&d, &bin, &["dev", "--web"]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert!(
        stderr(&o).contains("no framework in this workspace provides a `dev` stage")
            && log.is_empty(),
        "{}",
        stderr(&o)
    );
    fake_tool(&bin, "serge", "0.2.0", &["build", "dev"], 0);
    let (o, log) = hyve_with_tools(&d, &bin, &["dev", "--native"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(log, "serge dev --native\n");
    // The old server tool and the new UI tool would start only half the app.
    fake_tool(&bin, "orbic", "0.1.0", &["codegen", "preview"], 0);
    let (o, log) = hyve_with_tools(&d, &bin, &["dev", "--web"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(stderr(&o).contains("`hyve-orbic` still advertises the old `preview` stage"));
    assert!(log.is_empty());
    // Tests need no stages.
    let (o, log) = hyve_with_tools(&d, &bin, &["test"]);
    assert!(o.status.success() && log.is_empty(), "{}", stderr(&o));
}

#[cfg(unix)]
#[test]
fn stage_failures_and_version_mismatches_fail() {
    let d = framework_workspace("0.1.0", None);
    let bin = d.join("bin");
    fake_tool(&bin, "orbic", "0.1.0", &["codegen"], 7);
    let (o, _) = hyve_with_tools(&d, &bin, &["codegen", "--check"]);
    assert_eq!(
        o.status.code(),
        Some(7),
        "the stage's exit code: {}",
        stderr(&o)
    );

    fake_tool(&bin, "orbic", "0.0.9", &["codegen"], 0);
    let (o, log) = hyve_with_tools(&d, &bin, &["codegen"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(log.is_empty(), "nothing ran");
    let e = stderr(&o);
    assert!(
        e.contains("`hyve-orbic` is orbic 0.0.9, but this workspace uses orbic 0.1.0"),
        "{e}"
    );
    assert!(
        e.contains("cargo install orbic-cli --version =0.1.0"),
        "{e}"
    );

    let empty = d.join("empty-bin");
    std::fs::create_dir_all(&empty).unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_hyve"))
        .arg("codegen")
        .current_dir(&d)
        .env("PATH", empty.display().to_string())
        .env(
            "CARGO",
            std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()),
        )
        .env("CARGO_NET_OFFLINE", "true")
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(1));
    assert!(
        stderr(&o).contains("`hyve-orbic` could not be run"),
        "{}",
        stderr(&o)
    );
}

/// A stand-in `hyve-<framework>` providing `dev`, whose `dev` runs
/// the shell `body`.
#[cfg(unix)]
fn fake_dev_tool(bin: &Path, framework: &str, version: &str, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    let path = bin.join(format!("hyve-{framework}"));
    let script = format!(
        "#!/bin/sh\nif [ \"$1\" = stages ]; then printf '%s\\n' {version} dev; exit 0; fi\n{body}\n"
    );
    std::fs::create_dir_all(bin).unwrap();
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// `dev` stages run at the same time with a stdin lifeline: a stage
/// that ends (fails, or succeeds: its window closed) stops the others (they
/// see their stdin close) and `hyve` ends with its code; a stage that
/// ignores the lifeline is killed after a grace period.
#[cfg(unix)]
#[test]
fn dev_stages_run_together_and_stop_together() {
    use std::time::{Duration, Instant};
    let d = framework_workspace("0.1.0", Some("0.2.0"));
    let bin = d.join("bin");
    // orbic serves until its stdin closes; serge fails after a moment.
    fake_dev_tool(
        &bin,
        "orbic",
        "0.1.0",
        "[ \"$HYVE_STAGE_LIFELINE\" = stdin ] || exit 9\necho \"orbic up $*\" >> \"$HYVE_FAKE_LOG\"\ncat > /dev/null\necho 'orbic stopped' >> \"$HYVE_FAKE_LOG\"",
    );
    fake_dev_tool(
        &bin,
        "serge",
        "0.2.0",
        "echo \"serge up $*\" >> \"$HYVE_FAKE_LOG\"\nsleep 1\nexit 4",
    );
    let t = Instant::now();
    let (o, log) = hyve_with_tools(&d, &bin, &["dev", "--web"]);
    assert_eq!(o.status.code(), Some(4), "{}", stderr(&o));
    assert!(t.elapsed() < Duration::from_secs(4), "{:?}", t.elapsed());
    assert!(
        log.contains("orbic up dev --web") && log.contains("serge up dev --web"),
        "{log}"
    );
    assert!(log.ends_with("orbic stopped\n"), "orbic was stopped: {log}");

    // A stage that ends well (its window closed) ends the development session too.
    fake_dev_tool(
        &bin,
        "serge",
        "0.2.0",
        "sleep 0.5\necho 'window closed' >> \"$HYVE_FAKE_LOG\"",
    );
    let (o, log) = hyve_with_tools(&d, &bin, &["dev", "--native"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(log, "orbic up dev --native\nwindow closed\norbic stopped\n");

    // A stage that ignores its lifeline is killed.
    fake_dev_tool(&bin, "orbic", "0.1.0", "exec sleep 60");
    fake_dev_tool(&bin, "serge", "0.2.0", "sleep 0.3\nexit 5");
    let t = Instant::now();
    let (o, _) = hyve_with_tools(&d, &bin, &["dev"]);
    assert_eq!(o.status.code(), Some(5), "{}", stderr(&o));
    assert!(
        stderr(&o).contains("did not stop when asked"),
        "{}",
        stderr(&o)
    );
    assert!(t.elapsed() < Duration::from_secs(10), "{:?}", t.elapsed());
}

/// A workspace whose `Cargo.lock` has `orbic` (and `serge`) from crates.io
/// at the given versions. `hyve` reads the lock file itself and asks Cargo
/// only for the workspace without its dependencies, so nothing is fetched.
#[cfg(unix)]
fn registry_workspace(orbic: &str, serge: Option<&str>) -> PathBuf {
    const SOURCE: &str = "source = \"registry+https://github.com/rust-lang/crates.io-index\"";
    let mut dependencies = format!("orbic = \"={orbic}\"\n");
    let mut lock = format!(
        "version = 4\n\n[[package]]\nname = \"app\"\nversion = \"0.1.0\"\n\n[[package]]\nname = \"orbic\"\nversion = \"{orbic}\"\n{SOURCE}\n"
    );
    if let Some(serge) = serge {
        dependencies.push_str(&format!("serge = \"={serge}\"\n"));
        lock.push_str(&format!(
            "\n[[package]]\nname = \"serge\"\nversion = \"{serge}\"\n{SOURCE}\n"
        ));
    }
    temp(&[
        (
            "Cargo.toml",
            &format!(
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\n{dependencies}\n[workspace]\n"
            ),
        ),
        ("src/lib.rs", ""),
        ("Cargo.lock", &lock),
    ])
}

/// What a run of `hyve` with a stand-in `cargo install` left behind.
#[cfg(unix)]
struct Installing {
    output: Output,
    /// One line for each stage a stand-in tool ran, with what it was told
    /// about installing.
    stages: String,
    /// One line for each `cargo install`.
    installs: String,
    /// The folder `hyve` keeps its own tools in.
    tools: PathBuf,
}

/// Runs `hyve` where `cargo install` is a stand-in: it copies
/// `<dir>/would-install/hyve-<framework>` into the root it is given, and
/// fails when there is no such file. Every other Cargo command is the real
/// one. Cargo's home is inside `dir`, and `PATH` has only `bin` and the
/// system's own folders, so nothing of this machine is read or changed.
#[cfg(unix)]
fn hyve_installing(dir: &Path, bin: &Path, args: &[&str]) -> Installing {
    use std::os::unix::fs::PermissionsExt;
    let cargo = dir.join("stand-in-cargo");
    std::fs::write(
        &cargo,
        "#!/bin/sh\n\
         if [ \"$1\" != install ]; then exec \"$HYVE_REAL_CARGO\" \"$@\"; fi\n\
         echo \"$*\" >> \"$HYVE_FAKE_INSTALLS\"\n\
         framework=${2%-cli}\n\
         root=$7\n\
         [ -f \"$HYVE_WOULD_INSTALL/hyve-$framework\" ] || { echo 'error: no such package' >&2; exit 101; }\n\
         mkdir -p \"$root/bin\" && cp \"$HYVE_WOULD_INSTALL/hyve-$framework\" \"$root/bin/\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&cargo, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::create_dir_all(bin).unwrap();
    let home = dir.join("cargo-home");
    let stages = dir.join("stages.log");
    let installs = dir.join("installs.log");
    let _ = std::fs::remove_file(&stages);
    let _ = std::fs::remove_file(&installs);
    let output = Command::new(env!("CARGO_BIN_EXE_hyve"))
        .args(args)
        .current_dir(dir)
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .env("CARGO", &cargo)
        .env(
            "HYVE_REAL_CARGO",
            std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()),
        )
        .env("CARGO_HOME", &home)
        .env("HYVE_WOULD_INSTALL", dir.join("would-install"))
        .env("HYVE_FAKE_INSTALLS", &installs)
        .env("HYVE_FAKE_LOG", &stages)
        .env("CARGO_NET_OFFLINE", "true")
        // A stage must not be told to install because the caller's
        // environment says so.
        .env("HYVE_TOOLS_INSTALL", "1")
        .output()
        .unwrap();
    Installing {
        output,
        stages: std::fs::read_to_string(&stages).unwrap_or_default(),
        installs: std::fs::read_to_string(&installs).unwrap_or_default(),
        tools: home.join("hyve-tools"),
    }
}

/// A stand-in tool for `framework` that `cargo install` would give, or that
/// is on `PATH`: every stage it runs logs what it was told about installing.
#[cfg(unix)]
fn telling_tool(folder: &Path, framework: &str, version: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(folder).unwrap();
    let path = folder.join(format!("hyve-{framework}"));
    std::fs::write(
        &path,
        format!(
            "#!/bin/sh\n\
             if [ \"$1\" = stages ]; then printf '%s\\n' {version} dev codegen; exit 0; fi\n\
             echo \"{framework} $* | from $0 | tools=$HYVE_TOOLS | install=$HYVE_TOOLS_INSTALL\" >> \"$HYVE_FAKE_LOG\"\n\
             if [ \"$1\" = dev ]; then sleep 0.4; fi\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// `hyve dev` installs a framework tool that is neither on `PATH` nor in
/// its own folder, into that folder, and tells the stages they may do the
/// same (`docs/01-dx-and-dsl.md` §2, 없는 도구의 설치).
#[cfg(unix)]
#[test]
fn dev_installs_the_framework_tools_it_lacks() {
    let d = registry_workspace("0.1.0", Some("0.2.0"));
    let bin = d.join("bin");
    telling_tool(&d.join("would-install"), "orbic", "0.1.0");
    telling_tool(&d.join("would-install"), "serge", "0.2.0");

    let run = hyve_installing(&d, &bin, &["dev", "--web"]);
    let e = stderr(&run.output);
    assert!(run.output.status.success(), "{e}");
    let tools = run.tools.display().to_string();
    assert_eq!(
        run.installs,
        format!(
            "install orbic-cli --version =0.1.0 --locked --root {tools}/orbic-cli-0.1.0\n\
             install serge-cli --version =0.2.0 --locked --root {tools}/serge-cli-0.2.0\n"
        )
    );
    for line in [
        format!("hyve: installing orbic-cli 0.1.0 into {tools}/orbic-cli-0.1.0"),
        format!("hyve: installing serge-cli 0.2.0 into {tools}/serge-cli-0.2.0"),
    ] {
        assert!(e.contains(&line), "{e}");
    }
    // Both stages ran from the folder, with the option that is for `hyve`
    // left out, and were told where the folder is and that they may add to it.
    for line in [
        format!(
            "orbic dev --web | from {tools}/orbic-cli-0.1.0/bin/hyve-orbic | tools={tools} | install=1\n"
        ),
        format!(
            "serge dev --web | from {tools}/serge-cli-0.2.0/bin/hyve-serge | tools={tools} | install=1\n"
        ),
    ] {
        assert!(run.stages.contains(&line), "{}", run.stages);
    }

    // The next time they are there, and nothing is installed.
    let again = hyve_installing(&d, &bin, &["dev"]);
    assert!(again.output.status.success(), "{}", stderr(&again.output));
    assert_eq!(again.installs, "");
    assert!(!stderr(&again.output).contains("installing"));
    assert_eq!(again.stages.lines().count(), 2, "{}", again.stages);

    // Other commands use what is in the folder and are not told to install.
    let codegen = hyve_installing(&d, &bin, &["codegen"]);
    assert!(
        codegen.output.status.success(),
        "{}",
        stderr(&codegen.output)
    );
    assert_eq!(codegen.installs, "");
    assert_eq!(
        codegen.stages,
        format!(
            "orbic codegen | from {tools}/orbic-cli-0.1.0/bin/hyve-orbic | tools={tools} | install=\n\
             serge codegen | from {tools}/serge-cli-0.2.0/bin/hyve-serge | tools={tools} | install=\n"
        )
    );
}

/// Without leave to install, and in every command but `dev`, a missing tool
/// is an error that says how to install it, as before.
#[cfg(unix)]
#[test]
fn nothing_is_installed_without_leave() {
    let d = registry_workspace("0.1.0", None);
    let bin = d.join("bin");
    telling_tool(&d.join("would-install"), "orbic", "0.1.0");

    for args in [&["dev", "--no-install"][..], &["codegen"], &["build"]] {
        let run = hyve_installing(&d, &bin, args);
        let e = stderr(&run.output);
        assert_eq!(run.output.status.code(), Some(1), "{args:?}: {e}");
        assert!(e.contains("`hyve-orbic` could not be run"), "{args:?}: {e}");
        assert!(
            e.contains("cargo install orbic-cli --version =0.1.0"),
            "{args:?}: {e}"
        );
        assert_eq!(run.installs, "", "{args:?}");
        assert!(!run.tools.exists(), "{args:?}");
    }

    // A framework that comes from a path has no tool on crates.io that is
    // known to be the same, so `dev` does not install one either.
    let d = framework_workspace("0.1.0", None);
    let locked = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .args(["generate-lockfile", "--offline"])
        .current_dir(&d)
        .status()
        .unwrap();
    assert!(locked.success());
    let run = hyve_installing(&d, &d.join("bin"), &["dev"]);
    let e = stderr(&run.output);
    assert_eq!(run.output.status.code(), Some(1), "{e}");
    assert!(e.contains("`hyve-orbic` could not be run"), "{e}");
    assert_eq!(run.installs, "");
}

/// A tool on `PATH` at the workspace's version is used as it is. One at
/// another version is left where it is, and the right one goes into the
/// folder.
#[cfg(unix)]
#[test]
fn a_tool_on_path_is_used_or_left_alone() {
    let d = registry_workspace("0.1.0", None);
    let bin = d.join("bin");
    telling_tool(&d.join("would-install"), "orbic", "0.1.0");

    telling_tool(&bin, "orbic", "0.1.0");
    let run = hyve_installing(&d, &bin, &["dev"]);
    assert!(run.output.status.success(), "{}", stderr(&run.output));
    assert_eq!(run.installs, "");
    assert!(
        run.stages
            .starts_with(&format!("orbic dev | from {}/hyve-orbic | ", bin.display())),
        "{}",
        run.stages
    );

    telling_tool(&bin, "orbic", "0.0.9");
    let before = std::fs::read(bin.join("hyve-orbic")).unwrap();
    let run = hyve_installing(&d, &bin, &["dev"]);
    let e = stderr(&run.output);
    assert!(run.output.status.success(), "{e}");
    assert!(
        e.contains("`hyve-orbic` on PATH is orbic 0.0.9, and this workspace uses orbic 0.1.0"),
        "{e}"
    );
    assert_eq!(run.installs.lines().count(), 1, "{}", run.installs);
    assert!(
        run.stages.starts_with(&format!(
            "orbic dev | from {}/orbic-cli-0.1.0/bin/hyve-orbic | ",
            run.tools.display()
        )),
        "{}",
        run.stages
    );
    assert_eq!(std::fs::read(bin.join("hyve-orbic")).unwrap(), before);
}

/// An install that fails, or that leaves a tool that is not the one asked
/// for, ends `hyve dev` with the reason and the folder.
#[cfg(unix)]
#[test]
fn an_install_that_does_not_give_the_tool_fails() {
    let d = registry_workspace("0.1.0", None);
    let bin = d.join("bin");

    let run = hyve_installing(&d, &bin, &["dev"]);
    let e = stderr(&run.output);
    assert_eq!(run.output.status.code(), Some(1), "{e}");
    assert!(
        e.contains("error: no such package"),
        "Cargo's own output: {e}"
    );
    assert!(
        e.contains("could not install `orbic-cli` 0.1.0: `cargo install` failed"),
        "{e}"
    );
    assert!(e.contains("`hyve dev --no-install`"), "{e}");
    assert_eq!(run.stages, "");

    telling_tool(&d.join("would-install"), "orbic", "0.0.1");
    let run = hyve_installing(&d, &bin, &["dev"]);
    let e = stderr(&run.output);
    assert_eq!(run.output.status.code(), Some(1), "{e}");
    assert!(
        e.contains(&format!(
            "`orbic-cli` 0.1.0 was installed into {}/orbic-cli-0.1.0, but `hyve-orbic` there is orbic 0.0.1, not 0.1.0",
            run.tools.display()
        )),
        "{e}"
    );
    assert_eq!(run.stages, "");
}

/// A `curl` that logs what it was asked and fails as without a network, so
/// that no test downloads anything.
#[cfg(unix)]
fn offline_curl(bin: &Path, log: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(bin).unwrap();
    let path = bin.join("curl");
    std::fs::write(
        &path,
        format!(
            "#!/bin/sh\necho \"$*\" >> {}\necho 'curl: (6) Could not resolve host: github.com' >&2\nexit 6\n",
            log.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// For a web app, `hyve dev` fetches `wasm-bindgen` into its folder before
/// the stages start, when it carries the checksum of an archive for this
/// machine. When the download fails it says so and the stages run as before:
/// `hyve-serge` installs it. `hyve` itself never compiles it
/// (`docs/01-dx-and-dsl.md` §2, `wasm-bindgen`을 먼저).
#[cfg(unix)]
#[test]
fn dev_fetches_wasm_bindgen_for_a_web_app_before_the_stages() {
    // The version the templates pin, which hyve has archives for.
    const WASM_BINDGEN: &str = "0.2.130";
    let d = registry_workspace("0.1.0", Some("0.2.0"));
    let append = |file: &str, text: &str| {
        let path = d.join(file);
        let mut s = std::fs::read_to_string(&path).unwrap();
        s.push_str(text);
        std::fs::write(&path, s).unwrap();
    };
    append(
        "Cargo.lock",
        &format!(
            "\n[[package]]\nname = \"wasm-bindgen\"\nversion = \"{WASM_BINDGEN}\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n"
        ),
    );
    let bin = d.join("bin");
    let curl_log = d.join("curl.log");
    offline_curl(&bin, &curl_log);
    telling_tool(&bin, "orbic", "0.1.0");
    telling_tool(&bin, "serge", "0.2.0");
    let curled = || std::fs::read_to_string(&curl_log).unwrap_or_default();

    // Not a web app: nothing to fetch.
    let run = hyve_installing(&d, &bin, &["dev"]);
    assert!(run.output.status.success(), "{}", stderr(&run.output));
    assert_eq!(curled(), "");

    append("Cargo.toml", "\n[package.metadata.serge]\nweb = true\n");
    let run = hyve_installing(&d, &bin, &["dev"]);
    let e = stderr(&run.output);
    assert!(run.output.status.success(), "{e}");
    let root = run.tools.join(format!("wasm-bindgen-cli-{WASM_BINDGEN}"));
    assert!(
        e.contains(&format!(
            "hyve: downloading wasm-bindgen-cli {WASM_BINDGEN} built for "
        )),
        "{e}"
    );
    assert!(
        e.contains(&format!(
            "hyve: could not download wasm-bindgen-cli {WASM_BINDGEN}: downloading https://github.com/wasm-bindgen/wasm-bindgen/releases/download/{WASM_BINDGEN}/wasm-bindgen-{WASM_BINDGEN}-"
        )),
        "{e}"
    );
    assert!(
        e.contains("Could not resolve host: github.com; hyve-serge will compile it"),
        "{e}"
    );
    assert_eq!(curled().lines().count(), 1, "{}", curled());
    assert!(curled().contains("--proto =https"), "{}", curled());
    // Nothing is left behind, `hyve` compiled nothing, and both stages ran,
    // `hyve-serge` told that it may install.
    assert!(!root.join("bin").exists());
    assert!(!e.contains(".download-"), "{e}");
    assert_eq!(run.installs, "");
    assert_eq!(run.stages.lines().count(), 2, "{}", run.stages);
    assert!(run.stages.contains("serge dev | from "), "{}", run.stages);
    assert!(run.stages.contains("| install=1"), "{}", run.stages);

    // Not with `--native`, `--no-install`, or another command.
    std::fs::remove_file(&curl_log).unwrap();
    for args in [
        &["dev", "--native"][..],
        &["dev", "--no-install"],
        &["codegen"],
    ] {
        let run = hyve_installing(&d, &bin, args);
        assert!(
            run.output.status.success(),
            "{args:?}: {}",
            stderr(&run.output)
        );
        assert_eq!(curled(), "", "{args:?}");
    }

    // Not when `wasm-bindgen` on PATH is that version already.
    std::fs::write(
        bin.join("wasm-bindgen"),
        format!("#!/bin/sh\necho wasm-bindgen {WASM_BINDGEN}\n"),
    )
    .unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            bin.join("wasm-bindgen"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
    }
    let run = hyve_installing(&d, &bin, &["dev"]);
    assert!(run.output.status.success(), "{}", stderr(&run.output));
    assert_eq!(curled(), "");

    // A version hyve has no archive for is left to `hyve-serge`, silently.
    std::fs::remove_file(bin.join("wasm-bindgen")).unwrap();
    let lock = std::fs::read_to_string(d.join("Cargo.lock")).unwrap();
    std::fs::write(
        d.join("Cargo.lock"),
        lock.replace(
            &format!("version = \"{WASM_BINDGEN}\""),
            "version = \"0.2.1\"",
        ),
    )
    .unwrap();
    let run = hyve_installing(&d, &bin, &["dev"]);
    let e = stderr(&run.output);
    assert!(run.output.status.success(), "{e}");
    assert_eq!(curled(), "");
    assert!(!e.contains("wasm-bindgen"), "{e}");
}
