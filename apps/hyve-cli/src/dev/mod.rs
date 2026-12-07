//! `hyve dev` (`docs/01-dx-and-dsl.md` §2, "`hyve dev`"; design §F, §G).
//!
//! It plans what to start from the workspace's members (`plan`): one
//! `hyve-orbic dev` with every server's address in its environment, and one
//! `hyve-serge dev -p <app> --port <port>` per UI app; one that builds only
//! a page builds in `target/ui`, beside the server's build. It checks the
//! ports before anything starts, installs missing tools side by side, and
//! starts each stage when its tool is there. Ready means a connection
//! succeeded (`board`), and the screen (`crate::screen`) says so with the
//! time.
//!
//! Every stage's standard input is a pipe from `hyve` and
//! `HYVE_STAGE_LIFELINE=stdin` tells it so: when the pipe closes, the stage
//! stops what it started and exits. `q`, Ctrl-C, SIGTERM and SIGHUP close
//! them all, wait up to five seconds, then kill what is left. On a
//! terminal a stage that ends is started again after the next save;
//! elsewhere (and with `--verbose`) the first stage that ends ends the
//! session with its exit code, as before.
//!
//! `r` reads the workspace again before it stops anything: a manifest in
//! the middle of an edit leaves what runs running. A session after `r` that
//! still cannot start says why and waits for a fix (a save, or `r`): only
//! the first session's failure ends `hyve dev`.

pub(crate) mod board;
pub(crate) mod keys;
pub(crate) mod lines;
pub(crate) mod plan;
pub(crate) mod timings;
mod tools;

use std::collections::HashMap;
use std::net::{SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant, SystemTime};

use crate::Fail;
use crate::screen::{self, Begin, Closing, Screen, Source};
use crate::workspace::{self, Tool, Workspace};
use board::{Knock, Mark};
use keys::{Key, Keys};
use plan::{Framework, Input, Note, Plan};
use tools::{Job, Slot};

/// The signals that stop `hyve dev`, as flags its loops check: the number
/// of the last one, 0 for none (`signal-hook`, no `unsafe` here).
pub(crate) struct Signals {
    last: Arc<AtomicUsize>,
    resumed: Arc<AtomicBool>,
}

impl Signals {
    fn register() -> Signals {
        use signal_hook::consts::{SIGINT, SIGTERM};
        let last = Arc::new(AtomicUsize::new(0));
        let resumed = Arc::new(AtomicBool::new(false));
        #[cfg(unix)]
        let stopping = [SIGINT, SIGTERM, signal_hook::consts::SIGHUP];
        #[cfg(not(unix))]
        let stopping = [SIGINT, SIGTERM];
        for signal in stopping {
            if let Ok(n) = usize::try_from(signal) {
                let _ = signal_hook::flag::register_usize(signal, Arc::clone(&last), n);
            }
        }
        #[cfg(unix)]
        let _ = signal_hook::flag::register(signal_hook::consts::SIGCONT, Arc::clone(&resumed));
        Signals { last, resumed }
    }

    /// Whether a stopping signal came.
    pub(crate) fn pending(&self) -> bool {
        self.last.load(Ordering::SeqCst) != 0
    }

    /// The signal that came, once.
    fn take(&self) -> Option<i32> {
        match self.last.swap(0, Ordering::SeqCst) {
            0 => None,
            n => i32::try_from(n).ok(),
        }
    }

    /// Whether the process was continued (the shell's `fg`).
    fn resumed(&self) -> bool {
        self.resumed.swap(false, Ordering::SeqCst)
    }
}

/// SIGHUP's number: a terminal that is gone ends the session as SIGHUP
/// does (`Key::Gone`).
const HANGUP: i32 = 1;

/// How a session ended.
enum Outcome {
    Quit,
    Restart,
    Signal(i32),
    /// A stage ended, and with it the session (`Err` with its exit code).
    Ended(Result<(), Fail>),
}

/// What lasts across sessions (`r` starts a new one).
struct Ctx {
    options: plan::Options,
    signals: Signals,
    screen: Option<Screen>,
    keys: Option<Keys>,
    key_tx: Sender<Key>,
    key_rx: Receiver<Key>,
    /// The workspace `r` read before it stopped the last session.
    found: Option<Workspace>,
    /// What the last session's workspace is made of (manifests, sources):
    /// a save there starts again a restart that could not start.
    watch: Vec<PathBuf>,
}

/// How a wait after a restart that could not start ended.
enum Parked {
    Again,
    Quit,
    Signal(i32),
}

/// `hyve dev [<app>...] [options]`. `t0` is when `hyve` started: "ready in"
/// counts from it.
pub(crate) fn run(args: &[String], t0: Instant) -> Result<(), Fail> {
    let options = plan::options(args)?;
    let (key_tx, key_rx) = mpsc::channel();
    let mut ctx = Ctx {
        options,
        signals: Signals::register(),
        screen: None,
        keys: None,
        key_tx,
        key_rx,
        found: None,
        watch: Vec::new(),
    };
    let mut t0 = t0;
    // A session that `r` started: when it cannot start, `hyve` waits.
    let mut restarted = false;
    let (closing, result) = loop {
        let outcome = session(&mut ctx, t0);
        // A signal that came while the session ended ends `hyve` with it,
        // however the session ended: Ctrl-C reaches the whole group, so a
        // step that failed with it was stopped, and one that came while
        // `r` or `q` waited for the stages to stop is not lost to a new
        // session or to exit code 0.
        let outcome = match ctx.signals.take() {
            Some(n) => Ok(Outcome::Signal(n)),
            None => outcome,
        };
        match outcome {
            Ok(Outcome::Restart) => restarted = true,
            Ok(Outcome::Quit) => break (Closing::Quit, Ok(())),
            Ok(Outcome::Ended(result)) => break (Closing::Ended, result),
            Ok(Outcome::Signal(n)) => {
                break (Closing::Signal, Err(Fail::Child(Some(128 + n))));
            }
            Err(f) if restarted => match park(&mut ctx, &f) {
                Parked::Again => {}
                Parked::Quit => break (Closing::Quit, Ok(())),
                Parked::Signal(n) => break (Closing::Signal, Err(Fail::Child(Some(128 + n)))),
            },
            Err(f) => break (Closing::Failed, Err(f)),
        }
        t0 = Instant::now();
        if let Some(screen) = &ctx.screen {
            screen.say(Mark::Info, "restarting: reading the workspace again");
        }
    };
    if let Some(screen) = ctx.screen.take() {
        finish(&mut ctx, screen, closing);
    }
    // The terminal's own modes, before anything else is written.
    ctx.keys = None;
    result
}

/// Draws what is left and the closing line. A signal while that waits (on
/// a terminal that takes nothing more, or the end of a flood) ends `hyve`
/// at once, with the terminal's modes put back and the signal's exit code.
fn finish(ctx: &mut Ctx, screen: Screen, closing: Closing) {
    let drawing = std::thread::spawn(move || screen.finish(closing));
    // A second Ctrl-C right after the first lets the closing line come
    // first, when the terminal takes it.
    let mut signalled = None;
    while !drawing.is_finished() {
        if let Some(n) = ctx.signals.take() {
            signalled.get_or_insert((n, Instant::now()));
        }
        if let Some((n, at)) = signalled {
            if at.elapsed() >= Duration::from_millis(500) {
                ctx.keys = None;
                std::process::exit(128 + n);
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = drawing.join();
}

/// After `r`, a session that could not start leaves nothing running. Its
/// error stays on the screen, and `hyve` waits for a save (to a manifest,
/// `hyve.toml` or a source), `r`, `q` or a signal.
fn park(ctx: &mut Ctx, why: &Fail) -> Parked {
    if let Some(screen) = &ctx.screen {
        screen.idle();
        say_fail(screen, why);
        screen.say(Mark::Info, "fix it and save, or press r, to start again");
    }
    let baseline = stamp(&ctx.watch);
    let mut next_look = Instant::now() + Duration::from_millis(400);
    loop {
        if let Some(n) = ctx.signals.take() {
            return Parked::Signal(n);
        }
        if let Some(keys) = &ctx.keys {
            keys.again(ctx.signals.resumed());
        }
        while let Ok(key) = ctx.key_rx.try_recv() {
            match key {
                Key::Quit => return Parked::Quit,
                Key::Restart => return Parked::Again,
                Key::Gone => return Parked::Signal(HANGUP),
                other => {
                    if let Some(screen) = &ctx.screen {
                        screen.key(other);
                    }
                }
            }
        }
        if Instant::now() >= next_look {
            next_look = Instant::now() + Duration::from_millis(400);
            if stamp(&ctx.watch) != baseline {
                // Let a burst of saves settle.
                std::thread::sleep(Duration::from_millis(150));
                return Parked::Again;
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Says on the screen why something could not start.
fn say_fail(screen: &Screen, why: &Fail) {
    match why {
        Fail::Failed(what, help) | Fail::Usage(what, help) => {
            screen.say(Mark::Fail, what);
            if let Some(help) = help {
                screen.say(Mark::Help, help);
            }
        }
        Fail::Child(_) | Fail::Cancelled => {
            screen.say(
                Mark::Fail,
                "a step before the stages failed; its output is above",
            );
        }
    }
}

/// `[serge] api_proxy` of the root `hyve.toml` (read as serge reads it).
fn api_proxy(root: &Path) -> Option<String> {
    let text = std::fs::read_to_string(root.join("hyve.toml")).ok()?;
    let mut in_serge = false;
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.starts_with('[') {
            in_serge = line == "[serge]";
        } else if in_serge {
            if let Some((k, v)) = line.split_once('=') {
                if k.trim() == "api_proxy" {
                    return Some(v.trim().trim_matches('"').to_owned());
                }
            }
        }
    }
    None
}

/// Whether something already listens on loopback `port`. A connection is
/// tried first: on macOS a bind to 127.0.0.1 succeeds beside a listener on
/// every address, and a probe would then reach that stranger. One that is
/// reset is taken as well: a listener that takes nothing resets it once
/// its queue is full.
fn taken(port: u16) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    board::knock(&addr, Duration::from_millis(100)) != Knock::Nobody
        || TcpListener::bind(addr).is_err()
}

/// The newest change under `paths` and how many files there are: what a
/// save changes. `target` and hidden folders are skipped.
fn stamp(paths: &[PathBuf]) -> (Option<SystemTime>, usize) {
    fn walk(path: &Path, newest: &mut Option<SystemTime>, n: &mut usize, depth: u32) {
        let Ok(meta) = std::fs::metadata(path) else {
            return;
        };
        if meta.is_dir() {
            if depth > 12 {
                return;
            }
            let Ok(entries) = std::fs::read_dir(path) else {
                return;
            };
            for e in entries.flatten() {
                let name = e.file_name();
                let name = name.to_string_lossy();
                if name.starts_with('.') || name == "target" {
                    continue;
                }
                walk(&e.path(), newest, n, depth + 1);
            }
        } else if let Ok(m) = meta.modified() {
            *n += 1;
            if newest.is_none_or(|t| m > t) {
                *newest = Some(m);
            }
        }
    }
    let (mut newest, mut n) = (None, 0);
    for p in paths {
        walk(p, &mut newest, &mut n, 0);
    }
    (newest, n)
}

/// What a stage process is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// Waiting for its tool.
    Pending,
    Running,
    /// Ended; starts again after the next save (on a terminal).
    Down,
    /// Ended for good (a window that was closed), or not offered.
    Done,
}

struct Run {
    framework: Framework,
    state: State,
    child: Option<Child>,
    page: bool,
    window: bool,
}

fn framework_of(name: &str) -> Option<Framework> {
    match name {
        "orbic" => Some(Framework::Orbic),
        "serge" => Some(Framework::Serge),
        _ => None,
    }
}

/// What a session reads from its workspace before it plans.
struct Shape {
    single: bool,
    legacy: bool,
    /// Whether orbic may run before its tool says that it offers `dev`:
    /// with a declared server, or in a workspace where no member writes
    /// `web` or `desktop` (there it ran whenever its tool offered `dev`).
    orbic: bool,
    proxy: Option<String>,
    app_addr: Option<String>,
}

impl Shape {
    fn of(ws: &Workspace) -> Shape {
        Shape {
            single: plan::single(&ws.members),
            legacy: plan::legacy(&ws.members, ws.frameworks()),
            orbic: ws.members.iter().any(|m| m.server.is_some()) || !plan::declares_ui(&ws.members),
            proxy: api_proxy(ws.root()),
            app_addr: std::env::var("APP_ADDR").ok().filter(|a| !a.is_empty()),
        }
    }

    fn input<'a>(
        &'a self,
        ws: &'a Workspace,
        options: &'a plan::Options,
        (orbic, serge, serge_dev): (bool, bool, bool),
    ) -> Input<'a> {
        Input {
            members: &ws.members,
            single: self.single,
            legacy: self.legacy,
            api_proxy: self.proxy.as_deref(),
            app_addr: self.app_addr.as_deref(),
            options,
            orbic,
            serge,
            serge_dev,
        }
    }

    /// The plan the tools will most likely allow, with no port checked.
    fn guess(&self, ws: &Workspace, options: &plan::Options) -> Result<Plan, Fail> {
        let has = |f: &str| ws.frameworks().contains(&f);
        let stages = (has("orbic") && self.orbic, has("serge"), true);
        plan::plan(&self.input(ws, options, stages), &mut |_| false)
    }
}

/// The workspace again, for `r`, when a session can start from it: it
/// reads, and its plan starts something. No port is checked: the running
/// stages hold theirs.
fn reread(options: &plan::Options) -> Result<Workspace, Fail> {
    let ws = Workspace::find().map_err(read_again)?;
    let guess = Shape::of(&ws).guess(&ws, options)?;
    if guess.procs.is_empty() {
        return Err(nothing_to_start(&ws, &guess));
    }
    Ok(ws)
}

/// A workspace that cannot be read where one was read before: the help for
/// a missing one (run `hyve` inside a Cargo workspace) would mislead.
fn read_again(why: Fail) -> Fail {
    match why {
        Fail::Failed(what, _) => Fail::Failed(what, None),
        other => other,
    }
}

/// One session: find, plan, start, watch.
fn session(ctx: &mut Ctx, t0: Instant) -> Result<Outcome, Fail> {
    let ws = match ctx.found.take() {
        Some(ws) => ws,
        None if ctx.screen.is_some() => Workspace::find().map_err(read_again)?,
        None => Workspace::find()?,
    };
    let o = ctx.options.clone();
    let shape = Shape::of(&ws);
    let legacy = shape.legacy;
    let watched: Vec<PathBuf> = ws
        .members
        .iter()
        .flat_map(|m| [m.dir.join("src"), m.dir.join("web")])
        .chain([ws.root().join("migrations")])
        .filter(|d| d.is_dir())
        .collect();
    let mut sources = watched.clone();
    sources.extend(ws.members.iter().map(|m| m.dir.join("Cargo.toml")));
    ctx.watch = sources.clone();
    ctx.watch
        .extend(["Cargo.toml", "hyve.toml"].map(|f| ws.root().join(f)));
    // The plan the tools will most likely allow (no port is checked yet:
    // that happens just before the start). It gives the header, and the
    // gutter of what is said before the start.
    let guess = shape.guess(&ws, &o)?;
    if ctx.screen.is_none() {
        let tty = screen::drawable(o.verbose);
        let keys = if tty {
            keys::start(ctx.key_tx.clone())
        } else {
            None
        };
        ctx.screen = Some(Screen::start(
            tty,
            &ws.name(),
            &guess.parts(),
            keys.is_some(),
        ));
        ctx.keys = keys;
    }
    let Some(screen) = ctx.screen.as_mut() else {
        unreachable!("started above");
    };
    screen.expect(&guess);
    // `q` and `r` (and a terminal that is gone) stop the lockfile step at
    // once; other keys work.
    let mut asked = None;
    let lock = tools::lockfile(&ws, screen, &ctx.signals, &mut || {
        if let Some(keys) = &ctx.keys {
            keys.again(ctx.signals.resumed());
        }
        while let Ok(key) = ctx.key_rx.try_recv() {
            match key {
                Key::Quit | Key::Restart | Key::Gone => asked = asked.or(Some(key)),
                other => screen.key(other),
            }
        }
        asked.is_some()
    })?;
    if let Some(n) = ctx.signals.take() {
        return Ok(Outcome::Signal(n));
    }
    match asked {
        Some(Key::Quit) => return Ok(Outcome::Quit),
        Some(Key::Gone) => return Ok(Outcome::Signal(HANGUP)),
        Some(_) => return Ok(Outcome::Restart),
        None => {}
    }
    let found_at = Instant::now();
    let slots = tools::find(&ws, o.install, screen)?;
    let mut ready: HashMap<Framework, Tool> = HashMap::new();
    let mut jobs: Vec<(Option<Framework>, Job)> = Vec::new();
    let (mut orbic, mut serge, mut serge_dev) = (false, false, false);
    for (name, slot) in slots {
        let Some(framework) = framework_of(name) else {
            continue;
        };
        match slot {
            Slot::Ready { tool, stages } => {
                let dev = workspace::offers(&tool, &stages, "dev")?;
                match framework {
                    Framework::Orbic => orbic = dev,
                    Framework::Serge => (serge, serge_dev) = (true, dev),
                }
                ready.insert(framework, tool);
            }
            Slot::Installing(job) => {
                match framework {
                    Framework::Orbic => orbic = shape.orbic,
                    Framework::Serge => (serge, serge_dev) = (true, true),
                }
                jobs.push((Some(framework), job));
            }
        }
    }
    let plan = plan::plan(&shape.input(&ws, &o, (orbic, serge, serge_dev)), &mut taken)?;
    if plan.procs.is_empty() {
        for (_, job) in &mut jobs {
            job.cancel();
        }
        return Err(nothing_to_start(&ws, &plan));
    }
    for note in &plan.notes {
        let (mark, text) = say_note(note, plan.single, screen.tty());
        screen.say(mark, &text);
    }
    let session = screen.begin(Begin {
        plan: plan.clone(),
        t0,
        root: ws.root().to_path_buf(),
        watched,
        timings: o
            .timings
            .then(|| ws.target_dir.join("hyve").join("dev-timings.json")),
    });
    if let Some(lock) = lock {
        screen.phase("lock", lock);
    }
    // A page waits for the WebAssembly target, and for the `wasm-bindgen`
    // being downloaded, as well as for serge.
    let pages = plan.procs.iter().any(|p| p.page.is_some());
    if !legacy && o.install && pages {
        if let Some(job) = tools::wasm_target(&ws, screen) {
            jobs.push((None, job));
        }
        if let Some(job) = tools::wasm_bindgen(&ws, screen) {
            jobs.push((None, job));
        }
    }
    let mut tools_said = jobs.is_empty();
    if tools_said {
        screen.phase("tools", found_at.elapsed());
    }
    let mut runs: Vec<Run> = plan
        .procs
        .iter()
        .map(|p| Run {
            framework: p.framework,
            state: State::Pending,
            child: None,
            page: p.page.is_some(),
            window: p.window,
        })
        .collect();
    let tty = screen.tty();
    let mut baseline: Option<(Option<SystemTime>, usize)> = None;
    let mut next_look = Instant::now();
    let mut started_any = false;
    loop {
        if let Some(n) = ctx.signals.take() {
            stop(&mut runs, &mut jobs, screen, &ctx.signals, &plan);
            return Ok(Outcome::Signal(n));
        }
        if let Some(keys) = &ctx.keys {
            keys.again(ctx.signals.resumed());
        }
        while let Ok(key) = ctx.key_rx.try_recv() {
            match key {
                Key::Quit => {
                    stop(&mut runs, &mut jobs, screen, &ctx.signals, &plan);
                    return Ok(Outcome::Quit);
                }
                Key::Gone => {
                    stop(&mut runs, &mut jobs, screen, &ctx.signals, &plan);
                    return Ok(Outcome::Signal(HANGUP));
                }
                Key::Restart => match reread(&o) {
                    Ok(found) => {
                        stop(&mut runs, &mut jobs, screen, &ctx.signals, &plan);
                        ctx.found = Some(found);
                        return Ok(Outcome::Restart);
                    }
                    // Ctrl-C stopped the reading too: the stop comes next.
                    Err(_) if ctx.signals.pending() => {}
                    Err(f) => {
                        say_fail(screen, &f);
                        screen.say(
                            Mark::Info,
                            "nothing was stopped; fix it, then press r again",
                        );
                    }
                },
                other => screen.key(other),
            }
        }
        // Installs that finished.
        let mut i = 0;
        while i < jobs.len() {
            let Some(result) = jobs[i].1.poll() else {
                i += 1;
                continue;
            };
            let (framework, _) = jobs.remove(i);
            match result {
                Ok(Some((tool, stages))) => {
                    let Some(framework) = framework else { continue };
                    let dev = match workspace::offers(&tool, &stages, "dev") {
                        Ok(dev) => dev,
                        Err(f) => {
                            let before = ctx.signals.pending();
                            stop(&mut runs, &mut jobs, screen, &ctx.signals, &plan);
                            return failed(f, before, &ctx.signals, screen);
                        }
                    };
                    // An earlier workspace runs a stage only where offered;
                    // orbic offers `dev` only with a declared server.
                    let wanted = dev || (framework == Framework::Serge && !legacy);
                    if !wanted {
                        for r in runs.iter_mut().filter(|r| r.framework == framework) {
                            r.state = State::Done;
                        }
                    }
                    ready.insert(framework, tool);
                }
                Ok(None) => {}
                Err(f) => {
                    let before = ctx.signals.pending();
                    stop(&mut runs, &mut jobs, screen, &ctx.signals, &plan);
                    return failed(f, before, &ctx.signals, screen);
                }
            }
        }
        if !tools_said && jobs.is_empty() {
            tools_said = true;
            screen.phase("tools", found_at.elapsed());
        }
        // Stages whose tools are there.
        let target_pending = jobs.iter().any(|(f, _)| f.is_none());
        for (i, run) in runs.iter_mut().enumerate() {
            if run.state != State::Pending {
                continue;
            }
            let Some(tool) = ready.get(&run.framework) else {
                continue;
            };
            if run.page && target_pending {
                continue;
            }
            match spawn(&ws, tool, &plan.procs[i], o.install, screen, session, i) {
                Ok(child) => {
                    run.child = Some(child);
                    run.state = State::Running;
                    started_any = true;
                }
                Err(f) => {
                    let before = ctx.signals.pending();
                    stop(&mut runs, &mut jobs, screen, &ctx.signals, &plan);
                    return failed(f, before, &ctx.signals, screen);
                }
            }
        }
        // Stages that ended. A signal first: a stage that died of Ctrl-C
        // is part of stopping.
        if !ctx.signals.pending() {
            for i in 0..runs.len() {
                let Some(status) = runs[i]
                    .child
                    .as_mut()
                    .and_then(|c| c.try_wait().ok().flatten())
                else {
                    continue;
                };
                runs[i].child = None;
                if !tty {
                    runs[i].state = State::Done;
                    stop(&mut runs, &mut jobs, screen, &ctx.signals, &plan);
                    return Ok(Outcome::Ended(ended(status)));
                }
                let window_only = runs[i].window && !runs[i].page;
                if status.success() && window_only {
                    runs[i].state = State::Done;
                    screen.exited(session, i, describe(status), true, false);
                    let others = runs.iter().any(|r| {
                        r.framework == Framework::Serge
                            && matches!(r.state, State::Running | State::Pending | State::Down)
                    });
                    if !others {
                        stop(&mut runs, &mut jobs, screen, &ctx.signals, &plan);
                        return Ok(Outcome::Ended(Ok(())));
                    }
                    continue;
                }
                runs[i].state = State::Down;
                screen.exited(session, i, describe(status), status.success(), true);
                if baseline.is_none() {
                    baseline = Some(stamp(&sources));
                }
            }
        }
        // Nothing runs, and nothing will.
        let live = runs
            .iter()
            .any(|r| matches!(r.state, State::Pending | State::Running | State::Down));
        if !live && jobs.is_empty() {
            if !started_any {
                return Err(nothing_to_start(&ws, &plan));
            }
            return Ok(Outcome::Ended(Ok(())));
        }
        // On a terminal a stage that ended starts again after a save.
        if baseline.is_some() && Instant::now() >= next_look {
            next_look = Instant::now() + Duration::from_millis(400);
            let now = stamp(&sources);
            if Some(now) != baseline {
                // Let a burst of saves settle.
                std::thread::sleep(Duration::from_millis(150));
                baseline = None;
                for (i, run) in runs.iter_mut().enumerate() {
                    if run.state != State::Down {
                        continue;
                    }
                    let Some(tool) = ready.get(&run.framework) else {
                        continue;
                    };
                    match spawn(&ws, tool, &plan.procs[i], o.install, screen, session, i) {
                        Ok(child) => {
                            run.child = Some(child);
                            run.state = State::Running;
                        }
                        Err(f) => {
                            let before = ctx.signals.pending();
                            stop(&mut runs, &mut jobs, screen, &ctx.signals, &plan);
                            return failed(f, before, &ctx.signals, screen);
                        }
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// `exit status: 1`, `signal: 9 (SIGKILL)`.
fn describe(status: ExitStatus) -> String {
    status.to_string()
}

/// What a stage's exit makes of a session that ends with it.
fn ended(status: ExitStatus) -> Result<(), Fail> {
    if status.success() {
        Ok(())
    } else {
        Err(Fail::Child(status.code()))
    }
}

/// Starts the stage of `proc`.
fn spawn(
    ws: &Workspace,
    tool: &Tool,
    proc: &plan::Proc,
    install: bool,
    screen: &Screen,
    session: u32,
    index: usize,
) -> Result<Child, Fail> {
    let mut cmd = stage_command(ws, tool, proc, install);
    screen.pipe(&mut cmd);
    let mut child = cmd
        .spawn()
        .map_err(|e| Fail::Failed(format!("`{}` could not be run: {e}", tool.name), None))?;
    screen.attach(
        &Source::Proc {
            session,
            proc: index,
        },
        &mut child,
    );
    screen.spawned(session, index);
    Ok(child)
}

/// The command that starts the stage of `proc`, before the screen takes
/// its output.
fn stage_command(ws: &Workspace, tool: &Tool, proc: &plan::Proc, install: bool) -> Command {
    let mut cmd = ws.stage(tool, install);
    cmd.arg("dev")
        .args(&proc.args)
        .env("HYVE_STAGE_LIFELINE", "stdin")
        .stdin(Stdio::piped());
    for (key, value) in &proc.env {
        cmd.env(key, value);
    }
    // Last, so that the page's folder wins. The user's own folder
    // (`CARGO_TARGET_DIR`, `build.target-dir`) is already in
    // `ws.target_dir`, which `cargo metadata` reported, so the page builds
    // in `<that folder>/ui`; and `proc.env` holds addresses
    // (`SERGE_API_URL`, `<PKG>_ADDR`, `APP_ADDR`), not a build folder, so
    // one there would only put the page back behind the server's lock.
    if let Some(dir) = page_target(&ws.target_dir, proc) {
        cmd.env("CARGO_TARGET_DIR", dir);
    }
    cmd
}

/// The build folder of a stage that builds only a page: `<target>/ui`. In
/// the shared folder Cargo's lock makes the page wait for the server's
/// build; in its own the two compile side by side (decision record #7). Not
/// `<target>/serge`, where serge writes its bundles. A stage with a window
/// keeps the shared folder: the window shares its native dependencies with
/// the server, and only the page was measured. `hyve-serge` reads the
/// folder from `cargo metadata`, so it serves the page from there.
///
/// What the stage runs inherits the folder too. When `hyve`'s own
/// `wasm-bindgen` download did not supply it (the download failed, the
/// machine is not one `prebuilt::here()` names, or `Cargo.lock` wants a
/// `wasm-bindgen` version `hyve` has no archive of), `hyve-serge` runs
/// `cargo install wasm-bindgen-cli`; a `serge-cli` from before serge gave
/// that install a folder of its own builds it here and leaves the release
/// build in `<target>/ui/release`, which costs that disk.
fn page_target(target: &Path, proc: &plan::Proc) -> Option<PathBuf> {
    (proc.framework == Framework::Serge && proc.page.is_some() && !proc.window)
        .then(|| target.join("ui"))
}

/// Closes every stage's standard input, waits up to five seconds for each
/// to stop what it started, then kills what is left. A second signal kills
/// at once. Installs in progress are stopped.
fn stop(
    runs: &mut [Run],
    jobs: &mut Vec<(Option<Framework>, Job)>,
    screen: &Screen,
    signals: &Signals,
    plan: &Plan,
) {
    for (_, job) in jobs.iter_mut() {
        job.cancel();
    }
    jobs.clear();
    let alive = runs.iter().filter(|r| r.child.is_some()).count();
    if alive > 0 {
        screen.stopping(alive);
    }
    for run in runs.iter_mut() {
        if let Some(child) = &mut run.child {
            drop(child.stdin.take());
        }
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        for run in runs.iter_mut() {
            if run
                .child
                .as_mut()
                .is_some_and(|c| !matches!(c.try_wait(), Ok(None)))
            {
                run.child = None;
            }
        }
        // A signal cuts the wait short and stays for the caller.
        if runs.iter().all(|r| r.child.is_none()) || signals.pending() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    for (i, run) in runs.iter_mut().enumerate() {
        if let Some(mut child) = run.child.take() {
            let exe = format!("hyve-{}", plan.procs[i].framework.name());
            screen.say(
                Mark::Warn,
                &format!("`{exe}` did not stop when asked; killing it"),
            );
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// The error `f` a session ends with, once its stages are stopped. A
/// signal that came only while they stopped (`before` says whether one had
/// come already) does not hide it: the error is said, and the session ends
/// with the signal. One that came before may have caused it, and ends the
/// session as it is.
fn failed(f: Fail, before: bool, signals: &Signals, screen: &Screen) -> Result<Outcome, Fail> {
    if before || !signals.pending() {
        return Err(f);
    }
    if let Fail::Failed(message, help) = &f {
        screen.say(Mark::Fail, message);
        if let Some(help) = help {
            screen.say(Mark::Help, help);
        }
    }
    Ok(Outcome::Signal(signals.take().unwrap_or(HANGUP)))
}

/// The error for a plan with nothing in it.
fn nothing_to_start(ws: &Workspace, plan: &Plan) -> Fail {
    // A phone-only app: hyve dev has nothing to run on this machine.
    for m in &ws.members {
        if m.web == Some(false) && m.desktop == Some(false) {
            let platforms = ws.mobile_platforms(&m.name);
            if let Some(first) = platforms.first() {
                let (on, format) = if *first == "ios" {
                    ("iOS", "ios-sim")
                } else {
                    ("Android", "apk")
                };
                return Fail::Failed(
                    format!(
                        "{} runs on {on}; `hyve dev` has nothing to start here",
                        m.name
                    ),
                    Some(format!(
                        "build it for a device: `hyve build --format {format}`"
                    )),
                );
            }
        }
    }
    if let Some(Note::Skipped { has, .. }) = plan
        .notes
        .iter()
        .find(|n| matches!(n, Note::Skipped { .. }))
    {
        let flag = if *has == "no page" {
            "--web"
        } else {
            "--native"
        };
        return Fail::Failed(
            format!("no app has what `hyve dev {flag}` starts"),
            Some("run `hyve dev` without it to start what each app has".into()),
        );
    }
    Fail::Failed(
        "no framework in this workspace provides a `dev` stage".into(),
        Some(
            "add a serge app or declare an orbic server in `[package.metadata.orbic.server]`"
                .into(),
        ),
    )
}

/// What `hyve` says about a note of the plan, `drawn` on the screen or
/// written as a plain line.
fn say_note(note: &Note, single: bool, drawn: bool) -> (Mark, String) {
    let who = |port: u16| {
        if cfg!(windows) {
            format!("netstat -ano | findstr :{port}")
        } else {
            format!("lsof -nP -iTCP:{port} -sTCP:LISTEN")
        }
    };
    match note {
        // Two members asked for one port: their manifests say so, not
        // something else that listens.
        Note::Moved {
            label,
            from,
            to,
            server,
            clash: Some(clash),
            ..
        } => {
            let label = if single && !*server {
                "the page"
            } else {
                label.as_str()
            };
            let own = if *server { "server-port" } else { "dev-port" };
            // In a single package the other one is its server.
            let with = if single {
                format!("the {}", clash.with)
            } else {
                clash.with.clone()
            };
            let why = match clash.key {
                Some(key) if key == own => format!("{with} and {label} both declare {own} {from}"),
                Some(key) => format!("{label}'s {own} {from} is {with}'s {key}"),
                None => format!("{label}'s {own} {from} is {with}'s port"),
            };
            if *server {
                (
                    Mark::Warn,
                    format!("{why}; {label} moves to {to} for this session"),
                )
            } else {
                (Mark::Info, format!("{why}; {label} uses {to}"))
            }
        }
        Note::Moved {
            label,
            from,
            to,
            server: true,
            ..
        } => {
            let who = who(*from);
            // On the screen the move comes first, on a row of its own at 80
            // columns, and the command after it, whole and in backticks. A
            // plain line keeps the order it had.
            let text = if drawn {
                format!(
                    "{from} is taken; {label} moves to {to} for this session (`{who}` shows who)"
                )
            } else {
                format!("{from} is taken ({who} shows who); {label} moves to {to} for this session")
            };
            (Mark::Warn, text)
        }
        Note::Moved {
            label, from, to, ..
        } => {
            let label = if single { "the page" } else { label.as_str() };
            (Mark::Info, format!("{from} is taken; {label} uses {to}"))
        }
        Note::Skipped { app, has } => (Mark::Info, format!("{app} has {has}; it is not started")),
        Note::WindowHint { app } => (
            Mark::Info,
            format!(
                "{app} has a window too: write `desktop = true` under [package.metadata.serge] to open it beside the page"
            ),
        ),
        Note::NoAddress { server } => (
            Mark::Warn,
            format!(
                "{server} has no `server-port` under [package.metadata.hyve]; hyve cannot tell when it answers"
            ),
        ),
        Note::KeptTaken { addr } => (
            Mark::Warn,
            format!(
                "APP_ADDR is {addr}, and something listens there already ({})",
                who(addr.port)
            ),
        ),
        Note::Unasked { addr } => (
            Mark::Warn,
            format!(
                "APP_ADDR is {addr}, which hyve does not ask; it cannot tell when the server answers"
            ),
        ),
        Note::NoProxyTarget { app, server } => (
            Mark::Warn,
            format!(
                "{app} names `{server}` as its api-server, which is no server with a known address"
            ),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use plan::{Addr, Clash};

    fn moved(server: bool, clash: Option<Clash>) -> Note {
        Note::Moved {
            label: "billing".into(),
            from: 13203,
            to: 13204,
            server,
            var: None,
            clash,
        }
    }

    /// A port two members ask for is their manifests' doing: the note names
    /// them, and sends nobody looking for something else that listens.
    #[test]
    fn a_port_asked_for_twice_names_who_asked() {
        let api = |key| {
            Some(Clash {
                with: "api".into(),
                key,
            })
        };
        assert_eq!(
            say_note(&moved(true, api(Some("server-port"))), false, true),
            (
                Mark::Warn,
                "api and billing both declare server-port 13203; billing moves to 13204 for this session".into()
            )
        );
        assert_eq!(
            say_note(&moved(false, api(Some("server-port"))), false, true).1,
            "billing's dev-port 13203 is api's server-port; billing uses 13204"
        );
        // A port api was moved to is not one it declared.
        assert_eq!(
            say_note(&moved(true, api(None)), false, true).1,
            "billing's server-port 13203 is api's port; billing moves to 13204 for this session"
        );
        let server = Some(Clash {
            with: "server".into(),
            key: None,
        });
        assert_eq!(
            say_note(&moved(false, server), true, true).1,
            "the page's dev-port 13203 is the server's port; the page uses 13204"
        );
        let (mark, text) = say_note(&moved(true, None), false, false);
        assert_eq!(mark, Mark::Warn);
        assert!(
            text.starts_with("13203 is taken (") && text.contains("shows who"),
            "{text}"
        );
        // On the screen the move comes first: the command, whole, after it.
        let text = say_note(&moved(true, None), false, true).1;
        assert!(
            text.starts_with("13203 is taken; billing moves to 13204 for this session (`")
                && text.ends_with("` shows who)"),
            "{text}"
        );
    }

    /// A stage that builds only a page builds in `target/ui`, beside the
    /// server's build; one with a window, the server and an earlier
    /// workspace's stage keep the shared folder.
    #[test]
    fn only_a_page_builds_in_its_own_folder() {
        let proc = |framework, page: Option<u16>, window| plan::Proc {
            framework,
            label: "serge".into(),
            app: Some("notes".into()),
            args: Vec::new(),
            env: Vec::new(),
            page,
            window,
        };
        let target = Path::new("/w/target");
        assert_eq!(
            page_target(target, &proc(Framework::Serge, Some(13250), false)),
            Some(PathBuf::from("/w/target/ui"))
        );
        for other in [
            proc(Framework::Serge, Some(13250), true),
            proc(Framework::Serge, None, true),
            proc(Framework::Serge, None, false),
            proc(Framework::Orbic, None, false),
        ] {
            assert_eq!(page_target(target, &other), None, "{other:?}");
        }
    }

    /// The stage `spawn` starts: one that builds only a page has
    /// `CARGO_TARGET_DIR=<target>/ui` in its environment, even over one in
    /// its plan's variables; a stage with a window and orbic's have none.
    #[test]
    fn a_page_stage_is_started_in_its_own_folder() {
        let ws = Workspace::bare(Path::new("/w"), Path::new("/w/target"));
        let tool = Tool {
            name: "hyve-serge".into(),
            program: "hyve-serge".into(),
        };
        let proc = |framework, page: Option<u16>, window, env: &[(&str, &str)]| plan::Proc {
            framework,
            label: "serge".into(),
            app: Some("notes".into()),
            args: vec!["-p".into(), "notes".into()],
            env: env
                .iter()
                .map(|&(k, v)| (k.to_owned(), v.to_owned()))
                .collect(),
            page,
            window,
        };
        // `None` when the stage's environment does not name it.
        let var = |cmd: &Command, key: &str| {
            cmd.get_envs()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| v.map(PathBuf::from))
        };
        let api = ("SERGE_API_URL", "http://127.0.0.1:13251/v1");
        let page = stage_command(
            &ws,
            &tool,
            &proc(Framework::Serge, Some(13250), false, &[api]),
            true,
        );
        assert_eq!(
            var(&page, "CARGO_TARGET_DIR"),
            Some(Some(Path::new("/w/target").join("ui")))
        );
        // The rest of what `spawn` gave it before.
        assert_eq!(page.get_args().collect::<Vec<_>>(), ["dev", "-p", "notes"]);
        assert_eq!(
            var(&page, "HYVE_STAGE_LIFELINE"),
            Some(Some("stdin".into()))
        );
        assert_eq!(var(&page, "SERGE_API_URL"), Some(Some(api.1.into())));
        // The page's folder wins over a `CARGO_TARGET_DIR` among the plan's
        // variables (`stage_command` says why).
        let elsewhere = ("CARGO_TARGET_DIR", "/elsewhere");
        let page = stage_command(
            &ws,
            &tool,
            &proc(Framework::Serge, Some(13250), false, &[elsewhere]),
            true,
        );
        assert_eq!(
            var(&page, "CARGO_TARGET_DIR"),
            Some(Some(Path::new("/w/target").join("ui")))
        );
        let addr = ("APP_ADDR", "127.0.0.1:13252");
        for other in [
            proc(Framework::Serge, Some(13250), true, &[api]),
            proc(Framework::Serge, None, true, &[api]),
            proc(Framework::Orbic, None, false, &[addr]),
        ] {
            let cmd = stage_command(&ws, &tool, &other, true);
            assert_eq!(var(&cmd, "CARGO_TARGET_DIR"), None, "{other:?}");
        }
    }

    #[test]
    fn an_address_hyve_does_not_ask_is_said() {
        let addr = Addr::parse("192.168.1.20:13252").unwrap_or_else(|| panic!("addr"));
        assert_eq!(
            say_note(&Note::Unasked { addr }, true, true),
            (
                Mark::Warn,
                "APP_ADDR is 192.168.1.20:13252, which hyve does not ask; it cannot tell when the server answers".into()
            )
        );
    }
}
