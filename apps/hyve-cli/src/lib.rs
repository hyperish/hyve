//! The implementation of the `hyve` command — the Hyperish workflow on top
//! of Cargo (`docs/01-dx-and-dsl.md` §2).
//!
//! Install the command with `cargo install hyve`: the `hyve` package has the
//! executable and calls [`run`]. This crate is the library behind it, so the
//! command's dependencies stay out of builds that use `hyve` as a library.
//!
//! Runs `test`, `lint` and `build` on the enclosing Cargo workspace, runs
//! the frameworks' stages (`hyve-orbic`, `hyve-serge`) for `codegen`,
//! `build`, `lint` and `dev`, and creates projects with `new` and `init`.
//!
//! Exit codes: `0` success, [`EXIT_FAILED`] the work failed (or the exit code
//! of the `cargo` command it ran), [`EXIT_USAGE`] unknown command, option or
//! template. `hyve dev` stopped by signal n exits `128+n`, as the shell says
//! of a process the signal ended (Ctrl-C `130`).

mod add;
mod android;
mod brand;
mod dev;
mod help;
mod init;
mod ios;
mod lint;
mod manifest;
mod page_size;
mod prebuilt;
mod screen;
mod stage_report;
mod templates;
mod term;
mod theme;
mod update;
mod workspace;

use std::ffi::OsString;
use std::process::{Command, ExitCode};
use std::sync::OnceLock;
use std::time::Instant;

use hyve_diagnostics::suggest;

use workspace::Workspace;

/// The work failed: no workspace, or a failed `cargo` run without its own code.
const EXIT_FAILED: u8 = 1;
/// Unknown command, option or template name.
const EXIT_USAGE: u8 = 2;

const COMMANDS: [&str; 10] = [
    "new", "init", "add", "remove", "dev", "lint", "test", "build", "codegen", "update",
];

/// The command a name stands for: `hyve create` is `hyve new` under the
/// name vite's users type. It is in no list, and help and suggestions name
/// `new`.
fn alias(name: &str) -> &str {
    match name {
        "create" => "new",
        other => other,
    }
}

/// Why a command did not succeed.
enum Fail {
    Usage(String, Option<String>),
    Failed(String, Option<String>),
    /// A `cargo` run failed; it already printed why.
    Child(Option<i32>),
    /// A question was cancelled (Esc, Ctrl-C); the question already said
    /// that nothing was written.
    Cancelled,
}

impl Fail {
    fn report(self) -> ExitCode {
        let (code, message, help) = match self {
            Fail::Usage(m, h) => (
                EXIT_USAGE,
                m,
                h.or_else(|| Some("run `hyve --help` for usage".into())),
            ),
            Fail::Failed(m, h) => (EXIT_FAILED, m, h),
            Fail::Cancelled => return ExitCode::from(EXIT_FAILED),
            Fail::Child(code) => {
                return ExitCode::from(
                    code.and_then(|c| u8::try_from(c).ok())
                        .filter(|&c| c != 0)
                        .unwrap_or(EXIT_FAILED),
                );
            }
        };
        term::error(&message, help.as_deref());
        ExitCode::from(code)
    }
}

/// When `hyve` started: `hyve dev`'s "ready in" counts from it, as vite's
/// does from its process entry.
static STARTED: OnceLock<Instant> = OnceLock::new();

/// Runs the `hyve` command on the process's arguments and returns its exit
/// code.
pub fn run() -> ExitCode {
    STARTED.get_or_init(Instant::now);
    term::setup();
    let args: Vec<String> = match std::env::args_os()
        .skip(1)
        .map(OsString::into_string)
        .collect()
    {
        Ok(args) => args,
        Err(_) => return Fail::Usage("arguments must be valid UTF-8".into(), None).report(),
    };
    match command(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(f) => f.report(),
    }
}

fn command(args: &[String]) -> Result<(), Fail> {
    // Bare `hyve` shows what there is to type.
    let Some((command, rest)) = args.split_first() else {
        help::overview();
        return Ok(());
    };
    let command = alias(command);
    // `hyve <command> --help`. `update` has pages of its own.
    if let Some(page) =
        help::page(command).filter(|p| p.name != "update" && wants_help(command, rest))
    {
        help::command(page);
        return Ok(());
    }
    match command {
        "-h" | "--help" => {
            help::overview();
            Ok(())
        }
        "help" => {
            match rest.first().and_then(|name| help::page(alias(name))) {
                Some(page) if page.name != "update" => help::command(page),
                _ => help::overview(),
            }
            Ok(())
        }
        "-V" | "--version" => {
            println!("hyve {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        "test" => test(rest),
        "build" => build(rest),
        "update" => update::run(rest),
        "codegen" => codegen(rest),
        "new" => init::run("new", rest),
        "init" => init::run("init", rest),
        "add" => add::add(rest),
        "remove" => add::remove(rest),
        "dev" => dev::run(rest, *STARTED.get_or_init(Instant::now)),
        "preview" => Err(Fail::Usage(
            "`hyve preview` was renamed to `hyve dev`".into(),
            Some("use `hyve dev` with the same target options".into()),
        )),
        "lint" => lint::run(rest),
        other => {
            // A near miss of `create` is one of `new`.
            let help = suggest(other, COMMANDS.iter().copied().chain(["create"]))
                .map(|c| format!("did you mean `hyve {}`?", alias(c)));
            Err(Fail::Usage(format!("unknown command `{other}`"), help))
        }
    }
}

/// Whether `-h` or `--help` is among a command's arguments, wherever it is
/// (`hyve new my-app --help`, as `cargo new my-app --help`). Not past `--`,
/// which `hyve test` passes on to the tests, nor past `lint --expand`, which
/// passes on to `cargo expand`.
fn wants_help(command: &str, rest: &[String]) -> bool {
    rest.iter()
        .take_while(|a| *a != "--" && !(command == "lint" && *a == "--expand"))
        .any(|a| a == "-h" || a == "--help")
}

/// Options shared by `test` and `build`.
#[derive(Default)]
struct CargoOptions {
    packages: Vec<String>,
    formats: Vec<String>,
    release: bool,
    debug: bool,
    passthrough: Vec<String>,
}

fn cargo_options(command: &str, args: &[String], accepts: &[&str]) -> Result<CargoOptions, Fail> {
    let mut o = CargoOptions::default();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--" if accepts.contains(&"--") => {
                o.passthrough = it.by_ref().cloned().collect();
            }
            "-p" | "--package" => match it.next() {
                Some(p) => o.packages.push(p.clone()),
                None => return Err(Fail::Usage(format!("`{arg}` needs a package name"), None)),
            },
            "--release" if accepts.contains(&"--release") => o.release = true,
            "--debug" if accepts.contains(&"--debug") => o.debug = true,
            "--format" if accepts.contains(&"--format") => {
                let formats = it
                    .next()
                    .ok_or_else(|| Fail::Usage("`--format` needs a package format".into(), None))?;
                for format in formats.split(',') {
                    if ![
                        "app", "dmg", "wix", "nsis", "deb", "appimage", "apk", "aab", "ios-sim",
                        "ipa",
                    ]
                    .contains(&format)
                    {
                        return Err(Fail::Usage(
                            format!("unknown package format `{format}`"),
                            None,
                        ));
                    }
                    o.formats.push(format.to_owned());
                }
            }
            other => return Err(unknown_option(command, other, accepts)),
        }
    }
    Ok(o)
}

fn unknown_option(command: &str, option: &str, known: &[&str]) -> Fail {
    // The commands that make or change members take no `--package`.
    let package = !matches!(command, "new" | "init" | "add" | "remove");
    let known: Vec<&str> = known
        .iter()
        .copied()
        .chain(package.then_some("--package"))
        .filter(|k| *k != "--")
        .collect();
    let help = suggest(option, known.iter().copied())
        .map(|k| format!("did you mean `{k}`?"))
        .or_else(|| Some(format!("`hyve {command}` takes: {}", known.join(", "))));
    if option.starts_with('-') {
        Fail::Usage(
            format!("unknown option `{option}` for `hyve {command}`"),
            help,
        )
    } else {
        Fail::Usage(
            format!("unexpected argument `{option}` for `hyve {command}`"),
            help,
        )
    }
}

fn test(args: &[String]) -> Result<(), Fail> {
    let o = cargo_options("test", args, &["--release", "--"])?;
    let ws = Workspace::find()?;
    let mut cmd = ws.cargo("test");
    select(&mut cmd, &o.packages);
    for feature in ws.test_features(&o.packages)? {
        cmd.arg("--features").arg(feature);
    }
    if o.release {
        cmd.arg("--release");
    }
    if !o.passthrough.is_empty() {
        cmd.arg("--").args(&o.passthrough);
    }
    run_cargo(cmd)
}

fn build(args: &[String]) -> Result<(), Fail> {
    let mut o = cargo_options("build", args, &["--debug", "--format"])?;
    let aab = o.formats.iter().any(|format| format == "aab");
    let want_apk = o.formats.iter().any(|format| format == "apk");
    let android = aab || want_apk;
    let sim = o.formats.iter().any(|f| f == "ios-sim");
    let ipa = o.formats.iter().any(|f| f == "ipa");
    if (sim || ipa) && !cfg!(target_os = "macos") {
        return Err(Fail::Failed(
            "iOS packaging requires Xcode on macOS".into(),
            None,
        ));
    }
    o.formats
        .retain(|f| !matches!(f.as_str(), "apk" | "aab" | "ios-sim" | "ipa"));
    for format in &o.formats {
        let host = match format.as_str() {
            "app" | "dmg" => "macos",
            "wix" | "nsis" => "windows",
            "deb" | "appimage" => "linux",
            _ => unreachable!("validated format"),
        };
        if std::env::consts::OS != host {
            return Err(Fail::Failed(
                format!("the `{format}` package needs a {host} executable"),
                Some(format!("run this build on {host}")),
            ));
        }
    }
    let ws = Workspace::find()?;
    let roots = ws.selected_roots(&o.packages)?;
    ws.run_stages("codegen", &[])?;
    if android {
        for app in ws.mobile_packages("android", roots.as_deref())? {
            let library = ws
                .widget_sources(app)?
                .map(|p| p.join("android"))
                .filter(|p| p.is_dir());
            if android::compose(&ws, app, library.as_deref(), o.debug, want_apk, aab)? {
                continue;
            }
            let mut apk = ws.cargo("apk");
            apk.args(["build", "--lib", "-p", &app.name]);
            if !o.debug {
                apk.arg("--release");
            }
            run_cargo(apk)?;
            if aab {
                android::bundle(&ws, app, o.debug)?;
            }
        }
    }
    if sim || ipa {
        for app in ws.mobile_packages("ios", roots.as_deref())? {
            ios::build(&ws, app, sim, ipa, o.debug)?;
        }
    }
    if (android || sim || ipa) && o.formats.is_empty() {
        return Ok(());
    }
    let options = if o.debug { vec!["--debug"] } else { Vec::new() };
    // A release page is built small; the server and the apps are not
    // touched (`page_size`).
    let mut env: Vec<(&str, String)> = if o.debug {
        Vec::new()
    } else {
        page_size::flags(ws.root(), &|name| std::env::var(name).ok())
            .map(|flags| (page_size::VAR, flags))
            .into_iter()
            .collect()
    };
    // What the stages made that comes next for the user (a static site to
    // deploy) is shown last, after Cargo's output (`stage_report`).
    let report = tempfile::NamedTempFile::new()
        .map_err(|e| Fail::Failed(format!("could not make a temporary file: {e}"), None))?;
    env.push((stage_report::VAR, report.path().display().to_string()));
    if let Some(roots) = &roots {
        for name in roots
            .lines()
            .filter_map(|line| line.split_whitespace().next())
        {
            let mut args = options.clone();
            args.extend(["-p", name]);
            ws.run_stages_with("build", &args, &env)?;
        }
    } else {
        ws.run_stages_with("build", &options, &env)?;
    }
    let mut cmd = ws.cargo("build");
    select(&mut cmd, &o.packages);
    if !o.debug {
        cmd.arg("--release");
    }
    run_cargo(cmd)?;
    ws.build_servers(roots.as_deref(), o.debug)?;
    if !o.formats.is_empty() {
        let mut packager = ws.cargo("packager");
        let tool = ws.cargo("packager").arg("--version").output();
        if !tool.is_ok_and(|out| out.status.success()) {
            return Err(Fail::Failed(
                "desktop packaging requires `cargo-packager`".into(),
                Some("install it: `cargo install cargo-packager --version 0.11.8 --locked`".into()),
            ));
        }
        packager.arg("--formats").arg(o.formats.join(","));
        if !o.debug {
            packager.arg("--release");
        }
        if !o.packages.is_empty() {
            packager.arg("--packages").arg(o.packages.join(","));
        }
        run_cargo(packager)?;
    }
    let reported = std::fs::read_to_string(report.path()).unwrap_or_default();
    let here = std::env::current_dir().ok();
    for line in stage_report::lines(&reported, here.as_deref()) {
        eprintln!("{line}");
    }
    Ok(())
}

fn codegen(args: &[String]) -> Result<(), Fail> {
    for a in args {
        if a != "--check" {
            return Err(unknown_option("codegen", a, &["--check"]));
        }
    }
    let ws = Workspace::find()?;
    if !ws.uses_frameworks() {
        eprintln!("hyve: no code generation stages in this workspace (no framework dependency)");
        return Ok(());
    }
    let check = args.iter().any(|a| a == "--check");
    ws.run_stages("codegen", if check { &["--check"] } else { &[] })
        .map(|_| ())
}

/// `hyve dev`, started by another command (`new`'s "Start hyve dev now?",
/// after it changed into the new project). Its "ready in" counts from this
/// call, so the time spent answering questions is not in it.
pub(crate) fn dev(args: &[String]) -> Result<(), Fail> {
    dev::run(args, Instant::now())
}

fn select(cmd: &mut Command, packages: &[String]) {
    if packages.is_empty() {
        cmd.arg("--workspace");
    } else {
        for p in packages {
            cmd.arg("--package").arg(p);
        }
    }
}

fn run_cargo(mut cmd: Command) -> Result<(), Fail> {
    match cmd.status() {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(Fail::Child(status.code())),
        Err(e) => Err(Fail::Failed(
            format!("could not run cargo: {e}"),
            Some("install Rust with rustup: https://rustup.rs".into()),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn help_is_asked_for_anywhere_before_what_is_passed_on() {
        for (command, rest) in [
            ("init", &["--help"][..]),
            ("new", &["my-app", "--help"]),
            ("add", &["ui", "admin", "-h"]),
            ("dev", &["web", "--help"]),
            ("lint", &["--help"]),
        ] {
            assert!(wants_help(command, &args(rest)), "{command} {rest:?}");
        }
        for (command, rest) in [
            ("new", &["my-app"][..]),
            ("test", &["--", "--help"]),
            ("lint", &["--expand", "--help"]),
        ] {
            assert!(!wants_help(command, &args(rest)), "{command} {rest:?}");
        }
    }
}
