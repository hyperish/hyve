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
    for command in [
        "new", "init", "add", "remove", "dev", "test", "build", "lint", "codegen", "update",
    ] {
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
        for option in [
            "--web",
            "--native",
            "--no-install",
            "--verbose",
            "--timings",
        ] {
            assert!(page.contains(option), "{option}: {page}");
        }
    }
    for args in [
        &["new", "--help"][..],
        &["init", "--help"],
        &["create", "--help"],
        &["help", "create"],
    ] {
        let page = stdout(&hyve(&d, args));
        for option in ["--template", "--platforms", "--yes", "--force"] {
            assert!(page.contains(option), "{args:?} {option}: {page}");
        }
    }
    // `create` is `new`'s other name: its page, and no line of its own.
    assert!(stdout(&hyve(&d, &["create", "--help"])).starts_with("hyve new"));
    assert!(
        !help.lines().any(|l| l.trim_start().starts_with("create")),
        "{help}"
    );
    let page = String::from_utf8_lossy(&hyve(&d, &["add", "--help"]).stdout).into_owned();
    for option in [
        "ui <name>",
        "api <name>",
        "lib <name>",
        "--platforms",
        "--port",
        "--api",
    ] {
        assert!(page.contains(option), "{option}: {page}");
    }
    let page = String::from_utf8_lossy(&hyve(&d, &["help", "remove"]).stdout).into_owned();
    for option in ["--yes", "--force", "--keep-files"] {
        assert!(page.contains(option), "{option}: {page}");
    }
    let words = page.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        words.contains("take it out of members and into [workspace] exclude; keep its folder"),
        "{page}"
    );
    assert!(
        !d.join("Cargo.toml").exists(),
        "`init --help` writes nothing"
    );
    // After other arguments too, as `cargo new x --help`.
    for (args, title) in [
        (&["init", "my-app", "--help"][..], "hyve init"),
        (&["new", "my-app", "--help"], "hyve new"),
        (&["create", "my-app", "-h"], "hyve new"),
        (&["add", "ui", "--help"], "hyve add"),
        (&["add", "ui", "admin", "-h"], "hyve add"),
        (&["dev", "web", "--help"], "hyve dev"),
    ] {
        let o = hyve(&d, args);
        assert!(o.status.success(), "{args:?}: {}", stderr(&o));
        assert!(stdout(&o).starts_with(title), "{args:?}: {}", stdout(&o));
    }
    assert!(!d.join("my-app").exists());
    // Every page fits a default window (80 columns; a pipe gets that
    // width), so a terminal breaks no word of it.
    for args in [
        &["--help"][..],
        &["new", "--help"],
        &["init", "--help"],
        &["add", "--help"],
        &["remove", "--help"],
        &["dev", "--help"],
        &["lint", "--help"],
        &["build", "--help"],
    ] {
        let page = stdout(&hyve(&d, args));
        for line in page.lines() {
            assert!(line.chars().count() <= 80, "{args:?}: {line:?}");
        }
    }
    let overview = stdout(&hyve(&d, &["--help"]));
    let words = overview.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(words.contains("exits 128+n (Ctrl-C 130)"), "{overview}");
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
    let o = hyve(&d, &["new", "notes-app"]);
    assert!(o.status.success(), "{}", stderr(&o));
    let next = String::from_utf8_lossy(&o.stdout).into_owned();
    assert!(
        next.contains("Created notes-app") && next.contains("full-stack app for web"),
        "{next}"
    );
    assert!(
        next.contains("the defaults; `hyve new --help` lists the choices"),
        "{next}"
    );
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
        "build.rs",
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

fn cargo_metadata(dir: &Path) -> Output {
    Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .args([
            "metadata",
            "--no-deps",
            "--offline",
            "--format-version",
            "1",
        ])
        .current_dir(dir)
        .output()
        .unwrap()
}

#[test]
fn init_monorepo_writes_explicit_members() {
    let d = temp(&[]);
    let o = hyve(&d, &["init", "mono", "--template", "monorepo"]);
    assert!(o.status.success(), "{}", stderr(&o));
    let said = String::from_utf8_lossy(&o.stdout).into_owned();
    assert!(
        said.contains("Created mono · monorepo: web, api, shared"),
        "{said}"
    );
    assert!(said.contains("14 files in ./mono"), "{said}");
    let typed: Vec<&str> = said.lines().map(str::trim).collect();
    assert!(typed.contains(&"cd mono"), "{said}");
    assert!(
        typed.iter().any(|line| line.starts_with("hyve add  ")),
        "{said}"
    );
    let mono = d.join("mono");
    for f in [
        "Cargo.toml",
        "hyve.toml",
        "README.md",
        ".gitignore",
        "migrations/0001_notes.sql",
        "apps/web/Cargo.toml",
        "apps/web/src/lib.rs",
        "apps/web/src/notes.rs",
        "apps/api/Cargo.toml",
        "apps/api/build.rs",
        "apps/api/src/main.rs",
        "apps/api/tests/notes.rs",
        "crates/shared/Cargo.toml",
        "crates/shared/src/lib.rs",
    ] {
        assert!(mono.join(f).is_file(), "{f}");
    }
    assert!(!mono.join("apps/web/src/main.rs").exists());
    let root = std::fs::read_to_string(mono.join("Cargo.toml")).unwrap();
    assert!(
        root.contains(
            "members = [\n    \"apps/api\",\n    \"apps/web\",\n    \"crates/shared\",\n]\n"
        ),
        "{root}"
    );
    assert!(root.contains("hyve = { version = \"=0.1.4\""), "{root}");
    assert_eq!(root.matches("[profile").count(), 1, "{root}");
    let web = std::fs::read_to_string(mono.join("apps/web/Cargo.toml")).unwrap();
    assert!(web.contains("dev-port = 8080"), "{web}");
    let api = std::fs::read_to_string(mono.join("apps/api/Cargo.toml")).unwrap();
    assert!(api.contains("server-port = 3000"), "{api}");
    for member in ["apps/web", "apps/api", "crates/shared"] {
        let manifest = std::fs::read_to_string(mono.join(member).join("Cargo.toml")).unwrap();
        assert!(!manifest.contains("[profile"), "{member}: {manifest}");
    }
    // Cargo reads it as written: three members and what `hyve dev` needs.
    let meta = cargo_metadata(&mono);
    assert!(meta.status.success(), "{}", stderr(&meta));
    let meta = String::from_utf8_lossy(&meta.stdout).into_owned();
    for needed in [
        "\"name\":\"web\"",
        "\"name\":\"api\"",
        "\"name\":\"shared\"",
        "\"dev-port\":8080",
        "\"server-port\":3000",
    ] {
        assert!(meta.contains(needed), "{needed}: {meta}");
    }
    // No staging folder is left beside it.
    let left: Vec<_> = std::fs::read_dir(&d)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(left, ["mono"]);
}

#[test]
fn init_refuses_inside_a_workspace() {
    let d = temp(&[("Cargo.toml", "[workspace]\nmembers = []\n")]);
    let o = hyve(&d, &["init", "tools"]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    let err = stderr(&o);
    assert!(
        err.contains("./tools would be inside the Cargo workspace")
            && err.contains("`hyve add ui tools`")
            && err.contains("`hyve init tools --standalone`"),
        "{err}"
    );
    assert!(!d.join("tools").exists());
    // The command to type again is the one typed; `create` is `new`.
    for command in ["new", "create"] {
        let o = hyve(&d, &[command, "tools"]);
        assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
        let err = stderr(&o);
        assert!(
            err.contains("`hyve new tools --standalone`") && !err.contains("hyve init"),
            "{command}: {err}"
        );
    }
    // Deeper down as well, and with `.`.
    std::fs::create_dir_all(d.join("apps/here")).unwrap();
    let o = hyve(&d.join("apps/here"), &["init", "."]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert!(!d.join("apps/here/Cargo.toml").exists());
}

#[test]
fn init_standalone_inside_a_workspace() {
    let d = temp(&[("Cargo.toml", "[workspace]\nmembers = []\n")]);
    let o = hyve(
        &d,
        &["init", "tools", "--standalone", "--template", "serge-app"],
    );
    assert!(o.status.success(), "{}", stderr(&o));
    let manifest = std::fs::read_to_string(d.join("tools/Cargo.toml")).unwrap();
    assert!(manifest.trim_end().ends_with("[workspace]"), "{manifest}");
    // Cargo takes it as a workspace of its own.
    let meta = cargo_metadata(&d.join("tools"));
    assert!(meta.status.success(), "{}", stderr(&meta));
    // A list without a pattern does not take it in: the root is left as it
    // was.
    assert_eq!(
        std::fs::read_to_string(d.join("Cargo.toml")).unwrap(),
        "[workspace]\nmembers = []\n"
    );
    assert!(cargo_metadata(&d).status.success());
}

/// A pattern in the members of the workspace around a separate project
/// (`crates/*`, the usual form) would take it in, and Cargo would then fail
/// on every command there ("multiple workspace roots"): the folder goes in
/// that workspace's `exclude`, for every template.
#[test]
fn init_standalone_is_kept_out_of_a_pattern_in_members() {
    let d = temp(&[
        (
            "Cargo.toml",
            "[workspace]\nresolver = \"3\"\nmembers = [\"crates/*\"]\n",
        ),
        (
            "crates/a/Cargo.toml",
            "[package]\nname = \"a\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        ),
        ("crates/a/src/lib.rs", ""),
    ]);
    assert!(cargo_metadata(&d).status.success());
    for (folder, template) in [("crates/t", "serge-app"), ("crates/m", "monorepo")] {
        let o = hyve(
            &d,
            &["init", folder, "--standalone", "--template", template],
        );
        assert!(o.status.success(), "{}", stderr(&o));
        assert!(
            stdout(&o).contains(&format!(
                "Cargo.toml: {folder} added to [workspace] exclude"
            )),
            "{}",
            stdout(&o)
        );
        let meta = cargo_metadata(&d);
        assert!(meta.status.success(), "{folder}: {}", stderr(&meta));
        assert!(cargo_metadata(&d.join(folder)).status.success(), "{folder}");
    }
    let root = std::fs::read_to_string(d.join("Cargo.toml")).unwrap();
    assert!(
        root.contains("exclude = [\n    \"crates/m\",\n    \"crates/t\",\n]\n")
            && root.contains("members = [\"crates/*\"]"),
        "{root}"
    );
    // Left out already, under a folder `exclude` lists: nothing is added.
    let left_out = "[workspace]\nmembers = [\"crates/*\"]\nexclude = [\"crates/x\"]\n";
    std::fs::write(d.join("Cargo.toml"), left_out).unwrap();
    let o = hyve(
        &d,
        &[
            "init",
            "crates/x",
            "--standalone",
            "--template",
            "serge-app",
        ],
    );
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(!stdout(&o).contains("exclude"), "{}", stdout(&o));
    assert_eq!(
        std::fs::read_to_string(d.join("Cargo.toml")).unwrap(),
        left_out
    );
    // What `--force` cannot replace, a folder where a file goes, is said
    // before anything is written, and the root stays as it was.
    let globbed = "[workspace]\nmembers = [\"crates/*\"]\n";
    let r = temp(&[
        ("Cargo.toml", globbed),
        (
            "crates/a/Cargo.toml",
            "[package]\nname = \"a\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        ),
        ("crates/a/src/lib.rs", ""),
        ("crates/v/Cargo.toml/in-the-way", ""),
        ("crates/w/src/lib.rs/in-the-way", ""),
    ]);
    for (folder, said) in [
        (
            "crates/v",
            "Cargo.toml in ./crates/v is a folder where the project needs a file",
        ),
        (
            "crates/w",
            "src/lib.rs in ./crates/w is a folder where the project needs a file",
        ),
    ] {
        let o = hyve(
            &r,
            &[
                "init",
                folder,
                "--standalone",
                "--force",
                "--template",
                "serge-app",
            ],
        );
        assert_eq!(o.status.code(), Some(1), "{folder}: {}", stdout(&o));
        assert!(stderr(&o).contains(said), "{folder}: {}", stderr(&o));
        assert_eq!(
            std::fs::read_to_string(r.join("Cargo.toml")).unwrap(),
            globbed
        );
        assert!(!r.join(folder).join("Cargo.toml").is_file(), "{folder}");
        std::fs::remove_dir_all(r.join(folder)).unwrap();
    }
    // A folder that is there already and holds a member cannot be left
    // out: a new folder can, made with `hyve new`.
    let o = hyve(
        &r.join("crates"),
        &["init", ".", "--standalone", "--template", "serge-app"],
    );
    assert_eq!(o.status.code(), Some(1), "{}", stdout(&o));
    assert!(
        stderr(&o).contains(
            "make it in a new folder, which hyve leaves out of that workspace: `hyve new <name> --standalone`"
        ),
        "{}",
        stderr(&o)
    );
    assert_eq!(
        std::fs::read_to_string(r.join("Cargo.toml")).unwrap(),
        globbed
    );
    // A write that fails in a folder that is there already takes back what
    // it wrote, the new Cargo.toml (a workspace of its own) too, so the
    // exclude goes with it: the workspace around it is as it was.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let src = r.join("crates/u/src");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::set_permissions(&src, std::fs::Permissions::from_mode(0o555)).unwrap();
        // Someone who may write anywhere (root) is not stopped this way.
        if std::fs::write(src.join("probe"), "").is_err() {
            let before = std::fs::read_to_string(r.join("Cargo.toml")).unwrap();
            let o = hyve(
                &r,
                &[
                    "init",
                    "crates/u",
                    "--standalone",
                    "--template",
                    "serge-app",
                ],
            );
            assert_eq!(o.status.code(), Some(1), "{}", stdout(&o));
            assert_eq!(
                std::fs::read_to_string(r.join("Cargo.toml")).unwrap(),
                before
            );
            assert!(!r.join("crates/u/Cargo.toml").exists());
            let mut left: Vec<String> = std::fs::read_dir(r.join("crates/u"))
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            left.sort();
            assert_eq!(left, ["src"], "only what was there");
        }
        std::fs::set_permissions(&src, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    // When nothing of the project could be written, the root is put back as
    // it was and the folders made on the way go again: a folder nobody may
    // write in (crates/p), and a umask that makes every folder `hyve init`
    // creates one (crates/q/sub).
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let f = temp(&[("Cargo.toml", globbed)]);
        let locked = f.join("crates/p");
        std::fs::create_dir_all(&locked).unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555)).unwrap();
        // Someone who may write anywhere (root) is not stopped this way.
        if std::fs::write(locked.join("probe"), "").is_err() {
            let o = hyve(
                &f,
                &[
                    "init",
                    "crates/p",
                    "--standalone",
                    "--template",
                    "serge-app",
                ],
            );
            assert_eq!(o.status.code(), Some(1), "{}", stdout(&o));
            assert_eq!(
                std::fs::read_to_string(f.join("Cargo.toml")).unwrap(),
                globbed
            );
            assert!(!locked.join("Cargo.toml").exists());
            let o = Command::new("sh")
                .args([
                    "-c",
                    "umask 0333 && exec \"$0\" init crates/q/sub --standalone --template serge-app",
                    env!("CARGO_BIN_EXE_hyve"),
                ])
                .current_dir(&f)
                .output()
                .unwrap();
            assert_eq!(o.status.code(), Some(1), "{}", stdout(&o));
            assert_eq!(
                std::fs::read_to_string(f.join("Cargo.toml")).unwrap(),
                globbed
            );
            assert!(!f.join("crates/q").exists());
        }
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    // Deeper down, the folder made on the way is the one left out: Cargo
    // takes `crates/s` in, with a Cargo.toml or without one.
    let s = temp(&[
        ("Cargo.toml", globbed),
        (
            "crates/a/Cargo.toml",
            "[package]\nname = \"a\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        ),
        ("crates/a/src/lib.rs", ""),
    ]);
    let o = hyve(
        &s,
        &[
            "init",
            "crates/s/sub",
            "--standalone",
            "--template",
            "serge-app",
        ],
    );
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(
        stdout(&o).contains("Cargo.toml: crates/s added to [workspace] exclude"),
        "{}",
        stdout(&o)
    );
    let meta = cargo_metadata(&s);
    assert!(meta.status.success(), "{}", stderr(&meta));
    assert!(cargo_metadata(&s.join("crates/s/sub")).status.success());
    // A root hyve does not edit (a link) is said, with the line to add,
    // and nothing is written.
    #[cfg(unix)]
    {
        let real = d.join("real.toml");
        std::fs::write(&real, "[workspace]\nmembers = [\"apps/*\"]\n").unwrap();
        std::fs::remove_file(d.join("Cargo.toml")).unwrap();
        std::os::unix::fs::symlink(&real, d.join("Cargo.toml")).unwrap();
        let o = hyve(
            &d,
            &["init", "apps/u", "--standalone", "--template", "serge-app"],
        );
        assert_eq!(o.status.code(), Some(1), "{}", stdout(&o));
        assert!(
            stderr(&o).contains("add \"apps/u\" to [workspace] exclude there")
                && stderr(&o).contains("`hyve init apps/u --standalone --template serge-app`"),
            "{}",
            stderr(&o)
        );
        assert!(!d.join("apps/u").exists());
        assert_eq!(
            std::fs::read_to_string(&real).unwrap(),
            "[workspace]\nmembers = [\"apps/*\"]\n"
        );
    }
}

/// Without a terminal, what to do instead fits what the options asked
/// for, and each suggested command works as typed.
#[test]
fn init_inside_a_workspace_says_what_fits() {
    let d = temp(&[("Cargo.toml", "[workspace]\nmembers = []\n")]);
    let o = hyve(&d, &["init", "billing", "--template", "orbic-service"]);
    assert_eq!(o.status.code(), Some(1));
    let err = stderr(&o);
    assert!(
        err.contains("`hyve add api billing`")
            && err.contains("`hyve init billing --template orbic-service --standalone`")
            && !err.contains("add ui"),
        "{err}"
    );
    let o = hyve(&d, &["init", "w", "--platforms", "web,desktop"]);
    assert!(
        stderr(&o).contains("`hyve add ui w --platforms web,desktop`")
            && stderr(&o).contains("`hyve init w --platforms web,desktop --standalone`"),
        "{}",
        stderr(&o)
    );
    let o = hyve(&d, &["init", "notes", "--template", "fullstack"]);
    assert!(
        stderr(&o).contains(
            "`hyve add api notes-api` and `hyve add ui notes --api notes-api` add an API server and its UI"
        ),
        "{}",
        stderr(&o)
    );
    let o = hyve(&d, &["init", "m", "--template", "monorepo"]);
    assert!(
        !stderr(&o).contains("hyve add") && stderr(&o).contains("--standalone`"),
        "{}",
        stderr(&o)
    );
    // A root with a package of its own is no monorepo: no `hyve add`.
    let one = temp(&[(
        "Cargo.toml",
        "[package]\nname = \"one\"\nversion = \"0.1.0\"\n\n[workspace]\n",
    )]);
    let o = hyve(&one, &["init", "x"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(
        !stderr(&o).contains("`hyve add ui")
            && stderr(&o).contains("is one package")
            && stderr(&o).contains("`hyve init x --standalone`"),
        "{}",
        stderr(&o)
    );
    assert!(!one.join("x").exists() && !d.join("billing").exists());
}

/// A name that would write a project that does not build, or fails `hyve
/// lint`, is refused with the reason, and nothing is written.
#[test]
fn init_refuses_names_rust_or_cargo_cannot_take() {
    let d = temp(&[]);
    for (name, why) in [
        ("MyApp", "package names are lowercase, like `my-app`"),
        ("match", "`match` is a Rust keyword"),
        ("gen", "`gen` is a Rust keyword"),
        ("serge", "`serge` is a crate the project depends on"),
        ("build", "Cargo builds into a folder called `build`"),
        ("deps", "Cargo builds into a folder called `deps`"),
    ] {
        let o = hyve(&d, &["init", name]);
        assert_eq!(o.status.code(), Some(2), "{name}");
        assert!(stderr(&o).contains(why), "{name}: {}", stderr(&o));
        assert!(!d.join(name).exists(), "{name}");
    }
    // A monorepo's packages have names of their own, so its name is taken
    // as it is; with the template still to choose, the help says so.
    let o = hyve(&d, &["init", "MyCo"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(
        stderr(&o).contains(
            "the folder's name names the package: `hyve init my-co`; a monorepo takes it as it is: `hyve init MyCo --template monorepo`"
        ),
        "{}",
        stderr(&o)
    );
    for name in ["MyCo", "serge", "build"] {
        let o = hyve(&d, &["init", name, "--template", "monorepo"]);
        assert!(o.status.success(), "{name}: {}", stderr(&o));
        let meta = cargo_metadata(&d.join(name));
        assert!(meta.status.success(), "{name}: {}", stderr(&meta));
    }
    let o = hyve(&d, &["init", "my.co", "--template", "monorepo"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(
        stderr(&o).contains("`my.co` cannot name the project"),
        "{}",
        stderr(&o)
    );
    // The folder's own name too.
    let mine = d.join("MyThing");
    std::fs::create_dir(&mine).unwrap();
    let o = hyve(&mine, &["init"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(stderr(&o).contains("lowercase"), "{}", stderr(&o));
    assert_eq!(std::fs::read_dir(&mine).unwrap().count(), 0);
}

/// `hyve new` makes a new folder and `hyve init` this one, as `cargo new`
/// and `cargo init` do; `hyve create` is `hyve new`.
#[test]
fn new_makes_a_folder_and_init_uses_this_one() {
    let d = temp(&[]);
    // Nobody can be asked for the name here, so `new` needs it, writes
    // nothing, and says what to type. (`-y` changes nothing without a
    // terminal; terminal.py checks it in one.)
    for args in [
        &["new"][..],
        &["new", "-y"],
        &["create", "--template", "serge-app"],
    ] {
        let o = hyve(&d, args);
        assert_eq!(o.status.code(), Some(2), "{args:?}: {}", stderr(&o));
        let err = stderr(&o);
        assert!(
            err.contains("`hyve new` needs the name of the folder to make")
                && err.contains("`hyve new my-app` makes ./my-app")
                && err.contains("`hyve init` makes the project in this folder"),
            "{args:?}: {err}"
        );
    }
    assert_eq!(std::fs::read_dir(&d).unwrap().count(), 0);
    // `create` makes the folder `new` would.
    let o = hyve(&d, &["create", "made", "--template", "serge-app"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(stdout(&o).contains("Created made"), "{}", stdout(&o));
    assert!(d.join("made/Cargo.toml").is_file());
    // `init` with no path writes here, with no `cd` to type.
    let here = d.join("here");
    std::fs::create_dir(&here).unwrap();
    let o = hyve(&here, &["init", "--template", "serge-app"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(here.join("Cargo.toml").is_file());
    assert!(
        !stdout(&o).lines().any(|l| l.trim().starts_with("cd ")),
        "{}",
        stdout(&o)
    );
    // Refusals name the command typed.
    let o = hyve(&d, &["create", "x", "--bogus"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(stderr(&o).contains("for `hyve new`"), "{}", stderr(&o));
    let o = hyve(&d, &["init", "MyCo"]);
    assert!(
        stderr(&o).contains(
            "`hyve init my-co`; a monorepo takes it as it is: `hyve init MyCo --template monorepo`"
        ),
        "{}",
        stderr(&o)
    );
    let o = hyve(&d, &["new", "MyCo"]);
    assert!(
        stderr(&o).contains(
            "`hyve new my-co`; a monorepo takes it as it is: `hyve new MyCo --template monorepo`"
        ),
        "{}",
        stderr(&o)
    );
    // A folder whose name cannot name the package: a new folder instead.
    let mine = d.join("MyThing");
    std::fs::create_dir(&mine).unwrap();
    let o = hyve(&mine, &["init"]);
    assert!(
        stderr(&o).contains("`hyve new my-thing` makes a new folder"),
        "{}",
        stderr(&o)
    );
    // At a monorepo's root, `init` would write a package over its
    // manifest: `--force` is not offered, `hyve add` and `hyve new` are.
    let o = hyve(&d, &["new", "mono", "--template", "monorepo"]);
    assert!(o.status.success(), "{}", stderr(&o));
    let root = std::fs::read_to_string(d.join("mono/Cargo.toml")).unwrap();
    let o = hyve(&d.join("mono"), &["init"]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    let err = stderr(&o);
    assert!(
        err.contains("this folder is a Cargo workspace: `hyve add` adds an app to it, and `hyve new <name>` in another folder makes a project of its own")
            && !err.contains("--force"),
        "{err}"
    );
    // Named from outside it, `hyve add` is typed in it.
    for command in ["new", "init"] {
        let o = hyve(&d, &[command, "mono"]);
        assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
        let err = stderr(&o);
        assert!(
            err.contains("./mono is a Cargo workspace: `cd mono && hyve add` adds an app to it, and `hyve new <name>` makes a new folder")
                && !err.contains("--force"),
            "{command}: {err}"
        );
    }
    assert_eq!(
        std::fs::read_to_string(d.join("mono/Cargo.toml")).unwrap(),
        root
    );
    // A package that is its own workspace (as `--standalone` writes it):
    // no `--force` over it either, and no `hyve add`.
    let o = hyve(&d, &["new", "solo", "--template", "serge-app"]);
    assert!(o.status.success(), "{}", stderr(&o));
    let manifest = d.join("solo/Cargo.toml");
    let solo = std::fs::read_to_string(&manifest).unwrap() + "\n[workspace]\n";
    std::fs::write(&manifest, &solo).unwrap();
    let o = hyve(&d.join("solo"), &["init"]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    let err = stderr(&o);
    assert!(
        err.contains("this folder is a Cargo workspace's root: `hyve new <name>` in another folder makes a project of its own")
            && !err.contains("--force")
            && !err.contains("hyve add"),
        "{err}"
    );
    assert_eq!(std::fs::read_to_string(&manifest).unwrap(), solo);
    // Outside any workspace, `hyve add` points to making a monorepo.
    let nothing = d.join("nothing");
    std::fs::create_dir(&nothing).unwrap();
    let o = hyve(&nothing, &["add", "ui", "x"]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert!(
        stderr(&o).contains("`hyve new <name> --template monorepo` makes one"),
        "{}",
        stderr(&o)
    );
    // A near miss of `create` is one of `new`.
    for typo in ["creat", "crate"] {
        let o = hyve(&d, &[typo]);
        assert_eq!(o.status.code(), Some(2));
        assert!(
            stderr(&o).contains("did you mean `hyve new`?"),
            "{typo}: {}",
            stderr(&o)
        );
    }
}

/// Where the project goes is said plainly: a file in the way, `..`, an
/// absolute path and `./`.
#[test]
fn init_paths_are_resolved_and_shown_plainly() {
    let d = temp(&[("afile", "mine\n")]);
    for path in ["afile", "afile/sub"] {
        let o = hyve(&d, &["init", path]);
        assert_eq!(o.status.code(), Some(1), "{path}");
        assert!(
            stderr(&o).contains("./afile is a file, not a folder")
                && stderr(&o).contains("name a folder: `hyve new my-app`"),
            "{path}: {}",
            stderr(&o)
        );
    }
    assert_eq!(std::fs::read_to_string(d.join("afile")).unwrap(), "mine\n");
    // `..` is the folder above, and names the package after it.
    let inner = d.join("outer/inner");
    std::fs::create_dir_all(&inner).unwrap();
    let o = hyve(&inner, &["init", "..", "--template", "serge-app"]);
    assert!(o.status.success(), "{}", stderr(&o));
    let said = stdout(&o);
    assert!(
        said.contains("Created outer") && said.contains("files in .."),
        "{said}"
    );
    let manifest = std::fs::read_to_string(d.join("outer/Cargo.toml")).unwrap();
    assert!(manifest.contains("name = \"outer\""), "{manifest}");
    // An absolute path below this folder reads as a relative one.
    let abs = d.join("abs");
    let o = hyve(
        &d,
        &["init", abs.to_str().unwrap(), "--template", "serge-app"],
    );
    assert!(o.status.success(), "{}", stderr(&o));
    let said = stdout(&o);
    assert!(
        said.contains("files in ./abs") && !said.contains(".//"),
        "{said}"
    );
    assert!(said.lines().any(|l| l.trim() == "cd abs"), "{said}");
    // `./` is this folder, as `.` is.
    let here = d.join("here");
    std::fs::create_dir(&here).unwrap();
    let o = hyve(&here, &["init", "./", "--template", "serge-app"]);
    assert!(o.status.success(), "{}", stderr(&o));
    let said = stdout(&o);
    assert!(
        said.contains("files in this folder") && !said.contains("cd "),
        "{said}"
    );
}

/// `--dev` for an app that runs only on a phone writes it and says why
/// nothing starts, rather than failing after writing it.
#[test]
fn init_dev_on_a_phone_app_starts_nothing() {
    let d = temp(&[]);
    let o = hyve(
        &d,
        &[
            "init",
            "ph",
            "--template",
            "serge-app",
            "--platforms",
            "ios",
            "--dev",
        ],
    );
    assert!(o.status.success(), "{}", stderr(&o));
    let said = stdout(&o);
    assert!(
        said.contains("Not starting `hyve dev`: ph runs only on a phone")
            && said.contains("hyve build --format ios-sim")
            && !said.contains("installs the build tools"),
        "{said}"
    );
    assert!(!stderr(&o).contains("next time"), "{}", stderr(&o));
    assert!(d.join("ph/Cargo.toml").is_file());
}

#[test]
fn init_accepts_equals_form() {
    let d = temp(&[]);
    let o = hyve(
        &d,
        &[
            "init",
            "eq",
            "--template=serge-app",
            "--platforms=web,desktop",
        ],
    );
    assert!(o.status.success(), "{}", stderr(&o));
    let said = String::from_utf8_lossy(&o.stdout).into_owned();
    assert!(said.contains("UI app for web, desktop"), "{said}");
    // `.` is this folder: no `cd`, and it says so.
    let here = d.join("here");
    std::fs::create_dir(&here).unwrap();
    std::fs::write(here.join("notes.txt"), "mine\n").unwrap();
    let o = hyve(&here, &["init", ".", "--template", "serge-app"]);
    assert!(o.status.success(), "{}", stderr(&o));
    let said = String::from_utf8_lossy(&o.stdout).into_owned();
    assert!(said.contains("files in this folder"), "{said}");
    assert!(said.contains("kept 1 file that was here"), "{said}");
    assert!(!said.lines().any(|l| l.trim().starts_with("cd ")), "{said}");
    assert_eq!(
        std::fs::read_to_string(here.join("notes.txt")).unwrap(),
        "mine\n"
    );
    assert!(here.join("Cargo.toml").is_file());
}

#[test]
fn init_bogus_option_does_not_offer_package() {
    let d = temp(&[]);
    let o = hyve(&d, &["init", "--bogus"]);
    assert_eq!(o.status.code(), Some(2));
    let err = stderr(&o);
    assert!(err.contains("unknown option `--bogus`"), "{err}");
    assert!(!err.contains("--package"), "{err}");
    let o = hyve(&d, &["init", "--temlpate", "fullstack"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(
        stderr(&o).contains("did you mean `--template`?"),
        "{}",
        stderr(&o)
    );
    assert!(!d.join("fullstack").exists());
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

/// `git` in `dir`, with no configuration of the machine's.
fn git(dir: &Path, args: &[&str]) {
    let o = Command::new("git")
        .args([
            "-c",
            "user.name=hyve",
            "-c",
            "user.email=hyve@example.com",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(dir)
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(o.status.success(), "git {args:?}: {}", stderr(&o));
}

/// `members = [...]` of a root manifest, as listed.
fn listed(root: &str) -> Vec<String> {
    root.lines()
        .skip_while(|l| !l.starts_with("members = ["))
        .skip(1)
        .take_while(|l| l.trim() != "]")
        .map(|l| l.trim().trim_end_matches(',').trim_matches('"').to_owned())
        .collect()
}

#[test]
fn add_and_remove_keep_members() {
    let d = temp(&[]);
    let o = hyve(&d, &["init", "mono", "--template", "monorepo"]);
    assert!(o.status.success(), "{}", stderr(&o));
    let mono = d.join("mono");
    let root = || std::fs::read_to_string(mono.join("Cargo.toml")).unwrap();
    let read = |p: &str| std::fs::read_to_string(mono.join(p)).unwrap();

    // A UI app: the next page port after web's 8080.
    let o = hyve(&mono, &["add", "ui", "admin"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(
        stdout(&o).contains("Added admin · UI app for web")
            && stdout(&o).contains("http://127.0.0.1:8081/"),
        "{}",
        stdout(&o)
    );
    assert_eq!(
        listed(&root()),
        ["apps/admin", "apps/api", "apps/web", "crates/shared"]
    );
    let admin = read("apps/admin/Cargo.toml");
    for line in [
        "name = \"admin\"",
        "dev-port = 8081",
        "web = true",
        "hyve.workspace = true",
    ] {
        assert!(admin.contains(line), "{line}: {admin}");
    }
    // An API server: the next server port after api's 3000, and its own
    // address variable.
    let o = hyve(&mono, &["add", "api", "billing"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(stdout(&o).contains("BILLING_ADDR"), "{}", stdout(&o));
    assert!(read("apps/billing/Cargo.toml").contains("server-port = 3001"));
    assert!(read("apps/billing/src/main.rs").contains("const ADDR_ENV: &str = \"BILLING_ADDR\";"));
    // A library: a member and a workspace dependency.
    let o = hyve(&mono, &["add", "lib", "common", "--yes"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(
        root().contains(
            "shared = { path = \"crates/shared\" }\ncommon = { path = \"crates/common\" }\n"
        ),
        "{}",
        root()
    );
    assert!(
        stdout(&o).contains("common.workspace = true"),
        "{}",
        stdout(&o)
    );
    let meta = cargo_metadata(&mono);
    assert!(meta.status.success(), "{}", stderr(&meta));
    let meta = stdout(&meta);
    for needed in [
        "\"name\":\"admin\"",
        "\"name\":\"billing\"",
        "\"name\":\"common\"",
        "\"server-port\":3001",
    ] {
        assert!(meta.contains(needed), "{needed}: {meta}");
    }

    // A clash fails and leaves the root as it was; a bad name, an unknown
    // kind and a missing name are usage errors.
    let before = root();
    for (args, code) in [
        (&["add", "ui", "admin"][..], 1),
        (&["add", "lib", "shared"], 1),
        (&["add", "api", "web"], 1),
        (&["add", "ui", "1bad"], 2),
        // A name that would not build or would fail `hyve lint`: a
        // keyword, capitals, a crate the members depend on.
        (&["add", "ui", "gen"], 2),
        (&["add", "lib", "MyLib"], 2),
        (&["add", "ui", "serge"], 2),
        (&["add", "uii", "x"], 2),
        (&["add", "ui"], 2),
        (&["add"], 2),
        (&["add", "ui", "x", "--port", "8080"], 1),
        (&["add", "ui", "x", "--api", "nope"], 2),
    ] {
        let o = hyve(&mono, args);
        assert_eq!(o.status.code(), Some(code), "{args:?}: {}", stderr(&o));
        assert_eq!(root(), before, "{args:?}");
    }
    for folder in [
        "apps/x",
        "apps/1bad",
        "apps/gen",
        "crates/MyLib",
        "apps/serge",
    ] {
        assert!(!mono.join(folder).exists(), "{folder}");
    }
    let o = hyve(&mono, &["add", "uii", "x"]);
    assert!(
        stderr(&o).contains("did you mean `hyve add ui`?"),
        "{}",
        stderr(&o)
    );

    // Removing: what others depend on stays, unless they go too.
    git(&mono, &["init", "-q"]);
    git(&mono, &["add", "-A"]);
    git(&mono, &["commit", "-q", "-m", "init"]);
    let o = hyve(&mono, &["remove", "shared", "--yes"]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert!(
        stderr(&o).contains("shared is used by api and web")
            && stderr(&o).contains("hyve remove api web shared"),
        "{}",
        stderr(&o)
    );
    // Outside a terminal, it is said with --yes.
    let o = hyve(&mono, &["remove", "admin"]);
    assert_eq!(o.status.code(), Some(2), "{}", stderr(&o));
    assert!(
        stderr(&o).contains("hyve remove admin --yes"),
        "{}",
        stderr(&o)
    );
    let o = hyve(&mono, &["remove", "nope", "--yes"]);
    assert_eq!(o.status.code(), Some(2), "{}", stderr(&o));
    assert_eq!(root(), before);
    let o = hyve(&mono, &["remove", "web", "apps/api", "shared", "--yes"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(
        stdout(&o).contains("Removed web, api and shared"),
        "{}",
        stdout(&o)
    );
    assert_eq!(
        listed(&root()),
        ["apps/admin", "apps/billing", "crates/common"]
    );
    assert!(!root().contains("shared ="), "{}", root());
    for gone in ["apps/web", "apps/api", "crates/shared"] {
        assert!(!mono.join(gone).exists(), "{gone}");
    }
    assert!(mono.join("migrations").is_dir(), "the database stays");
    assert!(cargo_metadata(&mono).status.success());

    // Work git does not have is deleted only when that is said too.
    std::fs::write(mono.join("apps/billing/src/extra.rs"), "// mine\n").unwrap();
    let before = root();
    let o = hyve(&mono, &["remove", "billing", "--yes"]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert!(
        stderr(&o).contains("work git does not have: src/extra.rs (new)"),
        "{}",
        stderr(&o)
    );
    assert!(mono.join("apps/billing/src/extra.rs").exists());
    assert_eq!(root(), before);
    let o = hyve(&mono, &["remove", "billing", "--yes", "--force"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(!mono.join("apps/billing").exists());
    // `--keep-files` takes it off the list and puts it in `exclude`, and
    // says how it becomes a member again.
    let o = hyve(&mono, &["remove", "common", "--yes", "--keep-files"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(mono.join("crates/common/Cargo.toml").exists());
    assert_eq!(listed(&root()), ["apps/admin"]);
    assert!(
        root().contains("exclude = [\n    \"crates/common\",\n]"),
        "{}",
        root()
    );
    assert!(
        stdout(&o).contains("put in [workspace] exclude (it builds once back in members)"),
        "{}",
        stdout(&o)
    );
    // hyve in the kept folder says where it is, not to make a monorepo.
    let o = hyve(&mono.join("crates/common"), &["add", "lib", "x"]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert!(
        stderr(&o).contains("crates/common is inside the workspace at")
            && stderr(&o).contains("put \"crates/common\" back in [workspace] members")
            && !stderr(&o).contains("--template monorepo"),
        "{}",
        stderr(&o)
    );
    // Put back in members, and later deleted for good: its line in
    // `exclude` goes with it, and the list with its last line.
    let back = root().replace(
        "    \"apps/admin\",\n",
        "    \"apps/admin\",\n    \"crates/common\",\n",
    );
    std::fs::write(mono.join("Cargo.toml"), back).unwrap();
    let o = hyve(&mono, &["remove", "common", "--yes", "--force"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(!mono.join("crates/common").exists());
    assert!(!root().contains("exclude"), "{}", root());
    assert!(
        stdout(&o).contains("\"crates/common\" out of [workspace] exclude"),
        "{}",
        stdout(&o)
    );
    // The last member stays.
    let o = hyve(&mono, &["remove", "admin", "--yes", "--force"]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert!(stderr(&o).contains("needs one member"), "{}", stderr(&o));
    assert!(mono.join("apps/admin").exists());
}

#[test]
fn add_refuses_a_single_package() {
    let d = temp(&[]);
    let o = hyve(&d, &["init", "app", "--template", "serge-app"]);
    assert!(o.status.success(), "{}", stderr(&o));
    let app = d.join("app");
    let before = std::fs::read_to_string(app.join("Cargo.toml")).unwrap();
    let o = hyve(&app, &["add", "ui", "admin"]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert!(
        stderr(&o).contains("app is one package; `hyve add` adds apps to a monorepo")
            && stderr(&o).contains("`hyve new <name> --template monorepo`"),
        "{}",
        stderr(&o)
    );
    let o = hyve(&app, &["remove", "app", "--yes"]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert!(stderr(&o).contains("nothing to remove"), "{}", stderr(&o));
    assert_eq!(
        std::fs::read_to_string(app.join("Cargo.toml")).unwrap(),
        before
    );
    assert!(!app.join("apps").exists());
    // Outside any workspace: says how to make one.
    let o = hyve(&d, &["add", "ui", "admin"]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert!(stderr(&o).contains("--template monorepo"), "{}", stderr(&o));
}

#[test]
fn add_reports_an_unreadable_workspace_table() {
    let root =
        "[workspace]\nresolver = \"3\"\nexclude = [\"\"\"tools\"\"\"]\nmembers = [\"apps/web\"]\n";
    let d = temp(&[
        ("Cargo.toml", root),
        (
            "apps/web/Cargo.toml",
            "[package]\nname = \"web\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        ),
        ("apps/web/src/lib.rs", ""),
    ]);
    // Cargo reads it; hyve's reader does not.
    assert!(cargo_metadata(&d).status.success());
    let o = hyve(&d, &["add", "lib", "common"]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    let err = stderr(&o);
    assert!(
        err.contains("uses syntax hyve does not read (line 3: multi-line strings)")
            && err.contains(
                "nothing was written; add \"crates/common\" to [workspace] members by hand"
            ),
        "{err}"
    );
    assert_eq!(std::fs::read_to_string(d.join("Cargo.toml")).unwrap(), root);
    assert!(!d.join("crates").exists());
    let o = hyve(&d, &["remove", "web", "--yes", "--force"]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert!(d.join("apps/web/Cargo.toml").exists());
}

/// When Cargo does not take the edited root, `hyve add` and `hyve remove`
/// put it back and leave no folder of theirs.
#[test]
fn an_edit_cargo_refuses_is_put_back() {
    let a = "[package]\nname = \"a\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
    let b = "[package]\nname = \"b\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
    // An inherited dependency Cargo cannot read: the root is fine until a
    // member uses it.
    let root = "[workspace]\nresolver = \"3\"\nmembers = [\n    \"libs/a\",\n    \"libs/b\",\n]\n\n[workspace.dependencies]\nhyve = \"not a version\"\n";
    let d = temp(&[
        ("Cargo.toml", root),
        ("libs/a/Cargo.toml", a),
        ("libs/a/src/lib.rs", ""),
        ("libs/b/Cargo.toml", b),
        ("libs/b/src/lib.rs", ""),
    ]);
    let o = hyve(&d, &["add", "api", "x", "--port", "13002"]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert!(
        stderr(&o).contains("Cargo does not take apps/x as a member")
            && stderr(&o).contains("Cargo.toml is as it was"),
        "{}",
        stderr(&o)
    );
    assert_eq!(std::fs::read_to_string(d.join("Cargo.toml")).unwrap(), root);
    assert!(!d.join("apps").exists(), "the folder it made is gone too");
    assert!(!d.join("hyve.toml").exists(), "and the settings it made");
    assert!(
        !d.join("migrations").exists(),
        "and the migrations/ it made"
    );
    #[cfg(unix)]
    {
        // A Cargo that refuses what `hyve remove` wrote: its second
        // `metadata` (the check after the edit) fails.
        use std::os::unix::fs::PermissionsExt;
        let wrapper = d.join("refusing-cargo");
        std::fs::write(
            &wrapper,
            "#!/bin/sh\nif [ \"$1\" = metadata ]; then\n  n=$(cat \"$COUNT\" 2>/dev/null || echo 0); n=$((n + 1)); echo $n > \"$COUNT\"\n  if [ $n -ge 2 ]; then\n    if [ -n \"$THEIRS\" ]; then echo \"$THEIRS\" >> Cargo.toml; fi\n    echo 'error: refused for the test' >&2; exit 101\n  fi\nfi\nexec \"$REAL_CARGO\" \"$@\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
        let o = Command::new(env!("CARGO_BIN_EXE_hyve"))
            .args(["remove", "b", "--yes", "--force"])
            .current_dir(&d)
            .env("CARGO", &wrapper)
            .env(
                "REAL_CARGO",
                std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()),
            )
            .env("COUNT", d.join("count"))
            .env("CARGO_NET_OFFLINE", "true")
            .output()
            .unwrap();
        assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
        assert!(
            stderr(&o).contains("refused for the test")
                && stderr(&o).contains("Cargo.toml is as it was"),
            "{}",
            stderr(&o)
        );
        assert_eq!(std::fs::read_to_string(d.join("Cargo.toml")).unwrap(), root);
        assert!(d.join("libs/b/Cargo.toml").exists());
        // Written again by someone else before Cargo's word came: what is
        // there now stays, and hyve says so rather than "as it was".
        std::fs::remove_file(d.join("count")).unwrap();
        let o = Command::new(env!("CARGO_BIN_EXE_hyve"))
            .args(["remove", "b", "--yes", "--force"])
            .current_dir(&d)
            .env("CARGO", &wrapper)
            .env(
                "REAL_CARGO",
                std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()),
            )
            .env("COUNT", d.join("count"))
            .env("THEIRS", "# theirs")
            .env("CARGO_NET_OFFLINE", "true")
            .output()
            .unwrap();
        assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
        assert!(
            stderr(&o).contains("Cargo.toml changed after hyve wrote it, so hyve left it as it is")
                && !stderr(&o).contains("as it was"),
            "{}",
            stderr(&o)
        );
        let now = std::fs::read_to_string(d.join("Cargo.toml")).unwrap();
        assert!(
            now.ends_with("# theirs\n") && !now.contains("\"libs/b\""),
            "{now}"
        );
        assert!(d.join("libs/b/Cargo.toml").exists());
        // With a pattern in members, a refusal is still Cargo's alone: no
        // steps by hand for a folder the pattern takes in.
        let patterned = "[workspace]\nresolver = \"3\"\nmembers = [\n    \"crates/*\",\n    \"libs/a\",\n    \"libs/b\",\n]\n";
        std::fs::write(d.join("Cargo.toml"), patterned).unwrap();
        std::fs::create_dir_all(d.join("crates/c/src")).unwrap();
        std::fs::write(d.join("crates/c/Cargo.toml"), a.replace("\"a\"", "\"c\"")).unwrap();
        std::fs::write(d.join("crates/c/src/lib.rs"), "").unwrap();
        std::fs::remove_file(d.join("count")).unwrap();
        let o = Command::new(env!("CARGO_BIN_EXE_hyve"))
            .args(["remove", "b", "--yes", "--force"])
            .current_dir(&d)
            .env("CARGO", &wrapper)
            .env(
                "REAL_CARGO",
                std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()),
            )
            .env("COUNT", d.join("count"))
            .env("CARGO_NET_OFFLINE", "true")
            .output()
            .unwrap();
        assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
        assert!(
            stderr(&o).contains("refused for the test")
                && stderr(&o).contains("help: nothing was removed; Cargo.toml is as it was\n")
                && !stderr(&o).contains("by hand"),
            "{}",
            stderr(&o)
        );
        assert_eq!(
            std::fs::read_to_string(d.join("Cargo.toml")).unwrap(),
            patterned
        );
        assert!(d.join("libs/b/Cargo.toml").exists());
    }
}

/// A virtual workspace written by hand: the root's text, and a library
/// package in each folder, named after the folder.
fn workspace(root: &str, folders: &[&str]) -> PathBuf {
    let mut files = vec![("Cargo.toml".to_owned(), root.to_owned())];
    for folder in folders {
        let name = folder.rsplit('/').next().unwrap();
        files.push((
            format!("{folder}/Cargo.toml"),
            format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"),
        ));
        files.push((format!("{folder}/src/lib.rs"), String::new()));
    }
    let d = temp(
        &files
            .iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect::<Vec<_>>(),
    );
    assert!(cargo_metadata(&d).status.success(), "Cargo reads {root}");
    d
}

/// The dependencies of the workspace in forms hyve reads but does not edit:
/// it says where, and writes nothing.
#[test]
fn dependencies_hyve_does_not_edit_are_named() {
    let read = |d: &Path| std::fs::read_to_string(d.join("Cargo.toml")).unwrap();
    for (entry, place) in [
        (
            "[workspace.dependencies]\nb.path = \"libs/b\"\n",
            "(line 6: `b.path = \"libs/b\"`)",
        ),
        (
            "[workspace.dependencies.b]\npath = \"libs/b\"\n",
            "(line 5: the table [workspace.dependencies.b])",
        ),
    ] {
        let root =
            format!("[workspace]\nresolver = \"3\"\nmembers = [\"libs/a\", \"libs/b\"]\n\n{entry}");
        let d = workspace(&root, &["libs/a", "libs/b"]);
        let o = hyve(&d, &["remove", "b", "--yes", "--force"]);
        assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
        assert!(
            stderr(&o).contains(place) && stderr(&o).contains("nothing was removed"),
            "{}",
            stderr(&o)
        );
        assert_eq!(read(&d), root);
        assert!(d.join("libs/b/src/lib.rs").exists());
    }
    // A table hyve cannot read is said to be one, with no entry to delete.
    let root = "[workspace]\nresolver = \"3\"\nmembers = [\"libs/a\", \"libs/b\"]\n\n[workspace.dependencies]\nx = { version = \"\"\"1\"\"\" }\n";
    let d = workspace(root, &["libs/a", "libs/b"]);
    let o = hyve(&d, &["remove", "b", "--yes", "--force"]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert!(
        stderr(&o).contains("uses syntax hyve does not read (line 6: multi-line strings)")
            && !stderr(&o).contains("delete the entry"),
        "{}",
        stderr(&o)
    );
    assert_eq!(read(&d), root);
    // A name a table of its own has is taken: said before Cargo is asked.
    let root = "[workspace]\nresolver = \"3\"\nmembers = [\"libs/a\"]\n\n[workspace.dependencies.common]\nversion = \"1\"\n";
    let d = workspace(root, &["libs/a"]);
    let o = hyve(&d, &["add", "lib", "common"]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert!(
        stderr(&o).contains("`common` names a crate the workspace uses already"),
        "{}",
        stderr(&o)
    );
    assert_eq!(read(&d), root);
    // Another name has no [workspace.dependencies] to go in, and a second
    // definition of the table is never made.
    let o = hyve(&d, &["add", "lib", "util"]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert!(
        stderr(&o).contains(
            "(line 5: [workspace.dependencies.common] without a [workspace.dependencies] header)"
        ),
        "{}",
        stderr(&o)
    );
    assert_eq!(read(&d), root);
    // Dependencies written as dotted keys under [workspace]: a library's
    // line has no table to go in, and a second one is never made.
    let root =
        "[workspace]\nresolver = \"3\"\nmembers = [\"libs/a\"]\ndependencies.serde = \"1\"\n";
    let d = workspace(root, &["libs/a"]);
    let o = hyve(&d, &["add", "lib", "common"]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert!(
        stderr(&o)
            .contains("(line 4: dotted keys under [workspace]: `dependencies.serde = \"1\"`)"),
        "{}",
        stderr(&o)
    );
    assert_eq!(read(&d), root);
    // An inline table there is named so.
    let root =
        "[workspace]\nresolver = \"3\"\nmembers = [\"libs/a\"]\ndependencies = { serde = \"1\" }\n";
    let d = workspace(root, &["libs/a"]);
    let o = hyve(&d, &["add", "lib", "common"]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert!(
        stderr(&o).contains(
            "(line 4: an inline table under [workspace]: `dependencies = { serde = \"1\" }`)"
        ),
        "{}",
        stderr(&o)
    );
    assert_eq!(read(&d), root);
    assert!(!d.join("crates").exists());
}

/// Roots written other ways than hyve's template: `default-members`, a byte
/// order mark, patterns in members, a link.
#[test]
fn add_and_remove_in_roots_written_by_hand() {
    let read = |d: &Path| std::fs::read_to_string(d.join("Cargo.toml")).unwrap();
    // The only default member goes, and so does the key: an empty list
    // would build nothing.
    let d = workspace(
        "[workspace]\nresolver = \"3\"\nmembers = [\"libs/a\", \"libs/b\"]\ndefault-members = [\"libs/b\"]\n",
        &["libs/a", "libs/b"],
    );
    let o = hyve(&d, &["remove", "b", "--yes", "--force"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(
        read(&d),
        "[workspace]\nresolver = \"3\"\nmembers = [\"libs/a\"]\n"
    );

    // A byte order mark before the header stays where it is.
    let d = workspace(
        "\u{feff}[workspace]\nresolver = \"3\"\nmembers = [\"libs/a\"]\n",
        &["libs/a"],
    );
    let o = hyve(&d, &["add", "lib", "common"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(
        read(&d).starts_with(
            "\u{feff}[workspace]\nresolver = \"3\"\nmembers = [\"crates/common\", \"libs/a\"]\n"
        ),
        "{:?}",
        read(&d)
    );
    assert!(cargo_metadata(&d).status.success());

    // A pattern in members takes the new folder in: no line of its own.
    let root = "[workspace]\nresolver = \"3\"\nmembers = [\"crates/*\", \"libs/a\"]\n";
    let d = workspace(root, &["libs/a", "crates/x"]);
    let o = hyve(&d, &["add", "lib", "common"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(
        stdout(&o).contains("\"crates/*\" in [workspace] members takes it in"),
        "{}",
        stdout(&o)
    );
    assert!(
        read(&d).starts_with(root) && read(&d).contains("common = { path = \"crates/common\" }"),
        "{}",
        read(&d)
    );
    assert!(stdout(&cargo_metadata(&d)).contains("\"name\":\"common\""));
    // Only the pattern takes it in: refused before anything is written,
    // with what to do by hand, the pattern and its dependency line included.
    let written = read(&d);
    let o = hyve(&d, &["remove", "common", "--yes", "--force"]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert!(
        stderr(&o).contains("crates/common is a member through a pattern in [workspace] members")
            && stderr(&o).contains(
                "by hand, take `common` out of [workspace.dependencies], then delete the folder (and the pattern, if it then matches nothing) or put it in [workspace] exclude"
            ),
        "{}",
        stderr(&o)
    );
    assert_eq!(read(&d), written);
    // A member with no dependency line: only the folder and the pattern.
    let o = hyve(&d, &["remove", "x", "--yes", "--force"]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert!(
        stderr(&o).contains(
            "hyve edits listed paths only: delete the folder by hand (and the pattern, if it then matches nothing), or put it in [workspace] exclude"
        ),
        "{}",
        stderr(&o)
    );
    assert_eq!(read(&d), written);
    // One another member uses: that is said first, and nothing tells it to
    // take out a line the other member needs.
    let user = d.join("libs/a/Cargo.toml");
    let plain = std::fs::read_to_string(&user).unwrap();
    std::fs::write(
        &user,
        format!("{plain}\n[dependencies]\ncommon.workspace = true\n"),
    )
    .unwrap();
    let o = hyve(&d, &["remove", "common", "--yes", "--force"]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert!(
        stderr(&o).contains("common is used by a (path dependencies in libs/a/Cargo.toml)")
            && !stderr(&o).contains("take `common`"),
        "{}",
        stderr(&o)
    );
    assert_eq!(read(&d), written);
    std::fs::write(&user, plain).unwrap();
    // A line beside the pattern: removing the line leaves the pattern, so
    // the folder goes only by hand, or into `exclude`.
    let listed_too = read(&d).replace("\"libs/a\"]", "\"crates/common\", \"libs/a\"]");
    std::fs::write(d.join("Cargo.toml"), &listed_too).unwrap();
    let o = hyve(&d, &["remove", "common", "--yes", "--force"]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert!(
        stderr(&o).contains("crates/common would still be a member through a pattern")
            && stderr(&o).contains(
                "Cargo.toml is as it was; by hand, take \"crates/common\" out of [workspace] members, `common` out of [workspace.dependencies], and delete the folder"
            ),
        "{}",
        stderr(&o)
    );
    assert_eq!(read(&d), listed_too);
    // Done by hand as the help says, the workspace still reads.
    let line = "common = { path = \"crates/common\" }\n";
    assert!(listed_too.contains(line), "{listed_too}");
    let by_hand = workspace(&listed_too, &["libs/a", "crates/x", "crates/common"]);
    std::fs::write(
        by_hand.join("Cargo.toml"),
        listed_too
            .replace("\"crates/common\", ", "")
            .replace(line, ""),
    )
    .unwrap();
    std::fs::remove_dir_all(by_hand.join("crates/common")).unwrap();
    let o = cargo_metadata(&by_hand);
    assert!(o.status.success(), "{}", stderr(&o));
    let o = hyve(&d, &["remove", "common", "--yes", "--keep-files"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(
        read(&d).contains("exclude = [\n    \"crates/common\",\n]"),
        "{}",
        read(&d)
    );
    assert!(!stdout(&cargo_metadata(&d)).contains("\"name\":\"common\""));
    assert!(d.join("crates/common/src/lib.rs").exists());

    // Two kept folders: how they build again, said of both.
    let d = workspace(
        "[workspace]\nresolver = \"3\"\nmembers = [\"libs/a\", \"libs/b\", \"libs/c\"]\n",
        &["libs/a", "libs/b", "libs/c"],
    );
    let o = hyve(&d, &["remove", "b", "c", "--yes", "--keep-files"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(
        stdout(&o).contains(
            "libs/b and libs/c kept and put in [workspace] exclude (they build once back in members)"
        ),
        "{}",
        stdout(&o)
    );

    // A root that is a link to the file: hyve would replace the link, so it
    // says so and writes nothing.
    #[cfg(unix)]
    {
        let d = workspace(
            "[workspace]\nresolver = \"3\"\nmembers = [\"libs/a\", \"libs/b\"]\n",
            &["libs/a", "libs/b"],
        );
        std::fs::create_dir(d.join("config")).unwrap();
        std::fs::rename(d.join("Cargo.toml"), d.join("config/workspace.toml")).unwrap();
        std::os::unix::fs::symlink("config/workspace.toml", d.join("Cargo.toml")).unwrap();
        for args in [
            &["add", "lib", "common"][..],
            &["remove", "b", "--yes", "--keep-files"],
        ] {
            let o = hyve(&d, args);
            assert_eq!(o.status.code(), Some(1), "{args:?}: {}", stderr(&o));
            assert!(
                stderr(&o).contains("Cargo.toml is a link to config/workspace.toml"),
                "{}",
                stderr(&o)
            );
            assert!(
                std::fs::symlink_metadata(d.join("Cargo.toml"))
                    .unwrap()
                    .file_type()
                    .is_symlink()
            );
        }
        assert!(!d.join("crates").exists());
        assert!(listed(&read(&d)).is_empty() && read(&d).contains("\"libs/b\""));
    }
}

/// When Cargo refuses the workspace, hyve says which line to change: a
/// listed folder that is gone, a member's manifest it cannot read.
#[test]
fn a_workspace_cargo_refuses_is_explained() {
    let d = workspace(
        "[workspace]\nresolver = \"3\"\nmembers = [\"libs/a\", \"libs/b\"]\n",
        &["libs/a", "libs/b"],
    );
    std::fs::remove_dir_all(d.join("libs/b")).unwrap();
    for args in [&["remove", "b", "--yes"][..], &["add", "lib", "x"]] {
        let o = hyve(&d, args);
        assert_eq!(o.status.code(), Some(1), "{args:?}: {}", stderr(&o));
        let err = stderr(&o);
        assert!(
            err.contains("libs/b is in [workspace] members but has no Cargo.toml")
                && err.contains("take \"libs/b\" out of [workspace] members in Cargo.toml")
                && !err.contains("--template monorepo"),
            "{args:?}: {err}"
        );
    }
    std::fs::write(
        d.join("Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"libs/a\"]\n",
    )
    .unwrap();
    std::fs::write(
        d.join("libs/a/Cargo.toml"),
        "[package]\nname = \"a\"\nversion = \"0.1.0\"\nedition = \"2024\"\ngarbage here\n",
    )
    .unwrap();
    let o = hyve(&d, &["add", "lib", "x"]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert!(
        stderr(&o).contains("in libs/a/Cargo.toml: `garbage here`") && !stderr(&o).contains("^"),
        "{}",
        stderr(&o)
    );
}

/// An API server added to a workspace without a hyve.toml gets one with
/// its database settings, which orbic's tools need; one that is there is
/// never written. Without a `migrations/` beside the root's hyve.toml it
/// gets an empty one: the server's build.rs watches that folder, and Cargo
/// would rebuild the server on every build while it is missing.
#[test]
fn an_api_server_gets_the_settings_it_needs() {
    let d = workspace(
        "[workspace]\nresolver = \"3\"\nmembers = [\"libs/a\"]\n",
        &["libs/a"],
    );
    let o = hyve(&d, &["add", "api", "billing", "--port", "13005"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(
        stdout(&o).contains("hyve.toml written with [orbic] dialect = \"sqlite\"")
            && stdout(&o).contains("migrations/ made for the database's .sql files"),
        "{}",
        stdout(&o)
    );
    let settings = std::fs::read_to_string(d.join("hyve.toml")).unwrap();
    assert!(settings.contains("[orbic]\n") && settings.contains("dialect = \"sqlite\""));
    assert_eq!(
        std::fs::read_to_string(d.join("migrations/.gitkeep")).unwrap(),
        ""
    );
    assert!(d.join("apps/billing/build.rs").is_file());
    std::fs::write(d.join("hyve.toml"), "# mine\n").unwrap();
    std::fs::write(
        d.join("migrations/0001_t.sql"),
        "CREATE TABLE t (id INTEGER);\n",
    )
    .unwrap();
    let o = hyve(&d, &["add", "api", "other", "--port", "13006"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(
        !stdout(&o).contains("hyve.toml") && !stdout(&o).contains("migrations"),
        "{}",
        stdout(&o)
    );
    assert_eq!(
        std::fs::read_to_string(d.join("hyve.toml")).unwrap(),
        "# mine\n"
    );
    assert!(d.join("migrations/0001_t.sql").is_file());
    // The root's hyve.toml is there and its migrations/ is not.
    std::fs::remove_dir_all(d.join("migrations")).unwrap();
    let o = hyve(&d, &["add", "api", "third", "--port", "13007"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(
        !stdout(&o).contains("hyve.toml") && stdout(&o).contains("migrations/ made"),
        "{}",
        stdout(&o)
    );
    assert!(d.join("migrations/.gitkeep").is_file());
}

/// What git does not have is named as it is, whatever the letters, and
/// every folder is tried before a failed delete is reported.
#[test]
fn remove_names_files_as_they_are_and_tries_every_folder() {
    let d = temp(&[]);
    let ws = d.join("작업").join("ws");
    let root = "[workspace]\nresolver = \"3\"\nmembers = [\"libs/a\", \"libs/b\", \"libs/c\"]\n";
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::write(ws.join("Cargo.toml"), root).unwrap();
    for name in ["a", "b", "c"] {
        let dir = ws.join("libs").join(name);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(
            dir.join("Cargo.toml"),
            format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"),
        )
        .unwrap();
        std::fs::write(dir.join("src/lib.rs"), "").unwrap();
    }
    git(&d, &["init", "-q"]);
    git(&d, &["add", "-A"]);
    git(&d, &["commit", "-q", "-m", "ws"]);
    std::fs::write(ws.join("libs/b/src/한글 é.rs"), "").unwrap();
    let o = hyve(&ws, &["remove", "b", "--yes"]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert!(
        stderr(&o).contains("libs/b has work git does not have: src/한글 é.rs (new)"),
        "{}",
        stderr(&o)
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let locked = ws.join("libs/b/locked");
        std::fs::create_dir(&locked).unwrap();
        std::fs::write(locked.join("f"), "").unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555)).unwrap();
        let o = hyve(&ws, &["remove", "b", "c", "--yes", "--force"]);
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
        assert!(
            stderr(&o).contains("libs/b is out of [workspace] members, but deleting it failed")
                && stderr(&o).contains("delete it by hand: libs/b"),
            "{}",
            stderr(&o)
        );
        assert!(!ws.join("libs/c").exists(), "the folder after it went too");
    }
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

/// `docs/01-dx-and-dsl.md` §2: `hyve build` builds the orbic server
/// binary. A declared server that requires its features is built with them,
/// and the package's own app is built without them.
#[test]
fn build_builds_declared_servers_with_their_features() {
    let server = |bin: &str| {
        format!(
            r#"
[package]
name = "notes-app"
version = "0.1.0"
edition = "2024"
[features]
server = []
[[bin]]
name = "notes-app-server"
path = "src/bin/server.rs"
required-features = ["server"]
[package.metadata.orbic.server]
bin = "{bin}"
features = ["server"]
"#
        )
    };
    let manifest = server("notes-app-server");
    let d = temp(&[
        (
            "Cargo.toml",
            "[workspace]\nmembers = [\"notes-app\", \"ui\"]\nresolver = \"3\"\n",
        ),
        ("notes-app/Cargo.toml", &manifest),
        ("notes-app/src/lib.rs", ""),
        (
            "notes-app/src/main.rs",
            "#[cfg(feature = \"server\")] compile_error!(\"the app was built with the server feature\");\nfn main() {}",
        ),
        (
            "notes-app/src/bin/server.rs",
            "#[cfg(not(feature = \"server\"))] compile_error!(\"no server feature\");\nfn main() {}",
        ),
        (
            "ui/Cargo.toml",
            "[package]\nname = \"ui\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        ),
        ("ui/src/lib.rs", ""),
    ]);
    let exe = |profile: &str, name: &str| {
        d.join("target")
            .join(profile)
            .join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
    };

    // Only the selected packages' servers.
    let o = hyve(&d, &["build", "--debug", "-p", "ui"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(!exe("debug", "notes-app-server").exists());

    for (args, profile) in [
        (&["build", "--debug"][..], "debug"),
        (&["build"], "release"),
    ] {
        let o = hyve(&d, args);
        assert!(o.status.success(), "{args:?}: {}", stderr(&o));
        assert!(exe(profile, "notes-app-server").is_file(), "{args:?}");
        assert!(exe(profile, "notes-app").is_file(), "{args:?}");
    }

    // A server executable the package does not have is an error.
    std::fs::write(d.join("notes-app/Cargo.toml"), server("nope")).unwrap();
    let o = hyve(&d, &["build", "--debug"]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert!(
        stderr(&o).contains("`notes-app` declares the server executable `nope`"),
        "{}",
        stderr(&o)
    );
}

/// A server declared with `default-features = false` (the fullstack
/// template's, so that it compiles no serge) is built without the package's
/// default features, while the app keeps them. Any other value is an error
/// that names the key, and `default_features` is one that names the right
/// spelling.
#[test]
fn build_builds_a_server_without_default_features_when_declared() {
    let manifest = |default_features: &str| {
        format!(
            r#"
[package]
name = "notes-app"
version = "0.1.0"
edition = "2024"
[workspace]
[features]
default = ["ui"]
ui = []
server = []
[[bin]]
name = "notes-app-server"
path = "src/bin/server.rs"
required-features = ["server"]
[[bin]]
name = "notes-app"
path = "src/main.rs"
required-features = ["ui"]
[package.metadata.orbic.server]
bin = "notes-app-server"
features = ["server"]
default-features = {default_features}
"#
        )
    };
    let d = temp(&[
        ("Cargo.toml", &manifest("false")),
        ("src/lib.rs", ""),
        (
            "src/main.rs",
            "#[cfg(not(feature = \"ui\"))] compile_error!(\"the app was built without ui\");\nfn main() {}",
        ),
        (
            "src/bin/server.rs",
            "#[cfg(feature = \"ui\")] compile_error!(\"the server was built with ui\");\n#[cfg(not(feature = \"server\"))] compile_error!(\"no server feature\");\nfn main() {}",
        ),
    ]);
    let o = hyve(&d, &["build", "--debug"]);
    assert!(o.status.success(), "{}", stderr(&o));
    for name in ["notes-app-server", "notes-app"] {
        let exe = d
            .join("target/debug")
            .join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        assert!(exe.is_file(), "{name}");
    }

    std::fs::write(d.join("Cargo.toml"), manifest("\"no\"")).unwrap();
    let o = hyve(&d, &["build", "--debug"]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert!(
        stderr(&o).contains(
            "`notes-app`'s `[package.metadata.orbic.server] default-features` must be `true` or `false`"
        ),
        "{}",
        stderr(&o)
    );

    std::fs::write(
        d.join("Cargo.toml"),
        manifest("false").replace("default-features", "default_features"),
    )
    .unwrap();
    let o = hyve(&d, &["build", "--debug"]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert!(
        stderr(&o)
            .contains("`notes-app` declares `default_features`; the key is `default-features`"),
        "{}",
        stderr(&o)
    );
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
#[cfg(unix)]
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

/// docs/01-dx-and-dsl.md §2, "페이지 크기": a release `hyve build` gives the
/// framework stages flags that make the page's wasm small, and only there;
/// the project's own choices and flags win.
#[cfg(unix)]
#[test]
fn a_release_build_gives_the_page_its_size_flags() {
    use std::os::unix::fs::PermissionsExt;
    let d = framework_workspace("0.1.0", Some("0.2.0"));
    let bin = d.join("bin");
    fake_tool(&bin, "orbic", "0.1.0", &["codegen"], 0);
    std::fs::write(
        bin.join("hyve-serge"),
        "#!/bin/sh\nif [ \"$1\" = stages ]; then printf '%s\\n' 0.2.0 build; exit 0; fi\n\
         echo \"serge $* | $CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS\" >> \"$HYVE_FAKE_LOG\"\n",
    )
    .unwrap();
    std::fs::set_permissions(
        bin.join("hyve-serge"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    let build = |args: &[&str], vars: &[(&str, &str)]| {
        let log = d.join("stages.log");
        let _ = std::fs::remove_file(&log);
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_hyve"));
        cmd.args(args)
            .current_dir(&d)
            .env(
                "PATH",
                format!(
                    "{}:{}",
                    bin.display(),
                    std::env::var("PATH").unwrap_or_default()
                ),
            )
            .env("HYVE_FAKE_LOG", &log)
            .env("CARGO_TARGET_DIR", d.join("target"))
            .env("CARGO_NET_OFFLINE", "true")
            // The machine's own Cargo configuration plays no part.
            .env("CARGO_HOME", d.join("cargo-home"))
            .env_remove("RUSTFLAGS")
            .env_remove("CARGO_ENCODED_RUSTFLAGS")
            .env_remove("CARGO_BUILD_RUSTFLAGS")
            .env_remove("CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS");
        for (k, v) in vars {
            cmd.env(k, v);
        }
        let o = cmd.output().unwrap();
        assert!(o.status.success(), "{}", stderr(&o));
        std::fs::read_to_string(&log).unwrap_or_default()
    };
    let all = "-C opt-level=z -C codegen-units=1 -C strip=symbols";
    assert_eq!(
        build(&["build"], &[]),
        format!("orbic codegen\nserge build | {all}\n")
    );
    assert_eq!(
        build(&["build", "--debug"], &[]),
        "orbic codegen\nserge build --debug | \n",
        "a debug page is not touched"
    );
    assert_eq!(
        build(&["build"], &[("RUSTFLAGS", "-C target-cpu=mvp")]),
        "orbic codegen\nserge build | \n",
        "RUSTFLAGS would hide them"
    );
    assert_eq!(
        build(
            &["build"],
            &[(
                "CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS",
                "--cfg mine"
            )]
        ),
        format!("orbic codegen\nserge build | {all} --cfg mine\n"),
        "the caller's own target flags come last, so they win"
    );
    let manifest = std::fs::read_to_string(d.join("Cargo.toml")).unwrap();
    std::fs::write(
        d.join("Cargo.toml"),
        format!("{manifest}\n[profile.release]\nopt-level = 3\n"),
    )
    .unwrap();
    assert_eq!(
        build(&["build"], &[]),
        "orbic codegen\nserge build | -C codegen-units=1 -C strip=symbols\n",
        "the project's own choice wins"
    );
    std::fs::create_dir_all(d.join(".cargo")).unwrap();
    std::fs::write(
        d.join(".cargo/config.toml"),
        "[build]\nrustflags = [\"--cfg\", \"mine\"]\n",
    )
    .unwrap();
    assert_eq!(
        build(&["build"], &[]),
        "orbic codegen\nserge build | \n",
        "build.rustflags would be dropped"
    );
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

/// A static site a build stage made (`HYVE_STAGE_REPORT`, docs/01 정적
/// 사이트) is shown after everything else, with the line that deploys it;
/// a stage that reports nothing adds nothing.
#[cfg(unix)]
#[test]
fn build_shows_a_reported_static_site_last() {
    use std::os::unix::fs::PermissionsExt;
    let d = framework_workspace("0.1.0", Some("0.2.0"));
    let bin = d.join("bin");
    fake_tool(&bin, "orbic", "0.1.0", &["codegen"], 0);
    let serge = bin.join("hyve-serge");
    std::fs::write(
        &serge,
        "#!/bin/sh\nif [ \"$1\" = stages ]; then printf '%s\\n' 0.2.0 build; exit 0; fi\necho \"serge $*\" >> \"$HYVE_FAKE_LOG\"\nprintf 'site\\tapp\\t%s/target/serge-site/app\\n' \"$(pwd -P)\" >> \"$HYVE_STAGE_REPORT\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&serge, std::fs::Permissions::from_mode(0o755)).unwrap();
    let (o, log) = hyve_with_tools(&d, &bin, &["build", "--debug"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(log, "orbic codegen\nserge build --debug\n");
    let err = stderr(&o);
    let last: Vec<&str> = err.lines().rev().take(2).collect();
    assert_eq!(
        last[0], "  deploy: wrangler pages deploy target/serge-site/app",
        "{err}"
    );
    assert!(
        last[1].ends_with("app static site target/serge-site/app"),
        "{err}"
    );

    fake_tool(&bin, "serge", "0.2.0", &["build"], 0);
    let (o, _) = hyve_with_tools(&d, &bin, &["build", "--debug"]);
    assert!(
        o.status.success() && !stderr(&o).contains("deploy:"),
        "{}",
        stderr(&o)
    );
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
    assert!(e.contains("cargo install orbic-cli --version 0.1.0"), "{e}");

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
    // Both below 0.1.4, the first release with signed archives: nothing is
    // downloaded, and no request leaves the machine.
    let d = registry_workspace("0.1.0", Some("0.1.1"));
    let bin = d.join("bin");
    telling_tool(&d.join("would-install"), "orbic", "0.1.0");
    telling_tool(&d.join("would-install"), "serge", "0.1.1");

    let run = hyve_installing(&d, &bin, &["dev", "--web"]);
    let e = stderr(&run.output);
    assert!(run.output.status.success(), "{e}");
    let tools = run.tools.display().to_string();
    // The two installs run side by side, so they may start in either order.
    let mut installs: Vec<&str> = run.installs.lines().collect();
    installs.sort_unstable();
    assert_eq!(
        installs,
        [
            format!("install orbic-cli --version =0.1.0 --locked --root {tools}/orbic-cli-0.1.0"),
            format!("install serge-cli --version =0.1.1 --locked --root {tools}/serge-cli-0.1.1"),
        ]
    );
    for line in [
        format!("hyve: installing orbic-cli 0.1.0 into {tools}/orbic-cli-0.1.0"),
        format!("hyve: installing serge-cli 0.1.1 into {tools}/serge-cli-0.1.1"),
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
            "serge dev --web | from {tools}/serge-cli-0.1.1/bin/hyve-serge | tools={tools} | install=1\n"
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
             serge codegen | from {tools}/serge-cli-0.1.1/bin/hyve-serge | tools={tools} | install=\n"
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
            e.contains("cargo install orbic-cli --version 0.1.0"),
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
    assert!(
        run.stages.contains("serge dev --web -p app "),
        "{}",
        run.stages
    );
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

/// The server starts while `wasm-bindgen` downloads, the page waits for
/// it, and a signal does not wait for a download that is slow
/// (`docs/01-dx-and-dsl.md` §2, `wasm-bindgen`을 먼저). SIGTERM goes to
/// `hyve` alone; Ctrl-C in a terminal goes to its whole process group,
/// which must not make the stop look like a failed download.
#[cfg(unix)]
#[test]
fn dev_starts_the_server_while_wasm_bindgen_downloads() {
    // The group case depends on which thread sees the signal first, so it
    // runs a few times.
    slow_download_stopped_by("TERM", false);
    for _ in 0..3 {
        slow_download_stopped_by("INT", true);
    }
}

#[cfg(unix)]
fn slow_download_stopped_by(signal: &str, group: bool) {
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::process::CommandExt;
    use std::time::{Duration, Instant};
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
    append("Cargo.toml", "\n[package.metadata.serge]\nweb = true\n");
    let bin = d.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let exe = |name: &str, body: &str| {
        let path = bin.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    // A download that does not end by itself.
    exe(
        "curl",
        "echo \"curl $$\" >> \"$HYVE_FAKE_LOG\"\nexec sleep 30",
    );
    // Stages that run until their lifeline closes.
    for (framework, version) in [("orbic", "0.1.0"), ("serge", "0.2.0")] {
        exe(
            &format!("hyve-{framework}"),
            &format!(
                "if [ \"$1\" = stages ]; then printf '%s\\n' {version} dev codegen; exit 0; fi\n\
                 echo \"{framework} $1\" >> \"$HYVE_FAKE_LOG\"\n\
                 cat > /dev/null"
            ),
        );
    }
    let log = d.join("stages.log");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_hyve"));
    cmd.arg("dev")
        .current_dir(&d)
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .env(
            "CARGO",
            std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()),
        )
        .env("CARGO_HOME", d.join("cargo-home"))
        .env("CARGO_TARGET_DIR", d.join("target"))
        .env("CARGO_NET_OFFLINE", "true")
        .env("HYVE_FAKE_LOG", &log)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    if group {
        // Its own group, as a shell gives a foreground job.
        cmd.process_group(0);
    }
    let child = cmd.spawn().unwrap();
    let said = || std::fs::read_to_string(&log).unwrap_or_default();
    let started = Instant::now();
    while !(said().contains("orbic dev") && said().contains("curl ")) {
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "the server and the download did not start: {}",
            said()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_millis(300));
    assert!(!said().contains("serge dev"), "the page waits: {}", said());
    let stopping = Instant::now();
    // `--` before a group's negative id: procps's `kill` (Linux) reads
    // `-<n>` after a signal as another signal.
    let to = if group {
        format!("-{}", child.id())
    } else {
        child.id().to_string()
    };
    let killed = Command::new("kill")
        .args(["-s", signal, "--", &to])
        .status()
        .unwrap();
    assert!(killed.success());
    let o = child.wait_with_output().unwrap();
    let code = if signal == "INT" { 130 } else { 143 };
    assert_eq!(o.status.code(), Some(code), "{}", stderr(&o));
    assert!(
        stopping.elapsed() < Duration::from_secs(5),
        "stopping took {:?}",
        stopping.elapsed()
    );
    let curl = said()
        .lines()
        .find_map(|l| l.strip_prefix("curl ").map(str::to_owned))
        .unwrap();
    let alive = Command::new("kill")
        .args(["-0", curl.trim()])
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(!alive.success(), "curl {curl} was left running");
    assert!(
        !stderr(&o).contains("could not download"),
        "a stop is not a failure: {}",
        stderr(&o)
    );
    let tools = d.join("cargo-home/hyve-tools");
    assert!(
        !tools
            .join(format!("wasm-bindgen-cli-{WASM_BINDGEN}/bin"))
            .exists()
    );
    let left: Vec<_> = std::fs::read_dir(&tools)
        .map(|r| r.map(|e| e.unwrap().file_name()).collect())
        .unwrap_or_default();
    assert!(
        !left
            .iter()
            .any(|n| n.to_string_lossy().contains(".download-")),
        "{left:?}"
    );
}

/// A port nothing listens on now (the system picked it).
#[cfg(unix)]
fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .unwrap()
}

/// A workspace of apps under `apps/`, each `(name, framework, metadata)`,
/// with local stand-ins for orbic 0.1.0 and serge 0.2.0, and `root_files`
/// beside the root manifest.
#[cfg(unix)]
fn apps_workspace(apps: &[(&str, &str, &str)], root_files: &[(&str, &str)]) -> PathBuf {
    let members: Vec<String> = apps
        .iter()
        .map(|(name, ..)| format!("\"apps/{name}\""))
        .collect();
    let mut files = vec![
        (
            "Cargo.toml".to_owned(),
            format!(
                "[workspace]\nresolver = \"3\"\nmembers = [{}]\n",
                members.join(", ")
            ),
        ),
        (
            "orbic/Cargo.toml".to_owned(),
            "[package]\nname = \"orbic\"\nversion = \"0.1.0\"\nedition = \"2024\"\n".to_owned(),
        ),
        ("orbic/src/lib.rs".to_owned(), String::new()),
        (
            "serge/Cargo.toml".to_owned(),
            "[package]\nname = \"serge\"\nversion = \"0.2.0\"\nedition = \"2024\"\n".to_owned(),
        ),
        ("serge/src/lib.rs".to_owned(), String::new()),
    ];
    for (name, framework, metadata) in apps {
        files.push((
            format!("apps/{name}/Cargo.toml"),
            format!(
                "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\n{framework} = {{ path = \"../../{framework}\" }}\n\n{metadata}\n"
            ),
        ));
        files.push((format!("apps/{name}/src/lib.rs"), String::new()));
    }
    for (path, text) in root_files {
        files.push(((*path).to_owned(), (*text).to_owned()));
    }
    temp(
        &files
            .iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect::<Vec<_>>(),
    )
}

/// A stand-in `hyve-<framework>` that lists `stages` and whose `dev`
/// logs its arguments and the addresses it was given, then runs `then`.
#[cfg(unix)]
fn addressed_tool(bin: &Path, framework: &str, version: &str, stages: &[&str], then: &str) {
    use std::os::unix::fs::PermissionsExt;
    let path = bin.join(format!("hyve-{framework}"));
    let script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = stages ]; then printf '%s\\n' {version} {stages}; exit 0; fi\n\
         echo \"{framework} $* | API_ADDR=${{API_ADDR-}} BILLING_ADDR=${{BILLING_ADDR-}} APP_ADDR=${{APP_ADDR-unset}} SERGE_API_URL=${{SERGE_API_URL-unset}}\" >> \"$HYVE_FAKE_LOG\"\n\
         {then}\n",
        stages = stages.join(" ")
    );
    std::fs::create_dir_all(bin).unwrap();
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// `hyve` with the stand-ins of `bin` first on `PATH` and no `APP_ADDR`
/// from this environment.
#[cfg(unix)]
fn hyve_dev(dir: &Path, bin: &Path, args: &[&str]) -> (Output, String) {
    let log = dir.join("stages.log");
    let _ = std::fs::remove_file(&log);
    let o = Command::new(env!("CARGO_BIN_EXE_hyve"))
        .args(args)
        .current_dir(dir)
        .env(
            "PATH",
            format!(
                "{}:{}",
                bin.display(),
                std::env::var("PATH").unwrap_or_default()
            ),
        )
        .env("HYVE_FAKE_LOG", &log)
        .env("CARGO_TARGET_DIR", dir.join("target"))
        .env("CARGO_NET_OFFLINE", "true")
        .env_remove("APP_ADDR")
        .output()
        .unwrap();
    let mut log: Vec<String> = std::fs::read_to_string(&log)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect();
    // The stages start together; their lines come in any order.
    log.sort();
    (o, log.join("\n"))
}

/// Each UI app gets its own `hyve-serge dev -p <app> --port <port>`; one
/// `hyve-orbic dev` gets every server's address (docs/01 §2, `hyve dev`).
#[cfg(unix)]
#[test]
fn dev_runs_one_serge_per_ui_app() {
    let (web, admin, api, billing) = (free_port(), free_port(), free_port(), free_port());
    let d = apps_workspace(
        &[
            (
                "web",
                "serge",
                &format!(
                    "[package.metadata.serge]\nweb = true\ndesktop = false\n[package.metadata.hyve]\ndev-port = {web}"
                ),
            ),
            (
                "admin",
                "serge",
                &format!(
                    "[package.metadata.serge]\nweb = true\ndesktop = false\n[package.metadata.hyve]\ndev-port = {admin}\napi-server = \"billing\""
                ),
            ),
            (
                "api",
                "orbic",
                &format!(
                    "[package.metadata.orbic.server]\nbin = \"api\"\n[package.metadata.hyve]\nserver-port = {api}"
                ),
            ),
            (
                "billing",
                "orbic",
                &format!(
                    "[package.metadata.orbic.server]\nbin = \"billing\"\n[package.metadata.hyve]\nserver-port = {billing}"
                ),
            ),
        ],
        &[],
    );
    let bin = d.join("bin");
    addressed_tool(&bin, "orbic", "0.1.0", &["codegen", "dev"], "sleep 0.5");
    addressed_tool(&bin, "serge", "0.2.0", &["build", "dev"], "sleep 0.5");
    let (o, log) = hyve_dev(&d, &bin, &["dev", "--no-install"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(
        log,
        [
            format!("orbic dev | API_ADDR=127.0.0.1:{api} BILLING_ADDR=127.0.0.1:{billing} APP_ADDR=unset SERGE_API_URL=unset"),
            format!("serge dev --web -p admin --port {admin} --api-proxy http://127.0.0.1:{billing}/v1 | API_ADDR= BILLING_ADDR= APP_ADDR=unset SERGE_API_URL=unset"),
            format!("serge dev --web -p web --port {web} | API_ADDR= BILLING_ADDR= APP_ADDR=unset SERGE_API_URL=unset"),
        ]
        .join("\n")
    );
    // Only those named, and every server.
    let (o, log) = hyve_dev(&d, &bin, &["dev", "web", "--no-install"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(
        log.starts_with("orbic dev |") && log.contains("-p web") && !log.contains("-p admin"),
        "{log}"
    );
}

/// A page gets `--web` unless the app has a window too; `--native` starts
/// windows only, and says which app it left out.
#[cfg(unix)]
#[test]
fn dev_passes_web_unless_desktop() {
    let (both, page) = (free_port(), free_port());
    let d = apps_workspace(
        &[
            (
                "both",
                "serge",
                &format!(
                    "[package.metadata.serge]\nweb = true\ndesktop = true\n[package.metadata.hyve]\ndev-port = {both}"
                ),
            ),
            (
                "page",
                "serge",
                &format!(
                    "[package.metadata.serge]\nweb = true\ndesktop = false\n[package.metadata.hyve]\ndev-port = {page}"
                ),
            ),
        ],
        &[(
            "hyve.toml",
            "[serge]\napi_proxy = \"http://127.0.0.1:4999/api\"\n",
        )],
    );
    let bin = d.join("bin");
    addressed_tool(&bin, "serge", "0.2.0", &["build", "dev"], "sleep 0.3");
    let (o, log) = hyve_dev(&d, &bin, &["dev", "--no-install"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert_eq!(
        log,
        [
            format!("serge dev --web -p page --port {page} | API_ADDR= BILLING_ADDR= APP_ADDR=unset SERGE_API_URL=unset"),
            format!("serge dev -p both --port {both} | API_ADDR= BILLING_ADDR= APP_ADDR=unset SERGE_API_URL=http://127.0.0.1:4999/api"),
        ]
        .join("\n")
    );
    let (o, log) = hyve_dev(&d, &bin, &["dev", "--native", "--no-install"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(
        log.starts_with("serge dev --native -p both |") && !log.contains("-p page"),
        "{log}"
    );
    assert!(
        stderr(&o).contains("hyve: page has no window; it is not started"),
        "{}",
        stderr(&o)
    );
    let o = hyve_dev(&d, &bin, &["dev", "--web", "--native"]).0;
    assert_eq!(o.status.code(), Some(2), "{}", stderr(&o));
}

/// A desktop-only app runs with `--native -p`, although serge 0.1.2 lists
/// no `dev` stage for it; an app from before the `desktop` key is told how
/// to open its window.
#[cfg(unix)]
#[test]
fn dev_runs_a_desktop_only_app_natively() {
    let old = free_port();
    let d = apps_workspace(
        &[(
            "desk",
            "serge",
            "[package.metadata.serge]\nweb = false\ndesktop = true",
        )],
        &[],
    );
    let bin = d.join("bin");
    addressed_tool(&bin, "serge", "0.2.0", &["build", "widgets"], "sleep 0.3");
    let (o, log) = hyve_dev(&d, &bin, &["dev", "--no-install"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(log.starts_with("serge dev --native -p desk |"), "{log}");
    // The tool is still checked: another version is not run.
    addressed_tool(&bin, "serge", "0.1.9", &["build", "widgets"], "sleep 0.3");
    let (o, log) = hyve_dev(&d, &bin, &["dev", "--no-install"]);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert!(
        stderr(&o).contains("`hyve-serge` is serge 0.1.9, but this workspace uses serge 0.2.0"),
        "{}",
        stderr(&o)
    );
    assert!(log.is_empty(), "{log}");

    let d = apps_workspace(
        &[(
            "old",
            "serge",
            &format!(
                "[package.metadata.serge]\nweb = true\n[package.metadata.hyve]\ndev-port = {old}"
            ),
        )],
        &[("apps/old/src/main.rs", "fn main() {}\n")],
    );
    addressed_tool(&bin, "serge", "0.2.0", &["build", "dev"], "sleep 0.3");
    let (o, log) = hyve_dev(&d, &bin, &["dev", "--no-install"]);
    assert!(o.status.success(), "{}", stderr(&o));
    assert!(
        log.starts_with(&format!("serge dev --web -p old --port {old} |")),
        "{log}"
    );
    assert!(
        stderr(&o).contains("write `desktop = true`"),
        "{}",
        stderr(&o)
    );
}

/// A server port that is taken moves, and the page's proxy follows it.
#[cfg(unix)]
#[test]
fn dev_moves_a_taken_server_port() {
    let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = held.local_addr().unwrap().port();
    let page = free_port();
    let d = apps_workspace(
        &[
            (
                "web",
                "serge",
                &format!(
                    "[package.metadata.serge]\nweb = true\ndesktop = false\n[package.metadata.hyve]\ndev-port = {page}"
                ),
            ),
            (
                "api",
                "orbic",
                &format!(
                    "[package.metadata.orbic.server]\nbin = \"api\"\n[package.metadata.hyve]\nserver-port = {port}"
                ),
            ),
        ],
        &[(
            "hyve.toml",
            &format!("[serge]\napi_proxy = \"http://127.0.0.1:{port}/v1\"\n"),
        )],
    );
    let bin = d.join("bin");
    addressed_tool(&bin, "orbic", "0.1.0", &["codegen", "dev"], "sleep 0.3");
    addressed_tool(&bin, "serge", "0.2.0", &["build", "dev"], "sleep 0.3");
    let (o, log) = hyve_dev(&d, &bin, &["dev", "--no-install"]);
    assert!(o.status.success(), "{}", stderr(&o));
    let moved = log
        .lines()
        .find_map(|l| l.split("API_ADDR=127.0.0.1:").nth(1))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|p| p.parse::<u16>().ok())
        .unwrap_or_else(|| panic!("{log}"));
    assert!(moved > port, "{log}");
    assert!(
        log.contains(&format!("APP_ADDR=127.0.0.1:{moved}")),
        "{log}"
    );
    assert!(
        log.contains(&format!("--api-proxy http://127.0.0.1:{moved}/v1")),
        "{log}"
    );
    let e = stderr(&o);
    assert!(
        e.contains(&format!("hyve: {port} is taken (lsof -nP -iTCP:{port} -sTCP:LISTEN shows who); api moves to {moved} for this session")),
        "{e}"
    );
    drop(held);
}

/// An app that is not there is a usage error that names the ones that are.
#[cfg(unix)]
#[test]
fn dev_names_an_unknown_app() {
    let d = apps_workspace(
        &[
            (
                "web",
                "serge",
                "[package.metadata.serge]\nweb = true\ndesktop = false\n[package.metadata.hyve]\ndev-port = 18999",
            ),
            (
                "api",
                "orbic",
                "[package.metadata.orbic.server]\nbin = \"api\"\n[package.metadata.hyve]\nserver-port = 13999",
            ),
        ],
        &[],
    );
    let bin = d.join("bin");
    addressed_tool(&bin, "orbic", "0.1.0", &["dev"], "");
    addressed_tool(&bin, "serge", "0.2.0", &["dev"], "");
    let (o, log) = hyve_dev(&d, &bin, &["dev", "wbe"]);
    assert_eq!(o.status.code(), Some(2), "{}", stderr(&o));
    assert!(
        stderr(&o).contains("no UI app named `wbe`") && stderr(&o).contains("did you mean `web`?"),
        "{}",
        stderr(&o)
    );
    assert!(log.is_empty(), "{log}");
    let (o, _) = hyve_dev(&d, &bin, &["dev", "api"]);
    assert_eq!(o.status.code(), Some(2), "{}", stderr(&o));
    assert!(stderr(&o).contains("servers always run"), "{}", stderr(&o));
    // An option is checked before the workspace is looked for.
    let o = hyve(&temp(&[]), &["dev", "--desktop"]);
    assert_eq!(o.status.code(), Some(2));
}

/// SIGTERM (what CI sends) stops every stage through its lifeline, writes
/// the timings, and ends as the shell reports a signal: 128 + 15.
#[cfg(unix)]
#[test]
fn dev_stops_gracefully_on_sigterm() {
    use std::time::{Duration, Instant};
    let (page, api) = (free_port(), free_port());
    let d = apps_workspace(
        &[
            (
                "web",
                "serge",
                &format!(
                    "[package.metadata.serge]\nweb = true\ndesktop = false\n[package.metadata.hyve]\ndev-port = {page}"
                ),
            ),
            (
                "api",
                "orbic",
                &format!(
                    "[package.metadata.orbic.server]\nbin = \"api\"\n[package.metadata.hyve]\nserver-port = {api}"
                ),
            ),
        ],
        &[],
    );
    let bin = d.join("bin");
    let until_eof = "cat > /dev/null\necho \"$0 stopped\" >> \"$HYVE_FAKE_LOG\"";
    addressed_tool(&bin, "orbic", "0.1.0", &["dev"], until_eof);
    addressed_tool(&bin, "serge", "0.2.0", &["dev"], until_eof);
    let log = d.join("stages.log");
    let child = Command::new(env!("CARGO_BIN_EXE_hyve"))
        .args(["dev", "--no-install", "--timings"])
        .current_dir(&d)
        .env(
            "PATH",
            format!(
                "{}:{}",
                bin.display(),
                std::env::var("PATH").unwrap_or_default()
            ),
        )
        .env("HYVE_FAKE_LOG", &log)
        .env("CARGO_TARGET_DIR", d.join("target"))
        .env("CARGO_NET_OFFLINE", "true")
        .env_remove("APP_ADDR")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let started = Instant::now();
    while std::fs::read_to_string(&log)
        .unwrap_or_default()
        .lines()
        .count()
        < 2
    {
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "the stages did not start"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    let killed = Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(killed.success());
    let o = child.wait_with_output().unwrap();
    assert_eq!(o.status.code(), Some(143), "{}", stderr(&o));
    assert!(stderr(&o).contains("hyve: stopped after"), "{}", stderr(&o));
    let said = std::fs::read_to_string(&log).unwrap();
    assert!(
        said.contains("hyve-orbic stopped") && said.contains("hyve-serge stopped"),
        "each stage saw its lifeline close: {said}"
    );
    let timings = std::fs::read_to_string(d.join("target/hyve/dev-timings.json")).unwrap();
    assert!(timings.contains("\"ready_ms\": null"), "{timings}");
}
