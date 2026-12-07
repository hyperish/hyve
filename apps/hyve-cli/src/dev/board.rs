//! What `hyve dev` knows about what it started (`docs/01-dx-and-dsl.md` §2,
//! "`hyve dev`의 화면"; design §F.4–F.5): which pages, windows and servers
//! are ready, and what each line a stage prints means for the screen.
//!
//! Ready is never a line alone. A page is ready when serge said where it
//! serves and a connection there succeeds; a server when a connection to
//! the address `hyve` gave it succeeds (orbic's "is running" comes before
//! the server listens); a window when serge's desktop says what it draws
//! with. The board holds no terminal: it says what to show, and the screen
//! draws it.

use std::io::ErrorKind;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use crate::dev::lines::{Line, classify};
use crate::dev::plan::{Addr, Framework, Note, Plan, Server};

/// How an event line is marked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mark {
    Ok,
    Reload,
    Fail,
    Warn,
    Info,
    Help,
}

/// A dim detail after an event's text. Where the line is too narrow, the
/// screen leaves out the spare ones first, then shortens a saved path, and
/// puts the rest on a row of its own rather than lose it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Detail {
    /// Said when there is room: `rebuilt in 0.3 s`, `GPU …`.
    Spare(String),
    /// Where a page's path goes, `/v1 → api`: spare as well.
    Route { prefix: String, to: String },
    /// A time, or why something failed.
    Kept(String),
    /// `0.98 s after src/notes.rs`: the path may be shortened from the left.
    Saved { took: String, path: String },
    /// What happens next: `restarts after the next save`.
    Hint(String),
}

impl Detail {
    /// The detail as shown, with `to` between a route's ends.
    pub(crate) fn show(&self, to: &str) -> String {
        match self {
            Detail::Spare(text) | Detail::Kept(text) | Detail::Hint(text) => text.clone(),
            Detail::Route { prefix, to: end } => format!("{prefix} {to} {end}"),
            Detail::Saved { took, path } => format!("{took} after {path}"),
        }
    }
}

/// A line of `hyve`'s own about something a stage did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Event {
    /// Whose badge it carries; `None` is `hyve`'s.
    pub(crate) framework: Option<Framework>,
    /// The app or server, in a workspace of several packages.
    pub(crate) name: Option<String>,
    pub(crate) mark: Mark,
    pub(crate) text: String,
    /// An address, shown whole and never cut.
    pub(crate) url: Option<String>,
    /// Dim details after it, joined with `·`.
    pub(crate) extra: Vec<Detail>,
    /// The line without a terminal: `hyve: <this>`. Only what a probe
    /// confirmed has one.
    pub(crate) plain: Option<String>,
}

/// What to do with a line, or what happened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Out {
    /// Show the line as it came, after `label` in the gutter.
    Pass {
        label: String,
        framework: Framework,
    },
    /// Shown as an event instead, or not at all.
    Fold,
    Event(Event),
    /// Everything planned answered.
    Ready {
        elapsed: Duration,
    },
}

/// What a target is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Page,
    Window,
    Server,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// Started, not yet asked.
    Idle,
    /// Asked, by connecting.
    Probing,
    Ready,
    Down,
}

/// Something that becomes ready: a page, a window or a server.
#[derive(Debug, Clone)]
struct Target {
    kind: Kind,
    /// The process that runs it.
    proc: usize,
    /// The plan's server.
    server: Option<usize>,
    /// What plain lines call it: `page`, `api`, …
    label: String,
    /// Where it is asked.
    addr: Option<SocketAddr>,
    url: Option<String>,
    state: State,
    /// When asking (re)started: the probe interval grows from it.
    since: Instant,
    next: Instant,
    /// Whether it holds back "ready in".
    counted: bool,
    ready_once: bool,
    /// Ready once, then started again.
    restarting: bool,
    /// Answered without serge's line saying where (a reworded line).
    probing_only: bool,
    answered_at: Option<Instant>,
    /// The "nothing answers" warning was given for this start.
    warned: bool,
    /// orbic said it started the server (this start).
    ran: bool,
    /// When it was first ready, after `t0`.
    first_ready: Option<Duration>,
    /// Someone else answered at its address before the start. Until that
    /// one has gone, it is asked only once for each start of the server.
    stranger: bool,
    /// A page that answered before the server its `/v1` goes to: its line
    /// waits for that server, so that the address shown is one whose
    /// calls work (a new user opens it at once).
    held: bool,
}

#[derive(Debug, Clone, Default)]
struct ProcState {
    framework: Option<Framework>,
    label: String,
    app: Option<String>,
    /// S3, for the page's line: `/v1`, `127.0.0.1:3000`.
    proxy: Option<(String, String)>,
    /// S1.
    built: Option<String>,
    /// Cargo's `Finished`, for a page whose serge line is not recognised.
    finished: Option<Instant>,
}

/// How the session went, for the closing line.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Counts {
    pub(crate) reloads: u32,
    pub(crate) restarts: u32,
    pub(crate) failed_builds: u32,
}

/// One target's numbers, for `--timings`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TargetTiming {
    pub(crate) label: String,
    pub(crate) kind: Kind,
    pub(crate) url: Option<String>,
    pub(crate) ready: Option<Duration>,
}

/// The state of every target, fed with lines, probes and exits.
pub(crate) struct Board {
    single: bool,
    t0: Instant,
    /// Lines are read (a screen); without, only probes say anything.
    stream: bool,
    procs: Vec<ProcState>,
    servers: Vec<Server>,
    targets: Vec<Target>,
    announced: Option<Duration>,
    /// A server said its address is taken, and when.
    in_use: Option<Instant>,
    root: PathBuf,
    watched: Vec<PathBuf>,
    pub(crate) counts: Counts,
}

/// Where to ask for `host:port` text: a loopback address. A server that
/// listens on every address (`0.0.0.0`, `::`) is asked on the loopback of
/// its family.
fn socket(text: &str) -> Option<SocketAddr> {
    text.to_socket_addrs()
        .ok()?
        .map(near)
        .find(|a| a.ip().is_loopback())
}

/// `addr`, with an address that means every one (`0.0.0.0`, `::`) made the
/// loopback of its family: where a connection from this machine reaches it.
fn near(addr: SocketAddr) -> SocketAddr {
    if !addr.ip().is_unspecified() {
        return addr;
    }
    let ip: IpAddr = if addr.is_ipv4() {
        Ipv4Addr::LOCALHOST.into()
    } else {
        Ipv6Addr::LOCALHOST.into()
    };
    SocketAddr::new(ip, addr.port())
}

/// Whether `hyve` made sure that nobody listened at `addr` before the
/// start. It does for every loopback address it plans (`plan::plan`). One
/// on every address (`0.0.0.0`, `::`) it asks only on loopback, though a
/// listener on another of this machine's addresses can hold it as well:
/// that one is only said to be taken. An address a user set elsewhere is
/// used as given.
fn checked(addr: &Addr) -> bool {
    matches!(addr.host.as_str(), "127.0.0.1" | "localhost" | "::1")
}

/// The servers of `plan` that are asked at an address `hyve` did not check
/// before the start (one that means every address), each with where it is
/// asked: its index in `plan.servers`, and the address.
pub(crate) fn unchecked(plan: &Plan) -> Vec<(usize, SocketAddr)> {
    plan.servers
        .iter()
        .enumerate()
        .filter_map(|(s, server)| {
            let addr = server.addr.as_ref().filter(|a| !checked(a))?;
            Some((s, socket(&addr.to_string())?))
        })
        .collect()
}

/// Whether the plan found someone else listening at the address it kept
/// for server `s` (`Note::KeptTaken`). That one need not answer a second
/// look: a listener that takes nothing keeps the plan's connection in its
/// queue, and a short queue is then full.
pub(crate) fn kept_taken(plan: &Plan, s: usize) -> bool {
    let Some(addr) = plan.servers.get(s).and_then(|server| server.addr.as_ref()) else {
        return false;
    };
    plan.notes
        .iter()
        .any(|note| matches!(note, Note::KeptTaken { addr: kept } if kept == addr))
}

/// What a connection to an address found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Knock {
    /// It was taken.
    Answered,
    /// It was reset: something listens there but takes nothing more, as a
    /// listener whose queue is full does on macOS.
    Busy,
    /// It was refused, not answered in time, or could not be tried. One
    /// left waiting is not taken for a listener: Windows takes seconds to
    /// refuse a connection to a port nobody listens on.
    Nobody,
}

/// Tries a connection to `addr` for at most `wait`.
pub(crate) fn knock(addr: &SocketAddr, wait: Duration) -> Knock {
    match TcpStream::connect_timeout(addr, wait) {
        Ok(_) => Knock::Answered,
        Err(e) if e.kind() == ErrorKind::ConnectionReset => Knock::Busy,
        Err(_) => Knock::Nobody,
    }
}

/// `524 ms`, `1.42 s`, `1m 25s`.
pub(crate) fn duration(d: Duration) -> String {
    let ms = d.as_millis();
    if ms < 1000 {
        format!("{ms} ms")
    } else if ms < 60_000 {
        format!("{:.2} s", d.as_secs_f64())
    } else {
        let s = d.as_secs();
        format!("{}m {:02}s", s / 60, s % 60)
    }
}

/// `4m 12s`, `1h 02m`, `12s`.
pub(crate) fn uptime(d: Duration) -> String {
    let s = d.as_secs();
    if s < 60 {
        format!("{s}s")
    } else if s < 3600 {
        format!("{}m {:02}s", s / 60, s % 60)
    } else {
        format!("{}h {:02}m", s / 3600, (s / 60) % 60)
    }
}

/// How long to wait before asking again, `age` after asking began.
fn interval(age: Duration) -> Duration {
    if age < Duration::from_secs(2) {
        Duration::from_millis(25)
    } else if age < Duration::from_secs(60) {
        Duration::from_millis(100)
    } else {
        Duration::from_millis(250)
    }
}

/// The newest file under `dirs`, and when it changed: what a save just
/// touched. `target` and hidden folders are not looked into.
fn newest(dirs: &[PathBuf]) -> Option<(PathBuf, SystemTime)> {
    fn walk(dir: &Path, best: &mut Option<(PathBuf, SystemTime)>, depth: u32) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let path = e.path();
            let name = e.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') || name == "target" {
                continue;
            }
            let Ok(meta) = e.metadata() else { continue };
            if meta.is_dir() {
                if depth < 12 {
                    walk(&path, best, depth + 1);
                }
            } else if let Ok(m) = meta.modified() {
                if best.as_ref().is_none_or(|(_, t)| m > *t) {
                    *best = Some((path, m));
                }
            }
        }
    }
    let mut best = None;
    for d in dirs {
        walk(d, &mut best, 0);
    }
    best
}

impl Board {
    /// A board for `plan`, started at `t0`. `stream` says whether the
    /// stages' lines come to it; `root` and `watched` are where saves land.
    pub(crate) fn new(
        plan: &Plan,
        t0: Instant,
        stream: bool,
        root: PathBuf,
        watched: Vec<PathBuf>,
    ) -> Board {
        let procs: Vec<ProcState> = plan
            .procs
            .iter()
            .map(|p| ProcState {
                framework: Some(p.framework),
                label: p.label.clone(),
                app: p.app.clone(),
                ..ProcState::default()
            })
            .collect();
        let mut targets = Vec::new();
        let target = |kind, proc, server, label: String, addr: Option<SocketAddr>| Target {
            kind,
            proc,
            server,
            label,
            url: addr.map(|a| match kind {
                Kind::Page => format!("http://{a}/"),
                _ => format!("http://{a}"),
            }),
            addr,
            state: State::Idle,
            since: t0,
            next: t0,
            counted: true,
            ready_once: false,
            restarting: false,
            probing_only: false,
            answered_at: None,
            warned: false,
            ran: false,
            first_ready: None,
            stranger: false,
            held: false,
        };
        for (i, p) in plan.procs.iter().enumerate() {
            let name = |what: &str| {
                if plan.single {
                    what.to_owned()
                } else {
                    p.app.clone().unwrap_or_else(|| what.to_owned())
                }
            };
            if let Some(port) = p.page {
                let addr = SocketAddr::from(([127, 0, 0, 1], port));
                targets.push(target(Kind::Page, i, None, name("page"), Some(addr)));
            }
            // A window says nothing without its lines.
            if p.window && stream {
                targets.push(target(Kind::Window, i, None, name("window"), None));
            }
        }
        if let Some(orbic) = plan
            .procs
            .iter()
            .position(|p| p.framework == Framework::Orbic)
        {
            for (s, server) in plan.servers.iter().enumerate() {
                if let Some(addr) = server.addr.as_ref().and_then(|a| socket(&a.to_string())) {
                    targets.push(target(
                        Kind::Server,
                        orbic,
                        Some(s),
                        server.label.clone(),
                        Some(addr),
                    ));
                }
            }
        }
        // Pages are asked where serge said; the planned port is only the
        // fallback (and what is asked without lines).
        for t in &mut targets {
            if t.kind == Kind::Page && stream {
                t.url = None;
            }
        }
        Board {
            single: plan.single,
            t0,
            stream,
            procs,
            servers: plan.servers.clone(),
            targets,
            announced: None,
            in_use: None,
            root,
            watched,
            counts: Counts::default(),
        }
    }

    /// Something listened at the address of each of `servers` (indices in
    /// the plan) before any stage started: someone else does, and asking
    /// would call that one ready. They do not hold back "ready in". Each is
    /// asked once when orbic says it started the server: if something
    /// answers then, or holds the address and takes nothing, it is still the
    /// other one, and the server is not asked until its next start; if
    /// nothing answers, that one has gone (the user freed the address, then
    /// saved), and the server is asked as usual. An exit that says the
    /// address is taken gets its help either way.
    pub(crate) fn taken_before_start(&mut self, servers: &[usize]) {
        for t in &mut self.targets {
            if t.server.is_some_and(|s| servers.contains(&s)) {
                t.stranger = true;
                t.counted = false;
            }
        }
    }

    fn name(&self, label: &str) -> Option<String> {
        (!self.single).then(|| label.to_owned())
    }

    fn event(&self, proc: usize, mark: Mark, text: &str) -> Event {
        let p = &self.procs[proc];
        Event {
            framework: p.framework,
            name: p.app.as_ref().and_then(|a| self.name(a)),
            mark,
            text: text.into(),
            url: None,
            extra: Vec::new(),
            plain: None,
        }
    }

    fn server_event(&self, server: Option<usize>, proc: usize, mark: Mark, text: &str) -> Event {
        let label = server.map(|s| self.servers[s].label.clone());
        Event {
            framework: Some(Framework::Orbic),
            name: label
                .and_then(|l| self.name(&l))
                .or_else(|| self.name(&self.procs[proc].label)),
            mark,
            text: text.into(),
            url: None,
            extra: Vec::new(),
            plain: None,
        }
    }

    /// The server whose binary is `bin`.
    fn server_of(&self, bin: &str) -> Option<usize> {
        self.servers
            .iter()
            .position(|s| s.bin.as_deref() == Some(bin))
    }

    fn target_of(&self, kind: Kind, proc: usize, server: Option<usize>) -> Option<usize> {
        self.targets.iter().position(|t| {
            t.kind == kind && t.proc == proc && (server.is_none() || t.server == server)
        })
    }

    fn probe_from(&mut self, t: usize, now: Instant) {
        let t = &mut self.targets[t];
        t.state = State::Probing;
        t.since = now;
        t.next = now;
        t.warned = false;
    }

    /// `proc` was started (again).
    pub(crate) fn spawned(&mut self, proc: usize, now: Instant) {
        self.procs[proc].finished = None;
        for i in 0..self.targets.len() {
            if self.targets[i].proc != proc {
                continue;
            }
            self.targets[i].ran = false;
            match self.targets[i].kind {
                // Without lines the planned port is all there is. With
                // them, serge says where it serves.
                Kind::Page if !self.stream => self.probe_from(i, now),
                // Nothing answered at the address before the start (the
                // plan checks a loopback one, the screen one that means
                // every address): whatever answers there now is ours. Where
                // something did, orbic's line says when to look again.
                Kind::Server if !self.targets[i].stranger => self.probe_from(i, now),
                _ => self.targets[i].state = State::Idle,
            }
        }
    }

    /// Cargo finished a build in `proc`.
    pub(crate) fn finished(&mut self, proc: usize, now: Instant) {
        self.procs[proc].finished = Some(now);
    }

    /// `proc` ended: what it ran is down, and pages held for it are said.
    pub(crate) fn exited(&mut self, proc: usize, now: Instant) -> Vec<Out> {
        for t in &mut self.targets {
            if t.proc == proc {
                t.state = State::Down;
                t.held = false;
            }
        }
        self.release_held(now, None)
    }

    /// What `plain` (a line of `proc` without escapes) means.
    pub(crate) fn line(&mut self, proc: usize, plain: &str, now: Instant) -> Vec<Out> {
        let Some(framework) = self.procs[proc].framework else {
            return vec![Out::Fold];
        };
        let pass = |board: &Board, label: Option<String>| Out::Pass {
            label: label.unwrap_or_else(|| board.procs[proc].label.clone()),
            framework,
        };
        match classify(framework, plain) {
            Line::Built { secs } => {
                self.procs[proc].built = Some(secs);
                vec![Out::Fold]
            }
            Line::Serving { url } => {
                let addr = url
                    .strip_prefix("http://")
                    .map(|u| u.trim_end_matches('/'))
                    .and_then(socket);
                if let Some(t) = self.target_of(Kind::Page, proc, None) {
                    self.targets[t].url = Some(url);
                    self.targets[t].probing_only = false;
                    if addr.is_some() {
                        self.targets[t].addr = addr;
                    }
                    self.probe_from(t, now);
                    // serge says where `/v1` goes on the next line.
                    self.targets[t].next = now + Duration::from_millis(30);
                    vec![Out::Fold]
                } else {
                    vec![pass(self, None)]
                }
            }
            Line::Proxy { prefix, target } => {
                self.procs[proc].proxy = Some((prefix, target));
                vec![Out::Fold]
            }
            Line::WindowBuilding | Line::Watching => vec![Out::Fold],
            Line::WindowFailed(why) => {
                if let Some(t) = self.target_of(Kind::Window, proc, None) {
                    self.targets[t].counted = false;
                    self.targets[t].state = State::Down;
                }
                let mut e = self.event(proc, Mark::Fail, "Window could not start");
                e.extra.push(Detail::Kept(why));
                let mut out = vec![Out::Event(e)];
                out.extend(self.all_ready(now));
                out
            }
            Line::WindowKept(why) => {
                self.counts.failed_builds += 1;
                let mut e = self.event(proc, Mark::Fail, "Window rebuild failed");
                e.extra = vec![
                    Detail::Kept(why),
                    Detail::Hint("the window keeps the last build".into()),
                ];
                vec![Out::Event(e)]
            }
            Line::Rebuilt { secs, .. } => {
                self.counts.reloads += 1;
                let mut e = self.event(proc, Mark::Reload, "Page reloaded");
                e.extra.push(Detail::Spare(format!("rebuilt in {secs} s")));
                e.extra.extend(self.after_save(now));
                vec![Out::Event(e)]
            }
            Line::RebuildFailed(_) => {
                self.counts.failed_builds += 1;
                let mut e = self.event(proc, Mark::Fail, "Rebuild failed");
                e.extra = vec![
                    Detail::Hint("the page keeps the last build".into()),
                    Detail::Hint("save to retry".into()),
                ];
                vec![Out::Event(e)]
            }
            Line::WindowOpen(on) => {
                let Some(t) = self.target_of(Kind::Window, proc, None) else {
                    return vec![pass(self, None)];
                };
                let restarted = self.targets[t].ready_once;
                let mut out = Vec::new();
                let mut e = self.event(
                    proc,
                    if restarted { Mark::Reload } else { Mark::Ok },
                    if restarted {
                        "Window restarted"
                    } else {
                        "Window open"
                    },
                );
                e.extra.push(Detail::Spare(
                    match on.strip_prefix("GPU (").and_then(|r| r.strip_suffix(')')) {
                        Some(adapter) => format!("GPU {adapter}"),
                        None => on,
                    },
                ));
                if restarted {
                    e.extra.extend(self.after_save(now));
                } else {
                    e.extra.push(Detail::Kept(duration(now - self.t0)));
                }
                self.ready(t, now);
                out.push(Out::Event(e));
                out.extend(self.all_ready(now));
                out
            }
            Line::GpuUnavailable(why) => {
                let mut e = self.event(proc, Mark::Warn, "GPU surface unavailable");
                e.extra.push(Detail::Kept(why));
                vec![Out::Event(e)]
            }
            Line::Running { bin } => {
                let server = self.server_of(&bin);
                if let Some(t) = self.target_of(Kind::Server, proc, server) {
                    let restarting = self.targets[t].ready_once;
                    self.targets[t].restarting = restarting;
                    self.probe_from(t, now);
                    self.targets[t].ran = true;
                }
                vec![Out::Fold]
            }
            Line::CouldNotStart { bin, why } => {
                let server = self.server_of(&bin);
                let mut e = self.server_event(server, proc, Mark::Fail, "Server could not start");
                e.extra.push(Detail::Kept(why));
                vec![Out::Event(e)]
            }
            Line::MigrationsFailed(why) => {
                let mut e = self.server_event(None, proc, Mark::Fail, "Migrations failed");
                e.extra.push(Detail::Kept(why));
                vec![Out::Event(e)]
            }
            Line::FirstBuildFailed { bin } => {
                self.counts.failed_builds += 1;
                let server = self.server_of(&bin);
                let mut e = self.server_event(server, proc, Mark::Fail, "Build failed");
                e.extra
                    .push(Detail::Hint("it starts after the next save".into()));
                let mut out = vec![Out::Event(e)];
                let st = self.target_of(Kind::Server, proc, server);
                if st.is_some() {
                    out.extend(self.release_held(now, st));
                }
                out
            }
            Line::BuildFailed { bin } => {
                self.counts.failed_builds += 1;
                let server = self.server_of(&bin);
                let mut e = self.server_event(server, proc, Mark::Fail, "Build failed");
                e.extra
                    .push(Detail::Hint("the server keeps the last build".into()));
                vec![Out::Event(e)]
            }
            Line::Exited { bin, status } => {
                let server = self.server_of(&bin);
                if let Some(t) = self.target_of(Kind::Server, proc, server) {
                    self.targets[t].state = State::Down;
                }
                let text = if self.single {
                    "Server exited"
                } else {
                    "exited"
                };
                let mut e =
                    self.server_event(server, proc, Mark::Fail, &format!("{text} ({status})"));
                e.extra = vec![Detail::Hint("restarts after the next save".into())];
                let mut out = vec![Out::Event(e)];
                out.extend(self.release_held(now, None));
                if self
                    .in_use
                    .take()
                    .is_some_and(|at| now - at < Duration::from_secs(10))
                {
                    out.push(Out::Event(self.in_use_help(server)));
                }
                out
            }
            Line::CodegenFailed(what) => {
                let mut e = self.server_event(None, proc, Mark::Fail, "Codegen failed");
                e.extra.push(Detail::Kept(what));
                vec![Out::Event(e)]
            }
            Line::AddrInUse => {
                if framework == Framework::Orbic {
                    self.in_use = Some(now);
                }
                vec![pass(self, None)]
            }
            Line::Other => {
                // A line that names a server's binary is that server's.
                let label = (!self.single)
                    .then(|| {
                        self.servers.iter().find_map(|s| {
                            let bin = s.bin.as_deref()?;
                            plain.contains(&format!("`{bin}`")).then(|| s.label.clone())
                        })
                    })
                    .flatten();
                vec![pass(self, label)]
            }
        }
    }

    /// What to say when a server could not listen.
    fn in_use_help(&self, server: Option<usize>) -> Event {
        let text = match server.map(|s| &self.servers[s]) {
            Some(Server {
                label,
                moved_from: Some(from),
                var,
                addr: Some(addr),
                ..
            }) => format!(
                "hyve asked {label} to listen on {addr} ({var}) because {from} was taken; make it read {var}"
            ),
            Some(Server {
                moved_from: None,
                addr: Some(addr),
                ..
            }) => {
                let port = addr.port;
                let who = if cfg!(windows) {
                    format!("netstat -ano | findstr :{port}")
                } else {
                    format!("lsof -nP -iTCP:{port} -sTCP:LISTEN")
                };
                // The command is in backticks: the screen never breaks it.
                if checked(addr) {
                    format!(
                        "{addr} was taken after hyve started: `{who}` shows who; free it, then save"
                    )
                } else {
                    format!("{addr} is taken: `{who}` shows who; free it, then save")
                }
            }
            // A plan of earlier releases gives no server an address: a
            // `server-port` would change nothing there.
            _ if self.servers.is_empty() => {
                "a server could not listen: something else holds its address; free it, then save"
                    .into()
            }
            _ => "a server could not listen: give each server its own `server-port` under [package.metadata.hyve]".into(),
        };
        Event {
            framework: None,
            name: None,
            mark: Mark::Help,
            text,
            url: None,
            extra: Vec::new(),
            plain: None,
        }
    }

    /// `0.98 s after src/notes.rs`, when a file was saved in the last 10 s.
    fn after_save(&self, now: Instant) -> Option<Detail> {
        let (path, at) = newest(&self.watched)?;
        let age = SystemTime::now().duration_since(at).ok()?;
        if age > Duration::from_secs(10) {
            return None;
        }
        // `now` is when the line arrived; the walk took a moment more.
        let age = age.saturating_sub(Instant::now().saturating_duration_since(now));
        let shown = path.strip_prefix(&self.root).unwrap_or(&path);
        Some(Detail::Saved {
            took: duration(age),
            path: shown.display().to_string().replace('\\', "/"),
        })
    }

    fn ready(&mut self, t: usize, now: Instant) {
        let first = self.t0;
        let t = &mut self.targets[t];
        t.state = State::Ready;
        t.ready_once = true;
        t.answered_at = None;
        if t.first_ready.is_none() {
            t.first_ready = Some(now.saturating_duration_since(first));
        }
    }

    /// "Ready in", once every counted target is ready.
    fn all_ready(&mut self, now: Instant) -> Option<Out> {
        if self.announced.is_some() {
            return None;
        }
        let counted: Vec<&Target> = self.targets.iter().filter(|t| t.counted).collect();
        if counted.is_empty() || counted.iter().any(|t| t.state != State::Ready) {
            return None;
        }
        let elapsed = now.saturating_duration_since(self.t0);
        self.announced = Some(elapsed);
        Some(Out::Ready { elapsed })
    }

    /// The addresses to ask now.
    pub(crate) fn due(&mut self, now: Instant) -> Vec<(usize, SocketAddr)> {
        let mut due = Vec::new();
        for (i, t) in self.targets.iter_mut().enumerate() {
            // A page whose serge line was not recognised: asked on its
            // port a second after its build finished.
            if t.kind == Kind::Page
                && self.stream
                && t.state == State::Idle
                && t.url.is_none()
                && self.procs[t.proc]
                    .finished
                    .is_some_and(|f| now.saturating_duration_since(f) > Duration::from_secs(1))
            {
                t.state = State::Probing;
                t.probing_only = true;
                t.since = now;
                t.next = now;
            }
            if t.state == State::Probing && t.next <= now {
                if let Some(addr) = t.addr {
                    due.push((i, addr));
                }
            }
        }
        due
    }

    /// The address of `t` did not answer.
    pub(crate) fn missed(&mut self, t: usize, now: Instant) -> Vec<Out> {
        let target = &mut self.targets[t];
        target.next = now + interval(now.saturating_duration_since(target.since));
        target.answered_at = None;
        // Whoever answered before the start has gone: what answers from now
        // on is the server, and the session waits for it as for any.
        if target.stranger {
            target.stranger = false;
            target.counted = true;
        }
        // A server that never answers may not read its address.
        if target.kind == Kind::Server
            && self.stream
            && !target.warned
            && !target.ready_once
            && target.ran
            && now.saturating_duration_since(target.since) > Duration::from_secs(10)
        {
            target.warned = true;
            if let Some(s) = target.server {
                let Server {
                    label, var, addr, ..
                } = &self.servers[s];
                let addr = addr.as_ref().map(ToString::to_string).unwrap_or_default();
                return vec![Out::Event(Event {
                    framework: None,
                    name: None,
                    mark: Mark::Warn,
                    text: format!("{label}: nothing answers on {addr}; does it read {var}?"),
                    url: None,
                    extra: Vec::new(),
                    plain: None,
                })];
            }
        }
        Vec::new()
    }

    /// Something holds the address of `t` but took nothing (`Knock::Busy`).
    /// Whoever held it before the start is still there, so the server is not
    /// asked again until orbic starts it again; any other target is asked
    /// again as when nothing answered.
    pub(crate) fn busy(&mut self, t: usize, now: Instant) -> Vec<Out> {
        if self.targets[t].stranger {
            self.answered(t, now)
        } else {
            self.missed(t, now)
        }
    }

    /// The address of `t` answered.
    pub(crate) fn answered(&mut self, t: usize, now: Instant) -> Vec<Out> {
        if self.targets[t].state != State::Probing {
            return Vec::new();
        }
        // Whoever answered before the start still does: the server is not
        // asked again until orbic starts it again.
        if self.targets[t].stranger {
            self.targets[t].state = State::Idle;
            return Vec::new();
        }
        // Found by its port alone: give serge's own line a moment.
        if self.targets[t].probing_only {
            let at = *self.targets[t].answered_at.get_or_insert(now);
            if now.saturating_duration_since(at) < Duration::from_millis(500) {
                self.targets[t].next = now + Duration::from_millis(100);
                return Vec::new();
            }
        }
        let target = self.targets[t].clone();
        let when = duration(now.saturating_duration_since(self.t0));
        let mut out = Vec::new();
        match target.kind {
            Kind::Page => {
                let waits = self.proxied_server(t).is_some_and(|st| {
                    let server = &self.targets[st];
                    server.counted && !matches!(server.state, State::Ready | State::Down)
                });
                if waits {
                    self.targets[t].held = true;
                } else {
                    out.push(Out::Event(self.page_event(t, now)));
                }
            }
            Kind::Server => {
                let url = target.url.clone().unwrap_or_default();
                if target.restarting {
                    self.counts.restarts += 1;
                    let mut e = self.server_event(
                        target.server,
                        target.proc,
                        Mark::Reload,
                        "Server restarted",
                    );
                    e.extra.extend(self.after_save(now));
                    e.plain = Some(format!("{} ready again at {url}", target.label));
                    out.push(Out::Event(e));
                } else {
                    let mut e = self.server_event(
                        target.server,
                        target.proc,
                        Mark::Ok,
                        "Server running on",
                    );
                    e.url = Some(url.clone());
                    e.extra.push(Detail::Kept(when.clone()));
                    e.plain = Some(format!("{} ready at {url} ({when})", target.label));
                    out.push(Out::Event(e));
                }
            }
            Kind::Window => {}
        }
        self.ready(t, now);
        self.targets[t].restarting = false;
        out.extend(self.release_held(now, None));
        out.extend(self.all_ready(now));
        out
    }

    /// "Page ready on" for page target `t`, timed `now`.
    fn page_event(&self, t: usize, now: Instant) -> Event {
        let target = &self.targets[t];
        let when = duration(now.saturating_duration_since(self.t0));
        let url = target
            .url
            .clone()
            .or_else(|| target.addr.map(|a| format!("http://{a}/")))
            .unwrap_or_default();
        let mut e = self.event(target.proc, Mark::Ok, "Page ready on");
        e.url = Some(url.clone());
        if let Some((prefix, to)) = &self.procs[target.proc].proxy {
            let to = self
                .proxied_server(t)
                .and_then(|st| self.targets[st].server)
                .filter(|_| !self.single)
                .map_or_else(|| to.clone(), |s| self.servers[s].label.clone());
            e.extra.push(Detail::Route {
                prefix: prefix.clone(),
                to,
            });
        }
        if target.probing_only && self.stream {
            e.extra.push(Detail::Spare("(probed)".into()));
        }
        e.extra.push(Detail::Kept(when.clone()));
        e.plain = Some(format!("{} ready at {url} ({when})", target.label));
        e
    }

    /// The server target page `t`'s `/v1` goes to, when it is one of the
    /// servers this session starts. `0.0.0.0:3000` and `127.0.0.1:3000`
    /// are the same server to a page on this machine.
    fn proxied_server(&self, t: usize) -> Option<usize> {
        let (_, to) = self.procs[self.targets[t].proc].proxy.as_ref()?;
        let place = |text: &str| {
            text.parse::<SocketAddr>()
                .map_or_else(|_| text.to_owned(), |a| near(a).to_string())
        };
        self.targets.iter().position(|st| {
            st.kind == Kind::Server
                && st.server.is_some_and(|s| {
                    self.servers[s]
                        .addr
                        .as_ref()
                        .is_some_and(|a| place(&a.to_string()) == place(to))
                })
        })
    }

    /// The lines of pages held for their server, now that it answers, has
    /// stopped, or (`gave_up`) failed its first build: the page is said
    /// either way, so that its address is never missing.
    fn release_held(&mut self, now: Instant, gave_up: Option<usize>) -> Vec<Out> {
        let mut out = Vec::new();
        for t in 0..self.targets.len() {
            if !self.targets[t].held {
                continue;
            }
            let go = self.proxied_server(t).is_none_or(|st| {
                let server = &self.targets[st];
                gave_up == Some(st)
                    || !server.counted
                    || matches!(server.state, State::Ready | State::Down)
            });
            if go {
                self.targets[t].held = false;
                out.push(Out::Event(self.page_event(t, now)));
            }
        }
        out
    }

    /// Every address that answered, for `u`.
    pub(crate) fn addresses(&self) -> Vec<Event> {
        self.targets
            .iter()
            .filter(|t| t.state == State::Ready && t.kind != Kind::Window && !t.held)
            .filter_map(|t| {
                let url = t.url.clone()?;
                let (framework, text) = match t.kind {
                    Kind::Page => (Framework::Serge, "Page  "),
                    _ => (Framework::Orbic, "Server"),
                };
                Some(Event {
                    framework: Some(framework),
                    name: self.name(&t.label),
                    mark: Mark::Info,
                    text: text.into(),
                    url: Some(url),
                    extra: Vec::new(),
                    plain: None,
                })
            })
            .collect()
    }

    /// The pages that answered, for `o`.
    pub(crate) fn pages(&self) -> Vec<String> {
        self.targets
            .iter()
            .filter(|t| t.kind == Kind::Page && t.state == State::Ready)
            .filter_map(|t| t.url.clone())
            .collect()
    }

    /// "Ready in", if it was said.
    #[cfg(test)]
    fn announced(&self) -> Option<Duration> {
        self.announced
    }

    /// Each target's numbers.
    pub(crate) fn timings(&self) -> Vec<TargetTiming> {
        self.targets
            .iter()
            .map(|t| TargetTiming {
                label: t.label.clone(),
                kind: t.kind,
                url: t.url.clone(),
                ready: t.first_ready,
            })
            .collect()
    }

    /// The label of `proc`'s lines.
    pub(crate) fn label(&self, proc: usize) -> &str {
        self.procs.get(proc).map_or("hyve", |p| p.label.as_str())
    }

    /// The framework of `proc`.
    pub(crate) fn framework(&self, proc: usize) -> Option<Framework> {
        self.procs.get(proc).and_then(|p| p.framework)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dev::plan::{Addr, Proc};

    fn plan(single: bool) -> Plan {
        Plan {
            legacy: false,
            single,
            procs: vec![
                Proc {
                    framework: Framework::Orbic,
                    label: if single { "orbic" } else { "api" }.into(),
                    app: None,
                    args: Vec::new(),
                    env: Vec::new(),
                    page: None,
                    window: false,
                },
                Proc {
                    framework: Framework::Serge,
                    label: if single { "serge" } else { "web" }.into(),
                    app: Some("web".into()),
                    args: Vec::new(),
                    env: Vec::new(),
                    page: Some(18080),
                    window: true,
                },
            ],
            servers: vec![Server {
                package: "api".into(),
                bin: Some("api".into()),
                label: if single { "server" } else { "api" }.into(),
                addr: Some(Addr::local(13000)),
                var: "API_ADDR".into(),
                moved_from: None,
            }],
            notes: Vec::new(),
        }
    }

    fn events(out: &[Out]) -> Vec<String> {
        out.iter()
            .map(|o| match o {
                Out::Event(e) => format!(
                    "{:?} {}{}{}",
                    e.mark,
                    e.text,
                    e.url.as_ref().map(|u| format!(" {u}")).unwrap_or_default(),
                    if e.extra.is_empty() {
                        String::new()
                    } else {
                        let shown: Vec<String> = e.extra.iter().map(|d| d.show("→")).collect();
                        format!(" | {}", shown.join(" · "))
                    }
                ),
                Out::Ready { .. } => "READY".into(),
                Out::Fold => "fold".into(),
                Out::Pass { label, .. } => format!("pass {label}"),
            })
            .collect()
    }

    #[test]
    fn a_server_is_ready_when_it_answers_not_when_orbic_says_it_runs() {
        let t0 = Instant::now();
        let mut b = Board::new(&plan(false), t0, true, PathBuf::new(), Vec::new());
        b.spawned(0, t0);
        b.spawned(1, t0);
        assert_eq!(
            events(&b.line(0, "hyve-orbic: `api` is running", t0)),
            ["fold"]
        );
        let due = b.due(t0);
        assert_eq!(due.len(), 1, "only the server is asked: {due:?}");
        assert_eq!(due[0].1, SocketAddr::from(([127, 0, 0, 1], 13000)));
        assert!(b.missed(due[0].0, t0).is_empty());
        assert!(b.due(t0).is_empty(), "asked again 25 ms later");
        assert_eq!(b.due(t0 + Duration::from_millis(30)).len(), 1);
        let ready = b.answered(due[0].0, t0 + Duration::from_millis(520));
        assert_eq!(
            events(&ready),
            ["Ok Server running on http://127.0.0.1:13000 | 520 ms"]
        );
        // The page: serge's line, then a connection.
        let at = t0 + Duration::from_millis(600);
        assert_eq!(
            events(&b.line(1, "hyve-serge: built web in 0.4s", at)),
            ["fold"]
        );
        assert_eq!(
            events(&b.line(1, "hyve-serge: serving web at http://127.0.0.1:18080/", at)),
            ["fold"]
        );
        assert_eq!(
            events(&b.line(1, "hyve-serge: /v1/* → http://127.0.0.1:13000", at)),
            ["fold"]
        );
        assert!(b.due(at).is_empty(), "serge's next line first");
        let at = at + Duration::from_millis(30);
        let due = b.due(at);
        assert_eq!(due.len(), 1);
        let out = b.answered(due[0].0, at);
        assert_eq!(
            events(&out),
            ["Ok Page ready on http://127.0.0.1:18080/ | /v1 → api · 630 ms"]
        );
        // The window holds back "ready in" until it draws.
        let at = t0 + Duration::from_millis(2100);
        let out = b.line(1, "serge: rendering on the GPU (Apple M5 Pro (Metal))", at);
        assert_eq!(
            events(&out),
            [
                "Ok Window open | GPU Apple M5 Pro (Metal) · 2.10 s",
                "READY"
            ]
        );
        assert_eq!(b.announced(), Some(Duration::from_millis(2100)));
    }

    #[test]
    fn a_restart_after_ready_is_a_restart_and_an_exit_cancels_ready() {
        let t0 = Instant::now();
        let mut p = plan(true);
        p.procs[1].window = false;
        let mut b = Board::new(&p, t0, true, PathBuf::new(), Vec::new());
        b.spawned(0, t0);
        b.spawned(1, t0);
        let (s, _) = b.due(t0)[0];
        b.answered(s, t0);
        b.line(1, "hyve-serge: serving web at http://127.0.0.1:18080/", t0);
        let at = t0 + Duration::from_millis(30);
        let (page, _) = b.due(at)[0];
        assert_eq!(events(&b.answered(page, at))[1], "READY");
        let out = b.line(
            0,
            "hyve-orbic: `api` exited (exit status: 101); it starts again after the next source change",
            t0,
        );
        assert_eq!(
            events(&out),
            ["Fail Server exited (exit status: 101) | restarts after the next save"]
        );
        assert!(b.due(t0).is_empty(), "a server that is down is not asked");
        b.line(0, "hyve-orbic: `api` is running", t0);
        let (s, _) = b.due(t0)[0];
        assert_eq!(events(&b.answered(s, t0)), ["Reload Server restarted"]);
        assert_eq!(b.counts.restarts, 1);
        let out = b.line(1, "hyve-serge: rebuilt in 0.7s, reloading 1 page(s)", t0);
        assert_eq!(events(&out), ["Reload Page reloaded | rebuilt in 0.7 s"]);
        let out = b.line(
            1,
            "hyve-serge: rebuild failed (the page keeps the last build): the web build failed",
            t0,
        );
        assert_eq!(
            events(&out),
            ["Fail Rebuild failed | the page keeps the last build · save to retry"]
        );
        assert_eq!(
            b.counts,
            Counts {
                reloads: 1,
                restarts: 1,
                failed_builds: 1
            }
        );
    }

    #[test]
    fn a_taken_address_gets_help_on_the_next_exit() {
        let t0 = Instant::now();
        let mut b = Board::new(&plan(false), t0, true, PathBuf::new(), Vec::new());
        let out = b.line(
            0,
            "Error: Os { code: 48, kind: AddrInUse, message: \"Address already in use\" }",
            t0,
        );
        assert_eq!(events(&out), ["pass api"]);
        let out = b.line(
            0,
            "hyve-orbic: `api` exited (exit status: 1); it starts again after the next source change",
            t0,
        );
        let shown = events(&out);
        assert_eq!(
            shown[0],
            "Fail exited (exit status: 1) | restarts after the next save"
        );
        assert!(
            shown[1].starts_with("Help 127.0.0.1:13000 was taken after hyve started: `lsof "),
            "{shown:?}"
        );
        // An address hyve did not check before the start is only said to be
        // taken.
        let mut p = plan(false);
        p.servers[0].addr = Addr::parse("0.0.0.0:13000");
        let mut b = Board::new(&p, t0, true, PathBuf::new(), Vec::new());
        b.line(0, "Error: Os { code: 98, kind: AddrInUse }", t0);
        let out = b.line(
            0,
            "hyve-orbic: `api` exited (exit status: 1); it starts again after the next source change",
            t0,
        );
        let shown = events(&out);
        assert!(
            shown[1].starts_with("Help 0.0.0.0:13000 is taken: `"),
            "{shown:?}"
        );
        // The plan of earlier releases gives no address: no `server-port`
        // would help.
        let mut p = plan(false);
        p.legacy = true;
        p.servers.clear();
        let mut b = Board::new(&p, t0, true, PathBuf::new(), Vec::new());
        b.line(0, "Error: Os { code: 98, kind: AddrInUse }", t0);
        let out = b.line(
            0,
            "hyve-orbic: `api` exited (exit status: 1); it starts again after the next source change",
            t0,
        );
        let shown = events(&out);
        assert!(
            shown[1].starts_with("Help a server could not listen: something else holds"),
            "{shown:?}"
        );
    }

    #[test]
    fn a_server_on_every_address_is_asked_on_loopback() {
        let t0 = Instant::now();
        let mut p = plan(false);
        p.procs[1].window = false;
        p.servers[0].addr = Addr::parse("0.0.0.0:13000");
        let mut b = Board::new(&p, t0, true, PathBuf::new(), Vec::new());
        b.spawned(0, t0);
        b.spawned(1, t0);
        let due = b.due(t0);
        assert_eq!(due.len(), 1, "the server is asked: {due:?}");
        assert_eq!(due[0].1, SocketAddr::from(([127, 0, 0, 1], 13000)));
        let server = due[0].0;
        // The page alone does not make the session ready. Its line waits
        // for the server its `/v1` goes to (`0.0.0.0` there is loopback
        // here): an address shown is one whose calls work.
        b.line(1, "hyve-serge: serving web at http://127.0.0.1:18080/", t0);
        b.line(1, "hyve-serge: /v1/* → http://127.0.0.1:13000", t0);
        let at = t0 + Duration::from_millis(30);
        let (page, _) = b.due(at)[0];
        assert!(events(&b.answered(page, at)).is_empty());
        assert!(b.addresses().is_empty(), "`u` does not show it yet");
        let at = t0 + Duration::from_millis(400);
        assert_eq!(
            events(&b.answered(server, at)),
            [
                "Ok Server running on http://127.0.0.1:13000 | 400 ms",
                "Ok Page ready on http://127.0.0.1:18080/ | /v1 → api · 400 ms",
                "READY"
            ]
        );
        assert_eq!(
            socket("[::]:13000"),
            Some(SocketAddr::from((Ipv6Addr::LOCALHOST, 13000)))
        );
    }

    #[test]
    fn a_held_page_is_said_when_its_server_will_not_come() {
        let t0 = Instant::now();
        for how in ["first build", "orbic's exit line", "the stage's end"] {
            let mut p = plan(false);
            p.procs[1].window = false;
            let mut b = Board::new(&p, t0, true, PathBuf::new(), Vec::new());
            b.spawned(0, t0);
            b.spawned(1, t0);
            b.line(1, "hyve-serge: serving web at http://127.0.0.1:18080/", t0);
            b.line(1, "hyve-serge: /v1/* → http://127.0.0.1:13000", t0);
            let at = t0 + Duration::from_millis(30);
            let page = b
                .due(at)
                .into_iter()
                .find(|(_, a)| a.port() == 18080)
                .unwrap()
                .0;
            assert!(events(&b.answered(page, at)).is_empty(), "{how}: held");
            let at = t0 + Duration::from_millis(900);
            let out = match how {
                "first build" => b.line(
                    0,
                    "hyve-orbic: the build of `api` failed; it starts after the next source change",
                    at,
                ),
                "orbic's exit line" => b.line(
                    0,
                    "hyve-orbic: `api` exited (exit status: 1); it starts again after the next source change",
                    at,
                ),
                _ => b.exited(0, at),
            };
            assert!(
                events(&out)
                    .iter()
                    .any(|e| e == "Ok Page ready on http://127.0.0.1:18080/ | /v1 → api · 900 ms"),
                "{how}: {:?}",
                events(&out)
            );
        }
    }

    #[test]
    fn a_server_someone_else_answers_for_is_not_asked() {
        let t0 = Instant::now();
        // The plan checked a loopback address itself.
        assert!(unchecked(&plan(false)).is_empty());
        let mut p = plan(false);
        p.procs[1].window = false;
        p.servers[0].addr = Addr::parse("0.0.0.0:13000");
        assert_eq!(
            unchecked(&p),
            [(0, SocketAddr::from(([127, 0, 0, 1], 13000)))]
        );
        let mut b = Board::new(&p, t0, true, PathBuf::new(), Vec::new());
        b.taken_before_start(&[0]);
        b.spawned(0, t0);
        b.spawned(1, t0);
        assert!(b.due(t0).is_empty(), "not asked before orbic starts it");
        // orbic starts the server: one look, and the other one answers.
        b.line(0, "hyve-orbic: `api` is running", t0);
        let due = b.due(t0);
        assert_eq!(due.len(), 1, "{due:?}");
        let server = due[0].0;
        assert!(b.answered(server, t0).is_empty(), "no ✓ for the stranger");
        assert!(
            b.due(t0 + Duration::from_secs(1)).is_empty(),
            "the stranger is not asked again"
        );
        // The page alone makes the session ready, as with no address.
        b.line(1, "hyve-serge: serving web at http://127.0.0.1:18080/", t0);
        let at = t0 + Duration::from_millis(30);
        let due = b.due(at);
        assert_eq!(due.len(), 1, "{due:?}");
        assert_eq!(
            events(&b.answered(due[0].0, at)),
            ["Ok Page ready on http://127.0.0.1:18080/ | 30 ms", "READY"]
        );
        // The server's exit still says the address is taken, and by whom.
        b.line(0, "Error: Os { code: 48, kind: AddrInUse }", at);
        let shown = events(&b.line(
            0,
            "hyve-orbic: `api` exited (exit status: 1); it starts again after the next source change",
            at,
        ));
        assert!(
            shown[1].starts_with("Help 0.0.0.0:13000 is taken: `lsof "),
            "{shown:?}"
        );
        // The user frees the address and saves: orbic starts the server
        // again, nothing answers at first, then the server does.
        let at = t0 + Duration::from_secs(20);
        b.line(0, "hyve-orbic: `api` is running", at);
        assert_eq!(
            b.due(at),
            [(server, SocketAddr::from(([127, 0, 0, 1], 13000)))]
        );
        assert!(b.missed(server, at).is_empty());
        let at = at + Duration::from_millis(300);
        assert_eq!(b.due(at).len(), 1, "asked as usual");
        assert_eq!(
            events(&b.answered(server, at)),
            ["Ok Server running on http://127.0.0.1:13000 | 20.30 s"]
        );
        let listed: Vec<Option<String>> = b.addresses().into_iter().map(|e| e.url).collect();
        assert!(
            listed.contains(&Some("http://127.0.0.1:13000".into())),
            "u lists it: {listed:?}"
        );
    }

    #[test]
    fn a_stranger_that_takes_nothing_is_still_a_stranger() {
        let t0 = Instant::now();
        let mut p = plan(false);
        p.procs[1].window = false;
        p.servers[0].addr = Addr::parse("0.0.0.0:13000");
        assert!(!kept_taken(&p, 0), "nothing was found there");
        p.notes.push(Note::KeptTaken {
            addr: Addr::parse("0.0.0.0:13001").expect("an address"),
        });
        assert!(!kept_taken(&p, 0), "another address");
        p.notes.push(Note::KeptTaken {
            addr: Addr::parse("0.0.0.0:13000").expect("an address"),
        });
        assert!(kept_taken(&p, 0), "the plan found it taken");
        assert!(!kept_taken(&p, 1), "no such server");
        let mut b = Board::new(&p, t0, true, PathBuf::new(), Vec::new());
        b.taken_before_start(&[0]);
        b.spawned(0, t0);
        b.spawned(1, t0);
        // orbic starts the server: one look, and the other one's full queue
        // resets the connection. It is still there.
        b.line(0, "hyve-orbic: `api` is running", t0);
        let (server, _) = b.due(t0)[0];
        assert!(b.busy(server, t0).is_empty(), "no ✓ for the stranger");
        let later = t0 + Duration::from_secs(1);
        assert!(b.due(later).is_empty(), "the stranger is not asked again");
        assert!(
            b.answered(server, later).is_empty(),
            "a late answer is not the server's"
        );
        // It has gone by the next start: the connection is refused, and
        // the server is asked as usual.
        let at = t0 + Duration::from_secs(20);
        b.line(0, "hyve-orbic: `api` is running", at);
        assert_eq!(b.due(at).len(), 1);
        assert!(b.missed(server, at).is_empty());
        let at = at + Duration::from_millis(300);
        assert_eq!(b.due(at).len(), 1, "asked as usual");
        // A busy server of its own is asked again, as when nothing answers.
        assert!(b.busy(server, at).is_empty());
        let at = at + Duration::from_millis(300);
        assert_eq!(b.due(at).len(), 1, "asked again");
        assert_eq!(
            events(&b.answered(server, at)),
            ["Ok Server running on http://127.0.0.1:13000 | 20.60 s"]
        );
    }

    #[test]
    fn a_knock_tells_an_answer_from_nobody() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a free port");
        let addr = listener.local_addr().expect("its address");
        assert_eq!(knock(&addr, Duration::from_millis(500)), Knock::Answered);
        drop(listener);
        assert_eq!(knock(&addr, Duration::from_millis(500)), Knock::Nobody);
    }

    #[test]
    fn a_server_whose_stranger_left_before_it_started_holds_back_ready() {
        let t0 = Instant::now();
        let mut p = plan(false);
        p.procs[1].window = false;
        p.servers[0].addr = Addr::parse("0.0.0.0:13000");
        let mut b = Board::new(&p, t0, true, PathBuf::new(), Vec::new());
        b.taken_before_start(&[0]);
        b.spawned(0, t0);
        b.spawned(1, t0);
        // Whoever answered before the start (the last session's server,
        // after `r`) is gone by the time orbic starts this one.
        b.line(0, "hyve-orbic: `api` is running", t0);
        let (server, _) = b.due(t0)[0];
        assert!(b.missed(server, t0).is_empty());
        b.line(1, "hyve-serge: serving web at http://127.0.0.1:18080/", t0);
        let at = t0 + Duration::from_millis(30);
        let (page, _) = b.due(at)[0];
        assert_eq!(
            events(&b.answered(page, at)),
            ["Ok Page ready on http://127.0.0.1:18080/ | 30 ms"],
            "the session waits for the server"
        );
        let at = t0 + Duration::from_millis(400);
        assert_eq!(
            events(&b.answered(server, at)),
            [
                "Ok Server running on http://127.0.0.1:13000 | 400 ms",
                "READY"
            ]
        );
    }

    #[test]
    fn a_reworded_serving_line_is_probed_after_the_build() {
        let t0 = Instant::now();
        let mut p = plan(true);
        p.procs.remove(0);
        p.servers.clear();
        p.procs[0].window = false;
        let mut b = Board::new(&p, t0, true, PathBuf::new(), Vec::new());
        b.spawned(0, t0);
        assert_eq!(
            events(&b.line(0, "hyve-serge: listening on 18080", t0)),
            ["pass serge"]
        );
        assert!(
            b.due(t0 + Duration::from_secs(5)).is_empty(),
            "not before the build"
        );
        b.finished(0, t0);
        let at = t0 + Duration::from_millis(1100);
        let (page, _) = b.due(at)[0];
        assert!(
            b.answered(page, at).is_empty(),
            "serge's own line may still come"
        );
        let at = at + Duration::from_millis(600);
        let out = b.answered(page, at);
        assert_eq!(
            events(&out),
            [
                "Ok Page ready on http://127.0.0.1:18080/ | (probed) · 1.70 s",
                "READY"
            ]
        );
    }

    #[test]
    fn without_lines_only_addresses_count() {
        let t0 = Instant::now();
        let mut b = Board::new(&plan(false), t0, false, PathBuf::new(), Vec::new());
        b.spawned(0, t0);
        b.spawned(1, t0);
        let due = b.due(t0);
        assert_eq!(due.len(), 2, "the page and the server, at once");
        let out = b.answered(due[0].0, t0 + Duration::from_millis(410));
        let Out::Event(e) = &out[0] else { panic!() };
        assert_eq!(
            e.plain.as_deref(),
            Some("web ready at http://127.0.0.1:18080/ (410 ms)")
        );
        let out = b.answered(due[1].0, t0 + Duration::from_millis(524));
        let Out::Event(e) = &out[0] else { panic!() };
        assert_eq!(
            e.plain.as_deref(),
            Some("api ready at http://127.0.0.1:13000 (524 ms)")
        );
        assert_eq!(
            out[1],
            Out::Ready {
                elapsed: Duration::from_millis(524)
            }
        );
    }

    #[test]
    fn times_read_well() {
        assert_eq!(duration(Duration::from_millis(524)), "524 ms");
        assert_eq!(duration(Duration::from_millis(1420)), "1.42 s");
        assert_eq!(duration(Duration::from_secs(85)), "1m 25s");
        assert_eq!(uptime(Duration::from_secs(842)), "14m 02s");
        assert_eq!(uptime(Duration::from_secs(12)), "12s");
        assert_eq!(uptime(Duration::from_secs(3720)), "1h 02m");
        assert_eq!(
            interval(Duration::from_millis(10)),
            Duration::from_millis(25)
        );
        assert_eq!(interval(Duration::from_secs(3)), Duration::from_millis(100));
    }
}
