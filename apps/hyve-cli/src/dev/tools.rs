//! What `hyve dev` needs before a stage can start (design §G1–G3): the
//! lockfile, the framework tools (looked up side by side, installed side by
//! side when missing), and the WebAssembly target for a page.
//!
//! Each install builds in a folder of its own, so two installs never wait
//! for one build directory, and each can be stopped: a signal or a failed
//! install ends them all.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::dev::Signals;
use crate::dev::board::Mark;
use crate::screen::{Screen, Source};
use crate::workspace::{self, Found, Tool, Workspace};
use crate::{Fail, prebuilt};

/// Waits for `child`, checking `signals` and `stop` every 50 ms: a signal,
/// or `stop` saying so, kills it. `None` when it was killed, or when it
/// ended with a signal for `hyve` (Ctrl-C reaches the whole group, cargo
/// included): then it was stopped, and did not fail.
fn wait(
    child: &mut Child,
    signals: Option<&Signals>,
    stop: &mut dyn FnMut() -> bool,
) -> Option<std::process::ExitStatus> {
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return (!signals.is_some_and(Signals::pending)).then_some(status),
            Ok(None) => {}
            Err(_) => return None,
        }
        if signals.is_some_and(Signals::pending) || stop() {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Writes `Cargo.lock` when there is none (`hyve init` writes none), on the
/// screen: it resolves every dependency, which takes seconds the first time.
/// Without a screen it says nothing, as before. A signal, or `stop` saying
/// so (checked every 50 ms), stops it; the caller tells which.
pub(crate) fn lockfile(
    ws: &Workspace,
    screen: &Screen,
    signals: &Signals,
    stop: &mut dyn FnMut() -> bool,
) -> Result<Option<Duration>, Fail> {
    if ws.root().join("Cargo.lock").exists() {
        return Ok(None);
    }
    let started = Instant::now();
    let mut cmd = ws.cargo("generate-lockfile");
    cmd.stdin(Stdio::null());
    if screen.tty() {
        screen.pipe(&mut cmd);
    } else {
        cmd.stdout(Stdio::null()).stderr(Stdio::piped());
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| Fail::Failed(format!("could not run cargo: {e}"), None))?;
    let job = Source::Job("Cargo.lock".into());
    let mut said = String::new();
    if screen.tty() {
        screen.attach(&job, &mut child);
    } else if let Some(mut err) = child.stderr.take() {
        // Read on the side so that a long resolve cannot fill the pipe.
        let reader = std::thread::spawn(move || {
            let mut text = String::new();
            let _ = std::io::Read::read_to_string(&mut err, &mut text);
            text
        });
        let status = wait(&mut child, Some(signals), stop);
        said = reader.join().unwrap_or_default();
        return finish_lock(ws, screen, status, &said, started);
    }
    let status = wait(&mut child, Some(signals), stop);
    finish_lock(ws, screen, status, &said, started)
}

fn finish_lock(
    ws: &Workspace,
    screen: &Screen,
    status: Option<std::process::ExitStatus>,
    said: &str,
    started: Instant,
) -> Result<Option<Duration>, Fail> {
    match status {
        // Stopped: the caller stops.
        None => Ok(Some(started.elapsed())),
        Some(status) if status.success() => {
            let elapsed = started.elapsed();
            let packages = std::fs::read_to_string(ws.root().join("Cargo.lock"))
                .map(|t| t.matches("[[package]]").count())
                .unwrap_or(0);
            screen.done(
                "Cargo.lock",
                &format!("Cargo.lock written · {packages} packages"),
                elapsed,
            );
            Ok(Some(elapsed))
        }
        // Killed by a signal that was not `hyve`'s.
        Some(status) if status.code().is_none() => Err(Fail::Failed(
            format!("`cargo generate-lockfile` was stopped ({status})"),
            None,
        )),
        Some(_) => {
            let why = said
                .lines()
                .find(|l| l.starts_with("error"))
                .map(|l| l.trim_start_matches("error: ").to_owned());
            Err(Fail::Failed(
                format!(
                    "Cargo could not resolve the workspace's dependencies{}",
                    why.map(|w| format!(": {w}")).unwrap_or_default()
                ),
                Some("`cargo generate-lockfile` shows why".into()),
            ))
        }
    }
}

/// A framework's tool: there, or being installed.
pub(crate) enum Slot {
    Ready { tool: Tool, stages: Vec<String> },
    Installing(Job),
}

/// What a finished job gives: an installed tool and its stages, or
/// nothing (the target was added, or the job was stopped).
type Installed = Result<Option<(Tool, Vec<String>)>, Fail>;

/// A background job: an install, or adding the WebAssembly target.
pub(crate) struct Job {
    pub(crate) name: String,
    handle: Option<JoinHandle<Installed>>,
    cancel: Arc<AtomicBool>,
}

impl Job {
    /// Its result, once it is done.
    pub(crate) fn poll(&mut self) -> Option<Installed> {
        if self.handle.as_ref().is_some_and(JoinHandle::is_finished) {
            let handle = self.handle.take()?;
            return Some(handle.join().unwrap_or_else(|_| {
                Err(Fail::Failed(
                    format!("{} stopped unexpectedly", self.name),
                    None,
                ))
            }));
        }
        None
    }

    /// Stops it and waits for it.
    pub(crate) fn cancel(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// Looks every framework's tool up at once (each `stages` runs `cargo
/// metadata`), orbic and serge in that order. With `install`, a missing
/// one starts installing; without, it is an error that says how.
pub(crate) fn find(
    ws: &Workspace,
    install: bool,
    screen: &Screen,
) -> Result<Vec<(&'static str, Slot)>, Fail> {
    let frameworks = ws.frameworks().to_vec();
    if frameworks.is_empty() {
        return Ok(Vec::new());
    }
    let locked = ws.locked_versions()?;
    let found: Vec<Result<Found, Fail>> = std::thread::scope(|scope| {
        let handles: Vec<_> = frameworks
            .iter()
            .map(|f| {
                let locked = &locked;
                scope.spawn(move || ws.find_tool(f, locked, install))
            })
            .collect();
        handles
            .into_iter()
            .map(|h| {
                h.join()
                    .unwrap_or_else(|_| Err(Fail::Failed("a tool lookup failed".into(), None)))
            })
            .collect()
    });
    let mut slots = Vec::new();
    for (framework, found) in frameworks.into_iter().zip(found) {
        let slot = match found? {
            Found::Ready { tool, stages } => Slot::Ready { tool, stages },
            Found::Install {
                framework: name,
                exe,
                root,
                program,
                version,
                on_path,
            } => {
                if let Some(other) = on_path {
                    screen.say(
                        Mark::Info,
                        &format!(
                            "`{exe}` on PATH is {name} {other}, and this workspace uses {name} {version}"
                        ),
                    );
                }
                Slot::Installing(install_job(ws, screen, name, root, program, version))
            }
        };
        slots.push((framework, slot));
    }
    Ok(slots)
}

/// Installs `<framework>-cli` at exactly `version` into `root`, in the
/// background. Only `hyve dev` does this, and not with `--no-install`.
/// When its publisher releases an archive for this machine that `hyve` can
/// check (a `SHA256SUMS` signed with the hyperish release key, from 0.1.4
/// on: [`prebuilt`], decision record #7) it is downloaded first; otherwise,
/// or when that fails, it is compiled from crates.io.
fn install_job(
    ws: &Workspace,
    screen: &Screen,
    framework: &'static str,
    root: PathBuf,
    program: PathBuf,
    version: String,
) -> Job {
    let package = format!("{framework}-cli");
    let download = prebuilt::archive(&package, &version)
        .map(|archive| (prebuilt::Fetcher::default(), archive));
    let mut compile = cargo_install(&package, &version, &root);
    screen.pipe(&mut compile);
    start_install(
        ws.root(),
        Tell::of(screen),
        Install {
            framework,
            package,
            version,
            root,
            program,
            download,
            compile,
        },
    )
}

/// `cargo install <package> --version =<version> --locked --root <root>`,
/// run beside `root` in a build folder of its own.
fn cargo_install(package: &str, version: &str, root: &Path) -> Command {
    let mut cmd = Command::new(workspace::cargo());
    cmd.args(["install", package, "--version"])
        .arg(format!("={version}"))
        .args(["--locked", "--root"])
        .arg(root)
        .env("PATH", workspace::path_with(&root.join("bin")))
        // Its own build folder: two installs never wait for each other's.
        .env(
            "CARGO_TARGET_DIR",
            root.parent()
                .unwrap_or(root)
                .join(".build")
                .join(format!("{package}-{version}")),
        )
        .stdin(Stdio::null());
    // Outside the workspace, so that its Cargo configuration and toolchain
    // file do not shape a tool that other workspaces share.
    if let Some(parent) = root.parent() {
        cmd.current_dir(parent);
    }
    cmd
}

/// A framework's tool to install, and the two ways to.
struct Install {
    framework: &'static str,
    /// `<framework>-cli`.
    package: String,
    version: String,
    /// Where it goes: `<root>/bin/hyve-<framework>`.
    root: PathBuf,
    program: PathBuf,
    /// The archive to download first, and what downloads it.
    download: Option<(prebuilt::Fetcher, prebuilt::Archive)>,
    /// `cargo install`, for when there is no archive or it fails.
    compile: Command,
}

/// A line of `hyve`'s own ([`Screen::say_sender`]).
type Say = Box<dyn Fn(Mark, &str) + Send>;
/// A job's status row ([`Screen::row_sender`]).
type Row = Box<dyn Fn(&str, Option<&str>) + Send>;
/// A job is done ([`Screen::done_sender`]).
type Done = Box<dyn Fn(&str, &str, Duration) + Send>;
/// What a child prints ([`Screen::attach_sender`]).
type Attach = Box<dyn Fn(&Source, &mut Child) + Send>;

/// What a job's thread tells the screen: closures, so that a test can
/// listen instead.
struct Tell {
    tty: bool,
    say: Say,
    row: Row,
    done: Done,
    attach: Attach,
}

impl Tell {
    fn of(screen: &Screen) -> Tell {
        Tell {
            tty: screen.tty(),
            say: Box::new(screen.say_sender()),
            row: Box::new(screen.row_sender()),
            done: Box::new(screen.done_sender()),
            attach: Box::new(screen.attach_sender()),
        }
    }

    /// The line before an install: what goes where.
    fn installing(&self, package: &str, version: &str, root: &Path) {
        if self.tty {
            (self.say)(
                Mark::Info,
                &format!(
                    "installing {package} {version} once, into {}",
                    shorten(root)
                ),
            );
        } else {
            (self.say)(
                Mark::Info,
                &format!(
                    "installing {package} {version} into {} (only hyve uses it; `hyve dev --no-install` does not install)",
                    root.display()
                ),
            );
        }
    }

    /// The line before a download: what, built for what, goes where.
    fn downloading(&self, name: &str, target: &str, root: &Path) {
        if self.tty {
            (self.say)(
                Mark::Info,
                &format!("downloading {name} ({target}) once, into {}", shorten(root)),
            );
        } else {
            (self.say)(
                Mark::Info,
                &format!(
                    "downloading {name} built for {target} into {} (only hyve uses it; `hyve dev --no-install` does not install)",
                    root.display()
                ),
            );
        }
    }
}

/// Starts `install`: the download when there is an archive, then, when
/// there is none or it fails (another checksum, a program that does not
/// run or is another version), `cargo install` as before, after one
/// warning. Both run in the job's thread, beside the other installs, and
/// stop when the job is cancelled.
fn start_install(ws_root: &Path, tell: Tell, install: Install) -> Job {
    let Install {
        framework,
        package,
        version,
        root,
        program,
        download,
        mut compile,
    } = install;
    let name = format!("{package} {version}");
    match &download {
        Some((_, archive)) => tell.downloading(&name, archive.target, &root),
        None => tell.installing(&package, &version, &root),
    }
    let failed = {
        let (package, version) = (package.clone(), version.clone());
        move |why: String| {
            Fail::Failed(
                format!("could not install `{package}` {version}: {why}"),
                Some("`hyve dev --no-install` does not install anything".into()),
            )
        }
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let stop = Arc::clone(&cancel);
    let ws_root = ws_root.to_path_buf();
    let job_name = name.clone();
    let handle = std::thread::spawn(move || {
        let started = Instant::now();
        let stopped = || stop.load(Ordering::SeqCst);
        let tool = |stages: Vec<String>| {
            Some((
                Tool {
                    name: format!("hyve-{framework}"),
                    program: program.clone(),
                },
                stages,
            ))
        };
        if let Some((fetcher, archive)) = download {
            (tell.row)(&job_name, Some("downloading"));
            let why = match fetcher.install_until(&archive, &root, &stopped) {
                Err(why) => why,
                Ok(()) => match workspace::listing_alone(&ws_root, &program) {
                    workspace::Listing::Stages {
                        version: got,
                        stages,
                    } if got == version => {
                        if !tell.tty {
                            // A done row is not written without a terminal;
                            // this line is what a log reads.
                            (tell.say)(
                                Mark::Info,
                                &format!(
                                    "{job_name} downloaded in {:.1}s; {}",
                                    started.elapsed().as_secs_f64(),
                                    archive.checked()
                                ),
                            );
                        }
                        (tell.done)(
                            &job_name,
                            &format!("{job_name} downloaded · {}", archive.checked()),
                            started.elapsed(),
                        );
                        return Ok(tool(stages));
                    }
                    found => {
                        // Out again, or `cargo install` refuses to replace
                        // programs it did not install.
                        archive.remove_from(&root);
                        format!(
                            "the downloaded `hyve-{framework}` {}",
                            found.problem(framework, &version)
                        )
                    }
                },
            };
            (tell.row)(&job_name, None);
            // `hyve` is stopping: no failure to report.
            if stopped() {
                return Ok(None);
            }
            (tell.say)(
                Mark::Warn,
                &format!("could not download {job_name}: {why}; compiling it instead"),
            );
            tell.installing(&package, &version, &root);
        }
        let parent = root
            .parent()
            .ok_or_else(|| failed(format!("{} has no parent", root.display())))?;
        std::fs::create_dir_all(parent)
            .map_err(|e| failed(format!("{}: {e}", parent.display())))?;
        let mut child = compile
            .spawn()
            .map_err(|e| failed(format!("could not run cargo: {e}")))?;
        (tell.attach)(&Source::Job(job_name.clone()), &mut child);
        let Some(status) = wait(&mut child, None, &mut || stopped()) else {
            return Ok(None);
        };
        if !status.success() {
            return Err(failed("`cargo install` failed; its output is above".into()));
        }
        let _ = std::fs::remove_dir_all(parent.join(".build").join(format!("{package}-{version}")));
        let found = workspace::listing(&ws_root, &program);
        match &found {
            workspace::Listing::Stages {
                version: got,
                stages,
            } if *got == version => {
                (tell.done)(
                    &job_name,
                    &format!("{job_name} installed"),
                    started.elapsed(),
                );
                Ok(tool(stages.clone()))
            }
            _ => Err(Fail::Failed(
                format!(
                    "`{package}` {version} was installed into {}, but `hyve-{framework}` there {}",
                    root.display(),
                    found.problem(framework, &version)
                ),
                None,
            )),
        }
    });
    Job {
        name,
        handle: Some(handle),
        cancel,
    }
}

/// Adds `wasm32-unknown-unknown` to the workspace's toolchain when it is
/// missing (what serge would do before its first page build), next to the
/// installs. Without rustup, or when it cannot tell, it leaves it to serge.
pub(crate) fn wasm_target(ws: &Workspace, screen: &Screen) -> Option<Job> {
    const TARGET: &str = "wasm32-unknown-unknown";
    let out = Command::new("rustc")
        .args(["--print", "target-libdir", "--target", TARGET])
        .current_dir(ws.root())
        .stdin(Stdio::null())
        .output()
        .ok()?;
    let libdir = String::from_utf8_lossy(&out.stdout);
    if !out.status.success() || libdir.trim().is_empty() || Path::new(libdir.trim()).is_dir() {
        return None;
    }
    let name = "wasm32 target".to_owned();
    screen.say(
        Mark::Info,
        &format!("adding the Rust target {TARGET} (rustup target add {TARGET})"),
    );
    let mut cmd = Command::new("rustup");
    cmd.args(["target", "add", TARGET])
        .current_dir(ws.root())
        .stdin(Stdio::null());
    screen.pipe(&mut cmd);
    let mut child = cmd.spawn().ok()?;
    screen.attach(&Source::Job(name.clone()), &mut child);
    let cancel = Arc::new(AtomicBool::new(false));
    let stop = Arc::clone(&cancel);
    let done = screen.done_sender();
    let job_name = name.clone();
    let handle = std::thread::spawn(move || {
        let started = Instant::now();
        if wait(&mut child, None, &mut || stop.load(Ordering::SeqCst)).is_some_and(|s| s.success())
        {
            done(&job_name, &format!("{TARGET} added"), started.elapsed());
        }
        // A target that could not be added is serge's to report.
        Ok(None)
    });
    Some(Job {
        name,
        handle: Some(handle),
        cancel,
    })
}

/// Downloads the `wasm-bindgen` that `hyve-serge` looks for in the folder
/// `hyve` keeps for itself, next to the installs, when `hyve` carries the
/// SHA-256 of an archive for this machine ([`prebuilt`]). `hyve-serge`
/// would otherwise compile it after the page's first build, in front of the
/// page. Only for a page (the caller checks), and only when the first
/// `wasm-bindgen` of `Cargo.lock` (the one `hyve-serge` reads) comes from
/// crates.io and neither `PATH` nor the folder has that version. When it
/// cannot be downloaded, nothing changes: `hyve-serge` installs it as
/// before. `hyve` never compiles it (`docs/01-dx-and-dsl.md` §2,
/// `wasm-bindgen`을 먼저).
pub(crate) fn wasm_bindgen(ws: &Workspace, screen: &Screen) -> Option<Job> {
    const PACKAGE: &str = "wasm-bindgen-cli";
    let locked = ws.locked_versions().ok()?;
    let wanted = locked.iter().find(|l| l.name == "wasm-bindgen")?;
    if !wanted.from_crates_io {
        return None;
    }
    let version = wanted.version.clone();
    let root = workspace::tools_dir()?.join(format!("{PACKAGE}-{version}"));
    let program = root
        .join("bin")
        .join(format!("wasm-bindgen{}", std::env::consts::EXE_SUFFIX));
    if runs_as(Path::new("wasm-bindgen"), &version) || runs_as(&program, &version) {
        return None;
    }
    let archive = prebuilt::archive(PACKAGE, &version)?;
    let name = format!("{PACKAGE} {version}");
    if screen.tty() {
        screen.say(
            Mark::Info,
            &format!(
                "downloading {name} ({}) once, into {}",
                archive.target,
                shorten(&root)
            ),
        );
    } else {
        screen.say(
            Mark::Info,
            &format!(
                "downloading {name} built for {} into {} (only hyve uses it; `hyve dev --no-install` does not install)",
                archive.target,
                root.display()
            ),
        );
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let stop = Arc::clone(&cancel);
    let tty = screen.tty();
    let done = screen.done_sender();
    let say = screen.say_sender();
    let row = screen.row_sender();
    let job_name = name.clone();
    let handle = std::thread::spawn(move || {
        let started = Instant::now();
        let stopped = || stop.load(Ordering::SeqCst);
        row(&job_name, Some("downloading"));
        let fetched = prebuilt::Fetcher::default().install_until(&archive, &root, &stopped);
        if fetched.is_ok() && runs_as(&program, &version) {
            if !tty {
                // A done row is not written without a terminal; this line is
                // what a log (and CI's first run) reads.
                say(
                    Mark::Info,
                    &format!(
                        "{job_name} downloaded in {:.1}s; {}",
                        started.elapsed().as_secs_f64(),
                        archive.checked()
                    ),
                );
            }
            done(
                &job_name,
                &format!("{job_name} downloaded · {}", archive.checked()),
                started.elapsed(),
            );
            return Ok(None);
        }
        row(&job_name, None);
        // `hyve` is stopping: neither a failure to report nor a reason to
        // take back what was fetched.
        if stopped() {
            return Ok(None);
        }
        let why = match fetched {
            Ok(()) => {
                archive.remove_from(&root);
                "the downloaded program does not run here".to_owned()
            }
            Err(why) => why,
        };
        say(
            Mark::Warn,
            &format!("could not download {job_name}: {why}; hyve-serge will compile it"),
        );
        Ok(None)
    });
    Some(Job {
        name,
        handle: Some(handle),
        cancel,
    })
}

/// Whether `program --version` has `version` as a word, as `hyve-serge`
/// tests its `wasm-bindgen`.
fn runs_as(program: &Path, version: &str) -> bool {
    prebuilt::own_group(&mut Command::new(program))
        .arg("--version")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .is_ok_and(|out| {
            String::from_utf8_lossy(&out.stdout)
                .split_whitespace()
                .any(|word| word == version)
        })
}

/// `~/.cargo/hyve-tools/…` for a path under the home folder.
fn shorten(path: &Path) -> String {
    let shown = path.display().to_string();
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    match std::env::var(var) {
        Ok(home) if home.len() > 1 && shown.starts_with(&home) => {
            format!("~{}", &shown[home.len()..])
        }
        _ => shown,
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use super::*;

    fn signals(last: usize) -> Signals {
        Signals {
            last: Arc::new(AtomicUsize::new(last)),
            resumed: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Ctrl-C reaches cargo too, which may be gone before `hyve` looks: an
    /// exit with a signal pending is a stop, not a failure of cargo's.
    #[test]
    fn an_exit_that_comes_with_a_signal_is_a_stop() {
        let run = |last| {
            let mut child = Command::new("sh")
                .args(["-c", "exit 3"])
                .spawn()
                .unwrap_or_else(|e| panic!("sh: {e}"));
            // It ends before the first look, as cargo does on Ctrl-C.
            std::thread::sleep(Duration::from_millis(200));
            wait(&mut child, Some(&signals(last)), &mut || false)
        };
        assert_eq!(run(0).and_then(|s| s.code()), Some(3));
        assert_eq!(run(2), None);
        let mut child = Command::new("sleep")
            .arg("5")
            .spawn()
            .unwrap_or_else(|e| panic!("sleep: {e}"));
        let started = Instant::now();
        assert_eq!(wait(&mut child, None, &mut || true), None, "stopped");
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    use std::sync::Mutex;

    use crate::prebuilt::tests::unix::{served_late, served_with, temp};

    /// A [`Tell`] that keeps what it is told: `<mark> <text>` and
    /// `done <text>`; on a terminal when `tty`.
    fn listening(tty: bool) -> (Tell, Arc<Mutex<Vec<String>>>) {
        let heard = Arc::new(Mutex::new(Vec::new()));
        let (said, done) = (Arc::clone(&heard), Arc::clone(&heard));
        let tell = Tell {
            tty,
            say: Box::new(move |mark, text| said.lock().unwrap().push(format!("{mark:?} {text}"))),
            row: Box::new(|_, _| {}),
            done: Box::new(move |_, text, _| done.lock().unwrap().push(format!("done {text}"))),
            attach: Box::new(|_, _| {}),
        };
        (tell, heard)
    }

    /// A stand-in for `cargo install`: it fails when a downloaded program
    /// was left in `bin/` (cargo refuses to replace it), and otherwise
    /// writes a `hyve-orbic` 1.0 and the file `compiled`.
    fn compiler(dir: &Path, root: &Path) -> Command {
        let bin = root.join("bin");
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg(format!(
            "[ ! -e '{bin}/hyve-orbic' ] || exit 9\n\
             mkdir -p '{bin}'\n\
             printf '#!/bin/sh\\necho 1.0\\necho dev\\n' > '{bin}/hyve-orbic'\n\
             chmod +x '{bin}/hyve-orbic'\n\
             touch '{compiled}'\n",
            bin = bin.display(),
            compiled = dir.join("compiled").display()
        ));
        cmd
    }

    /// Starts installing `hyve-orbic` 1.0 into `dir/hyve-tools` from what
    /// `fetcher` serves, telling a listener (on a terminal when `tty`).
    fn start(
        dir: &Path,
        (fetcher, archive): (prebuilt::Fetcher, prebuilt::Archive),
        tty: bool,
    ) -> (Job, Arc<Mutex<Vec<String>>>) {
        let root = dir.join("hyve-tools/orbic-cli-1.0");
        let (tell, heard) = listening(tty);
        let job = start_install(
            dir,
            tell,
            Install {
                framework: "orbic",
                package: "orbic-cli".into(),
                version: "1.0".into(),
                program: root.join("bin/hyve-orbic"),
                download: Some((fetcher, archive)),
                compile: compiler(dir, &root),
                root,
            },
        );
        (job, heard)
    }

    /// Installs `hyve-orbic` 1.0 into `dir` from the archive `served_with`
    /// makes of `body` (spoiled when `spoil`), and waits for the job.
    fn install(dir: &Path, body: &str, spoil: bool, tty: bool) -> (Installed, Vec<String>) {
        let body = body.to_owned();
        let fetched = served_with(dir, &["hyve-orbic"], &|_| body.clone());
        if spoil {
            // The publisher's file is not the one `hyve` has the SHA-256 of.
            std::fs::write(dir.join("tool.tar.gz"), "another archive").unwrap();
        }
        let (mut job, heard) = start(dir, fetched, tty);
        let started = Instant::now();
        let result = loop {
            if let Some(result) = job.poll() {
                break result;
            }
            assert!(started.elapsed() < Duration::from_secs(30), "the job ends");
            std::thread::sleep(Duration::from_millis(20));
        };
        let heard = heard.lock().unwrap().clone();
        (result, heard)
    }

    fn ready(result: Installed) -> (Tool, Vec<String>) {
        match result {
            Ok(Some(ready)) => ready,
            Ok(None) => panic!("stopped"),
            Err(Fail::Failed(why, _)) => panic!("{why}"),
            Err(_) => panic!("failed"),
        }
    }

    /// A tool whose archive `hyve` can check is downloaded, asked for its
    /// stages, and ready: nothing is compiled.
    #[test]
    fn a_downloaded_tool_is_ready_without_compiling() {
        let dir = temp();
        let (result, heard) = install(&dir, "echo 1.0\necho dev\n", false, true);
        let (tool, stages) = ready(result);
        assert_eq!(tool.name, "hyve-orbic");
        assert_eq!(
            tool.program,
            dir.join("hyve-tools/orbic-cli-1.0/bin/hyve-orbic")
        );
        assert_eq!(stages, ["dev"]);
        assert!(!dir.join("compiled").exists(), "not compiled");
        assert_eq!(
            heard,
            [
                format!(
                    "Info downloading orbic-cli 1.0 (here) once, into {}",
                    shorten(&dir.join("hyve-tools/orbic-cli-1.0"))
                ),
                "done orbic-cli 1.0 downloaded · SHA-256 matched".to_owned(),
            ]
        );
    }

    /// Without a terminal no done row is drawn, so a line says what was
    /// downloaded and how long it took: what a log (and CI's first run)
    /// reads.
    #[test]
    fn a_downloaded_tool_is_said_without_a_terminal() {
        let dir = temp();
        let (result, heard) = install(&dir, "echo 1.0\necho dev\n", false, false);
        let (_, stages) = ready(result);
        assert_eq!(stages, ["dev"]);
        assert!(!dir.join("compiled").exists(), "not compiled");
        let [downloading, downloaded, done] = heard.as_slice() else {
            panic!("{heard:?}");
        };
        assert_eq!(
            *downloading,
            format!(
                "Info downloading orbic-cli 1.0 built for here into {} (only hyve uses it; `hyve dev --no-install` does not install)",
                dir.join("hyve-tools/orbic-cli-1.0").display()
            )
        );
        let secs = downloaded
            .strip_prefix("Info orbic-cli 1.0 downloaded in ")
            .and_then(|l| l.strip_suffix("s; SHA-256 matched"));
        assert!(
            secs.is_some_and(|s| s.parse::<f64>().is_ok()
                && s.split_once('.')
                    .is_some_and(|(_, tenths)| tenths.len() == 1)),
            "{heard:?}"
        );
        assert_eq!(done, "done orbic-cli 1.0 downloaded · SHA-256 matched");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `q` or Ctrl-C during a download stops it at once: no tool, no
    /// warning, and nothing compiled in its place.
    #[test]
    fn a_stopped_download_neither_warns_nor_compiles() {
        let dir = temp();
        let fetched = served_late(
            &dir,
            &["hyve-orbic"],
            &|_| "echo 1.0\necho dev\n".to_owned(),
            5,
        );
        let (mut job, heard) = start(&dir, fetched, true);
        std::thread::sleep(Duration::from_millis(100));
        assert!(job.poll().is_none(), "still downloading");
        // What `Job::cancel` does, without its wait, which drops the result.
        job.cancel.store(true, Ordering::SeqCst);
        let stopping = Instant::now();
        let result = loop {
            if let Some(result) = job.poll() {
                break result;
            }
            assert!(stopping.elapsed() < Duration::from_secs(5), "the job ends");
            std::thread::sleep(Duration::from_millis(10));
        };
        let took = stopping.elapsed();
        match result {
            Ok(None) => {}
            Ok(Some((tool, _))) => panic!("{} is ready", tool.name),
            Err(Fail::Failed(why, _)) => panic!("{why}"),
            Err(_) => panic!("failed"),
        }
        assert!(took < Duration::from_secs(1), "stopped in {took:?}");
        let heard = heard.lock().unwrap().clone();
        assert_eq!(
            heard,
            [format!(
                "Info downloading orbic-cli 1.0 (here) once, into {}",
                shorten(&dir.join("hyve-tools/orbic-cli-1.0"))
            )],
            "no warning, no install"
        );
        assert!(!dir.join("compiled").exists(), "not compiled");
        // Nothing downloaded is left, the work folder included.
        assert_eq!(
            std::fs::read_dir(dir.join("hyve-tools")).unwrap().count(),
            0
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An archive with another checksum is not unpacked: `hyve` warns once
    /// and compiles the tool as before.
    #[test]
    fn a_bad_checksum_falls_back_to_compiling() {
        let dir = temp();
        let (result, heard) = install(&dir, "echo 1.0\necho dev\n", true, true);
        let (tool, stages) = ready(result);
        assert_eq!(tool.name, "hyve-orbic");
        assert_eq!(stages, ["dev"]);
        assert!(dir.join("compiled").exists(), "compiled");
        let warnings: Vec<&String> = heard.iter().filter(|l| l.starts_with("Warn ")).collect();
        assert_eq!(warnings.len(), 1, "{heard:?}");
        assert!(
            warnings[0].starts_with("Warn could not download orbic-cli 1.0: ")
                && warnings[0].contains("has SHA-256")
                && warnings[0].ends_with("; compiling it instead"),
            "{heard:?}"
        );
        assert!(
            heard
                .iter()
                .any(|l| l.starts_with("Info installing orbic-cli 1.0 once, into ")),
            "{heard:?}"
        );
        assert_eq!(
            heard.last().map(String::as_str),
            Some("done orbic-cli 1.0 installed")
        );
    }

    /// A downloaded program that is another version is taken out again
    /// before `cargo install` (which would refuse to replace it).
    #[test]
    fn a_downloaded_program_of_another_version_is_compiled_instead() {
        let dir = temp();
        let (result, heard) = install(&dir, "echo 0.9\necho dev\n", false, true);
        ready(result);
        assert!(dir.join("compiled").exists(), "compiled");
        assert!(
            heard.iter().any(|l| l
                == "Warn could not download orbic-cli 1.0: the downloaded `hyve-orbic` is orbic 0.9, not 1.0; compiling it instead"),
            "{heard:?}"
        );
    }
}
