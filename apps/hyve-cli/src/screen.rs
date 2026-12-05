//! The screen of `hyve dev` (`docs/01-dx-and-dsl.md` §2, "`hyve dev`의
//! 화면"; design §E, §F.6–F.7, §F.12): what the stages print, drawn again
//! by `hyve`.
//!
//! On a terminal, Cargo's progress lines are not stacked: they become a few
//! rows at the bottom that say which stage is working, on what, and for how
//! long. The stage lines `hyve` knows (`board`) become event lines with a
//! badge — ✓ ready, ↻ reloaded, ✗ failed — and every other line is kept with
//! the name of the app or stage it came from. Without a terminal (or with
//! `--verbose`) the stages write for themselves, and `hyve` adds only what
//! its own probes confirmed: `hyve: web ready at …`, `hyve: ready in …`.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use console::{Style, Term};

use crate::brand::{self, Glyphs, Hue, Stream};
use crate::dev::board::{self, Board, Counts, Detail, Event, Knock, Mark, Out, TargetTiming};
use crate::dev::keys::Key;
use crate::dev::plan::{Framework, Plan};
use crate::term::{accent, dim};

/// The verbs Cargo right-aligns in its twelve-column status prefix while it
/// works. A line that starts with one is progress, not a result.
const CARGO_VERBS: [&str; 22] = [
    "Adding",
    "Blocking",
    "Building",
    "Checking",
    "Compiling",
    "Dirty",
    "Downgrading",
    "Downloaded",
    "Downloading",
    "Finished",
    "Fresh",
    "Ignored",
    "Installed",
    "Installing",
    "Locking",
    "Packaging",
    "Removing",
    "Replaced",
    "Replacing",
    "Updating",
    "Upgrading",
    "Verifying",
];

/// How many lines of one stream may wait for the screen. A stage that
/// prints faster than the screen draws then waits, as it would writing to
/// the terminal itself, and `hyve` holds no more than these.
const QUEUED: usize = 512;

/// How long the screen draws waiting lines before it asks the addresses
/// again and turns the spinner.
const DRAW_BUDGET: Duration = Duration::from_millis(20);

/// How long a line of `hyve`'s own waits for the session's layout. A step
/// that takes longer (a resolve on a slow network) says what it says while
/// it runs, in the layout there is.
const HOLD: Duration = Duration::from_secs(1);

/// Where a line comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Source {
    /// A stage process of a session (`r` starts a new one).
    Proc { session: u32, proc: usize },
    /// A job of `hyve`'s own (an install, the lockfile): its status row.
    Job(String),
}

/// Why the session ended, for the closing line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Closing {
    /// `q`.
    Quit,
    /// A signal: Ctrl-C, SIGTERM, SIGHUP.
    Signal,
    /// A stage ended, and with it the session.
    Ended,
    /// Something failed before or while starting.
    Failed,
}

/// What a session tells the screen about itself when it starts.
pub(crate) struct Begin {
    pub(crate) plan: Plan,
    pub(crate) t0: Instant,
    pub(crate) root: PathBuf,
    pub(crate) watched: Vec<PathBuf>,
    /// Where `--timings` writes, when asked.
    pub(crate) timings: Option<PathBuf>,
}

enum Msg {
    Begin {
        begin: Box<Begin>,
        session: u32,
        /// The plan's servers that something answered for before any stage
        /// started (`board::unchecked`).
        taken: Vec<usize>,
    },
    Line {
        from: Source,
        text: String,
        /// The stream's gate: taking the line leaves room in it.
        gate: Arc<Gate>,
    },
    Ended {
        from: Source,
    },
    Spawned {
        session: u32,
        proc: usize,
        at: Instant,
    },
    Exited {
        session: u32,
        proc: usize,
        status: String,
        success: bool,
        again: bool,
    },
    Say {
        mark: Mark,
        text: String,
    },
    /// A job of `hyve`'s own that prints nothing is at work: its status row.
    Working {
        job: String,
        what: String,
    },
    Done {
        job: String,
        text: String,
        elapsed: Duration,
    },
    Phase {
        name: &'static str,
        elapsed: Duration,
    },
    /// The plan a session will most likely have (`Screen::expect`).
    Expect(Box<Plan>),
    Key(Key),
    Stopping(usize),
    /// Nothing runs any more: the last session's targets go.
    Idle,
    Close(Closing),
}

/// The lines of one stream that the screen has not drawn yet, counted, so
/// that the thread that reads them waits while the screen is behind. Each
/// stream has its own: a stage that floods the screen does not hold back
/// the others.
struct Gate {
    queued: Mutex<usize>,
    room: Condvar,
    /// The screen is gone.
    gone: Arc<AtomicBool>,
}

impl Gate {
    fn new(gone: Arc<AtomicBool>) -> Gate {
        Gate {
            queued: Mutex::new(0),
            room: Condvar::new(),
            gone,
        }
    }

    /// Waits until one more line may wait; false once the screen is gone.
    fn enter(&self) -> bool {
        let mut queued = self.queued.lock().unwrap_or_else(PoisonError::into_inner);
        while *queued >= QUEUED {
            if self.gone.load(Ordering::SeqCst) {
                return false;
            }
            queued = self
                .room
                .wait_timeout(queued, Duration::from_millis(100))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        *queued += 1;
        true
    }

    /// The screen took a line.
    fn leave(&self) {
        let mut queued = self.queued.lock().unwrap_or_else(PoisonError::into_inner);
        *queued = queued.saturating_sub(1);
        self.room.notify_one();
    }
}

/// The screen: a thread that draws (or, without a terminal, probes and
/// says what answered), and a way to send it what happens.
pub(crate) struct Screen {
    tx: Sender<Msg>,
    /// The drawing thread ended: the streams stop waiting for it.
    gone: Arc<AtomicBool>,
    drawer: Option<JoinHandle<()>>,
    /// Lines are drawn here (a terminal), not written by the stages.
    tty: bool,
    colour: bool,
    session: u32,
}

/// Whether `hyve dev` draws: standard error is a terminal that can redraw
/// a line, and `--verbose` was not given.
pub(crate) fn drawable(verbose: bool) -> bool {
    !verbose && std::io::stderr().is_terminal() && !std::env::var("TERM").is_ok_and(|t| t == "dumb")
}

impl Screen {
    /// Starts the screen. On a terminal (`tty`) it draws the header now:
    /// the mark, the workspace's `title`, what runs (`parts`), and how to
    /// stop.
    pub(crate) fn start(tty: bool, title: &str, parts: &[String], keys: bool) -> Screen {
        let (tx, rx) = mpsc::channel();
        let header = Header {
            title: title.to_owned(),
            parts: parts.join(" + "),
            keys,
        };
        let colour = console::colors_enabled_stderr();
        let gone = Arc::new(AtomicBool::new(false));
        let ended = Arc::clone(&gone);
        let drawer = std::thread::spawn(move || {
            let mut ui = Ui::new(tty, header);
            if tty {
                ui.header();
            }
            ui.run(&rx);
            ended.store(true, Ordering::SeqCst);
        });
        Screen {
            tx,
            gone,
            drawer: Some(drawer),
            tty,
            colour,
            session: 0,
        }
    }

    /// Whether lines are drawn here.
    pub(crate) fn tty(&self) -> bool {
        self.tty
    }

    /// A session starts (again, after `r`): the screen forgets the last.
    /// No stage of it runs yet, so whatever listens now at a server address
    /// that `hyve` did not check is someone else's: the server is asked
    /// only once that one has gone (`Board::taken_before_start`). One the
    /// plan found taken is not asked again here: a listener that takes
    /// nothing may still hold the plan's connection, and reset this one.
    pub(crate) fn begin(&mut self, begin: Begin) -> u32 {
        self.session += 1;
        let taken = board::unchecked(&begin.plan)
            .into_iter()
            .filter(|(server, addr)| {
                board::kept_taken(&begin.plan, *server)
                    || board::knock(addr, Duration::from_millis(100)) != Knock::Nobody
            })
            .map(|(server, _)| server)
            .collect();
        let _ = self.tx.send(Msg::Begin {
            begin: Box::new(begin),
            session: self.session,
            taken,
        });
        self.session
    }

    /// Makes `cmd` write to the screen instead of the terminal. Cargo keeps
    /// its colours, which it would drop for a pipe.
    pub(crate) fn pipe(&self, cmd: &mut Command) {
        if !self.tty {
            return;
        }
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        if self.colour {
            cmd.env("CARGO_TERM_COLOR", "always");
        }
        // Cargo ends a build with a notice when a dependency uses something
        // a later Rust will reject. On this screen that is mostly about the
        // tools being installed, which nobody here can change. `cargo
        // report future-incompatibilities` still shows it.
        cmd.env("CARGO_FUTURE_INCOMPAT_REPORT_FREQUENCY", "never");
    }

    /// Shows what `child` prints, as lines from `from`. The child was
    /// started from a command given to [`Screen::pipe`].
    pub(crate) fn attach(&self, from: &Source, child: &mut Child) {
        attach(&self.tx, &self.gone, from, child);
    }

    /// A way for a job's thread to show what a child it started prints, as
    /// [`Screen::attach`] does (an install that starts after a download
    /// failed).
    pub(crate) fn attach_sender(&self) -> impl Fn(&Source, &mut Child) + Send + 'static {
        let (tx, gone) = (self.tx.clone(), Arc::clone(&self.gone));
        move |from: &Source, child: &mut Child| attach(&tx, &gone, from, child)
    }
}

/// Reads `child`'s output as lines from `from`, for the screen behind `tx`.
fn attach(tx: &Sender<Msg>, gone: &Arc<AtomicBool>, from: &Source, child: &mut Child) {
    if let Some(out) = child.stdout.take() {
        read(tx.clone(), gone, from.clone(), out);
    }
    if let Some(err) = child.stderr.take() {
        read(tx.clone(), gone, from.clone(), err);
    }
}

fn read(
    lines: Sender<Msg>,
    gone: &Arc<AtomicBool>,
    from: Source,
    stream: impl Read + Send + 'static,
) {
    let gate = Arc::new(Gate::new(Arc::clone(gone)));
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stream);
        let mut raw = Vec::new();
        loop {
            raw.clear();
            match reader.read_until(b'\n', &mut raw) {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
            let text = String::from_utf8_lossy(&raw);
            // A line redrawn in place ends in its last state.
            let text = text.trim_end_matches(['\n', '\r']);
            let text = text.rsplit('\r').next().unwrap_or(text);
            if !gate.enter() {
                return;
            }
            let sent = lines.send(Msg::Line {
                from: from.clone(),
                text: text.to_owned(),
                gate: Arc::clone(&gate),
            });
            if sent.is_err() {
                return;
            }
        }
        let _ = lines.send(Msg::Ended { from });
    });
}

impl Screen {
    /// A line of `hyve`'s own. Without a terminal it is written at once, as
    /// `hyve: <text>`, so that it comes before what follows it.
    pub(crate) fn say(&self, mark: Mark, text: &str) {
        if self.tty {
            let _ = self.tx.send(Msg::Say {
                mark,
                text: text.to_owned(),
            });
        } else {
            plain(text);
        }
    }

    /// A way for another thread (a job's) to say a line of `hyve`'s own, as
    /// [`Screen::say`] does.
    pub(crate) fn say_sender(&self) -> impl Fn(Mark, &str) + Send + 'static {
        let (tx, tty) = (self.tx.clone(), self.tty);
        move |mark: Mark, text: &str| {
            if tty {
                let _ = tx.send(Msg::Say {
                    mark,
                    text: text.to_owned(),
                });
            } else {
                plain(text);
            }
        }
    }

    /// A way for a job's thread that prints nothing of its own (a download)
    /// to show its status row: `Some(what)` while it works, `None` when it
    /// ends without [`Screen::done`]. Only on a terminal.
    pub(crate) fn row_sender(&self) -> impl Fn(&str, Option<&str>) + Send + 'static {
        let tx = self.tx.clone();
        move |job: &str, what: Option<&str>| {
            let _ = tx.send(match what {
                Some(what) => Msg::Working {
                    job: job.to_owned(),
                    what: what.to_owned(),
                },
                None => Msg::Ended {
                    from: Source::Job(job.to_owned()),
                },
            });
        }
    }

    /// A job of `hyve`'s own is done: `✓ <text>`.
    pub(crate) fn done(&self, job: &str, text: &str, elapsed: Duration) {
        let _ = self.tx.send(Msg::Done {
            job: job.to_owned(),
            text: text.to_owned(),
            elapsed,
        });
    }

    /// A way for another thread to say a job is done.
    pub(crate) fn done_sender(&self) -> impl Fn(&str, &str, Duration) + Send + 'static {
        let tx = self.tx.clone();
        move |job: &str, text: &str, elapsed: Duration| {
            let _ = tx.send(Msg::Done {
                job: job.to_owned(),
                text: text.to_owned(),
                elapsed,
            });
        }
    }

    /// How long a step before the stages took (`lock`, `tools`).
    pub(crate) fn phase(&self, name: &'static str, elapsed: Duration) {
        let _ = self.tx.send(Msg::Phase { name, elapsed });
    }

    pub(crate) fn spawned(&self, session: u32, proc: usize) {
        let _ = self.tx.send(Msg::Spawned {
            session,
            proc,
            at: Instant::now(),
        });
    }

    /// `proc` ended with `status`; `again` when it starts on the next save.
    pub(crate) fn exited(
        &self,
        session: u32,
        proc: usize,
        status: String,
        success: bool,
        again: bool,
    ) {
        let _ = self.tx.send(Msg::Exited {
            session,
            proc,
            status,
            success,
            again,
        });
    }

    /// The plan a session will most likely have, before its tools and
    /// ports are known: what `hyve` says meanwhile (a slow lockfile step's
    /// warnings) is drawn in the gutter its labels need.
    pub(crate) fn expect(&self, guess: &Plan) {
        if self.tty {
            let _ = self.tx.send(Msg::Expect(Box::new(guess.clone())));
        }
    }

    pub(crate) fn key(&self, key: Key) {
        let _ = self.tx.send(Msg::Key(key));
    }

    /// `stopping 3 processes…`.
    pub(crate) fn stopping(&self, n: usize) {
        let _ = self.tx.send(Msg::Stopping(n));
    }

    /// Nothing runs any more (a restart that could not start): `u` and `o`
    /// offer nothing of the last session.
    pub(crate) fn idle(&self) {
        let _ = self.tx.send(Msg::Idle);
    }

    /// Draws what is left, says why it ended, and takes the status rows
    /// away.
    pub(crate) fn finish(mut self, closing: Closing) {
        // Lines the stages wrote just before they ended are still on their
        // way through the reader threads.
        std::thread::sleep(Duration::from_millis(60));
        let _ = self.tx.send(Msg::Close(closing));
        if let Some(drawer) = self.drawer.take() {
            let _ = drawer.join();
        }
    }
}

/// `hyve: <text>` on standard error, in one write, never failing (the
/// terminal may be gone: SIGHUP).
fn plain(text: &str) {
    let _ = std::io::stderr().write_all(format!("hyve: {text}\n").as_bytes());
}

struct Header {
    title: String,
    parts: String,
    keys: bool,
}

/// A line of `hyve`'s own that waits for the session's layout.
enum Held {
    /// ` hyve │ text`.
    Said(Mark, String),
    /// ` HYVE ✓ Cargo.lock written`: a job is done.
    Done(Event),
    /// A line a job printed, other than its progress.
    Job { text: String, plain: String },
}

/// What the drawing thread keeps.
struct Ui {
    term: Term,
    tty: bool,
    /// The symbols drawn: Unicode, or ASCII where the terminal has no more.
    g: &'static Glyphs,
    /// `hyve`'s own lines said before the session's layout is known (at the
    /// start, and between stopping and starting again), each with when it
    /// came: the gutter is not settled yet. They are drawn in the order
    /// they came once it is, when the screen closes, or once the first has
    /// waited `HOLD`.
    held: Option<Vec<(Instant, Held)>>,
    /// The widest gutter drawn so far: no later one is narrower, so that
    /// the bars stay in one column down the screen.
    floor: usize,
    header: Header,
    home: Option<String>,
    board: Option<Board>,
    session: u32,
    /// Since when the whole `hyve dev` runs (for the closing line).
    up: Instant,
    /// Status rows: who is working, on what, since when, last word when.
    working: BTreeMap<String, (String, Instant, Instant)>,
    /// How many status rows are on the screen (as the last lines, with the
    /// cursor on the empty line below them).
    drawn: usize,
    frame: usize,
    last_tick: Instant,
    /// Whether the last line shown was empty (and at the start, so that the
    /// screen does not open with one).
    blank: bool,
    /// Gutter width: the longest label, at most 12.
    gutter: usize,
    /// Width of app and server names after a badge (0 in one package).
    names: usize,
    phases: Vec<(&'static str, Duration)>,
    jobs: Vec<(String, Duration)>,
    timings: Option<PathBuf>,
    /// The workspace root, to show paths under it short.
    root: PathBuf,
    counts: Counts,
    ready: Option<Duration>,
    timings_written: bool,
}

impl Ui {
    fn new(tty: bool, header: Header) -> Ui {
        Ui {
            term: Term::stderr(),
            tty,
            g: brand::glyphs(),
            held: tty.then(Vec::new),
            floor: 0,
            header,
            home: home(),
            board: None,
            session: 0,
            up: Instant::now(),
            working: BTreeMap::new(),
            drawn: 0,
            frame: 0,
            last_tick: Instant::now(),
            blank: true,
            gutter: 5,
            names: 0,
            phases: Vec::new(),
            jobs: Vec::new(),
            timings: None,
            root: PathBuf::new(),
            counts: Counts::default(),
            ready: None,
            timings_written: false,
        }
    }

    fn run(&mut self, rx: &mpsc::Receiver<Msg>) {
        loop {
            let probing = self.board.is_some();
            let wait = if probing {
                Duration::from_millis(25)
            } else {
                Duration::from_millis(90)
            };
            match rx.recv_timeout(wait) {
                Ok(Msg::Close(closing)) => {
                    self.close(closing);
                    break;
                }
                Ok(msg) => {
                    self.handle(msg);
                    // Everything that came meanwhile, before asking: a line
                    // can say more about the one before it. A stage that
                    // never stops printing still leaves time to ask.
                    let started = Instant::now();
                    let mut closed = None;
                    while started.elapsed() < DRAW_BUDGET {
                        let Ok(msg) = rx.try_recv() else { break };
                        if let Msg::Close(closing) = msg {
                            closed = Some(closing);
                            break;
                        }
                        self.handle(msg);
                    }
                    if let Some(closing) = closed {
                        self.close(closing);
                        break;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            self.probe();
            self.unhold_late(Instant::now());
            if self.last_tick.elapsed() >= Duration::from_millis(90) {
                self.last_tick = Instant::now();
                if !self.working.is_empty() {
                    self.frame += 1;
                    self.draw_status();
                }
            }
        }
        self.erase_status();
    }

    fn handle(&mut self, msg: Msg) {
        match msg {
            Msg::Begin {
                begin,
                session,
                taken,
            } => {
                if let Some(old) = self.board.take() {
                    self.counts = add(self.counts, old.counts);
                }
                self.working.retain(|k, _| !k.starts_with('\u{1}'));
                self.session = session;
                self.layout(&begin.plan);
                self.unhold();
                self.timings = begin.timings.clone();
                self.root = begin.root.clone();
                self.timings_written = false;
                self.phases.clear();
                self.jobs.clear();
                self.ready = None;
                let stream = self.tty;
                let mut board = Board::new(
                    &begin.plan,
                    begin.t0,
                    stream,
                    begin.root.clone(),
                    begin.watched.clone(),
                );
                board.taken_before_start(&taken);
                self.board = Some(board);
            }
            Msg::Line { from, text, gate } => {
                gate.leave();
                self.line(&from, &text);
            }
            Msg::Ended { from } => {
                if let Some(key) = self.status_key(&from) {
                    if self.working.remove(&key).is_some() {
                        self.draw_status();
                    }
                }
            }
            Msg::Spawned { session, proc, at } => {
                if session == self.session {
                    if let Some(b) = &mut self.board {
                        b.spawned(proc, at);
                    }
                }
            }
            Msg::Exited {
                session,
                proc,
                status,
                success,
                again,
            } => {
                if session != self.session {
                    return;
                }
                let Some(b) = &mut self.board else { return };
                let released = b.exited(proc, Instant::now());
                let label = b.label(proc).to_owned();
                let framework = b.framework(proc);
                if let Some(key) = self.status_key(&Source::Proc { session, proc }) {
                    self.working.remove(&key);
                }
                let how = if success { "ended" } else { "exited" };
                // The badge names serge. orbic's own end must not read as
                // its server's (`exited`, from orbic's line).
                let text = match framework {
                    Some(Framework::Serge) => format!("{how} ({status})"),
                    _ => format!(
                        "hyve-{} {how} ({status})",
                        framework.map_or("stage", Framework::name)
                    ),
                };
                let e = Event {
                    framework,
                    name: (self.names > 0).then_some(label),
                    mark: if success { Mark::Info } else { Mark::Fail },
                    text,
                    url: None,
                    extra: again
                        .then(|| Detail::Hint("starts again after the next save".to_owned()))
                        .into_iter()
                        .collect(),
                    plain: None,
                };
                self.show(vec![Out::Event(e)]);
                self.show(released);
            }
            Msg::Say { mark, text } => match &mut self.held {
                Some(held) => held.push((Instant::now(), Held::Said(mark, text))),
                None => self.say(mark, &text),
            },
            Msg::Working { job, what } => {
                if self.tty {
                    let now = Instant::now();
                    let since = self.working.get(&job).map_or(now, |w| w.1);
                    self.working.insert(job, (what, since, now));
                    self.draw_status();
                }
            }
            Msg::Done { job, text, elapsed } => {
                self.working.remove(&job);
                self.jobs.push((job, elapsed));
                // `Cargo.lock written · 538 packages`: the details are dim.
                let mut parts = text.split(" · ").map(str::to_owned);
                let text = parts.next().unwrap_or_default();
                let mut extra: Vec<Detail> = parts.map(Detail::Spare).collect();
                extra.push(Detail::Kept(board::duration(elapsed)));
                let e = Event {
                    framework: None,
                    name: None,
                    mark: Mark::Ok,
                    text,
                    url: None,
                    extra,
                    plain: None,
                };
                match &mut self.held {
                    Some(held) => {
                        held.push((Instant::now(), Held::Done(e)));
                        // Its status row goes now; its line, in its turn.
                        self.draw_status();
                    }
                    None => self.show(vec![Out::Event(e)]),
                }
            }
            Msg::Phase { name, elapsed } => self.phases.push((name, elapsed)),
            Msg::Expect(plan) => self.expect(&plan),
            Msg::Key(key) => self.key(key),
            Msg::Stopping(n) => {
                if self.tty {
                    self.working.clear();
                    self.erase_status();
                    let what = if n == 1 { "process" } else { "processes" };
                    self.write(&format!(
                        " {}",
                        dim(format!("stopping {n} {what}{}", self.g.ellipsis)).for_stderr()
                    ));
                    // A new session (`r`) may have other labels.
                    self.held.get_or_insert_with(Vec::new);
                }
            }
            Msg::Idle => {
                // The numbers first, while the board still has them.
                self.write_timings();
                if let Some(old) = self.board.take() {
                    self.counts = add(self.counts, old.counts);
                }
            }
            Msg::Close(_) => {}
        }
    }

    /// Widths from the session's plan: the gutter fits every label, and is
    /// no narrower than any drawn before (`floor`).
    fn layout(&mut self, plan: &Plan) {
        self.expect(plan);
        self.floor = self.gutter;
        self.names = if plan.single {
            0
        } else {
            plan.procs
                .iter()
                .filter_map(|p| p.app.as_deref())
                .chain(plan.servers.iter().map(|s| s.label.as_str()))
                .map(|n| n.chars().count())
                .max()
                .unwrap_or(0)
                .min(12)
        };
    }

    /// The gutter `plan`'s labels need, no narrower than `floor`: before its
    /// session starts, for what is said meanwhile, and then for the session.
    fn expect(&mut self, plan: &Plan) {
        let mut labels: Vec<&str> = plan.procs.iter().map(|p| p.label.as_str()).collect();
        labels.push("hyve");
        if !plan.single {
            labels.extend(plan.servers.iter().map(|s| s.label.as_str()));
        }
        self.gutter = labels
            .iter()
            .map(|l| l.chars().count())
            .max()
            .unwrap_or(4)
            .clamp(4, 12)
            .max(self.floor);
    }

    /// The status row a source speaks on.
    fn status_key(&self, from: &Source) -> Option<String> {
        match from {
            Source::Job(name) => Some(name.clone()),
            Source::Proc { session, proc } if *session == self.session => {
                // `\u{1}` keeps a stage's row apart from a job of the same
                // name, and lets a new session drop the old rows.
                Some(format!("\u{1}{}", self.board.as_ref()?.label(*proc)))
            }
            Source::Proc { .. } => None,
        }
    }

    fn line(&mut self, from: &Source, text: &str) {
        let plain_text = strip_ansi(text);
        if let Some(progress) = progress(&plain_text) {
            let Some(key) = self.status_key(from) else {
                return;
            };
            match progress {
                Progress::Done => {
                    self.working.remove(&key);
                    if let (Source::Proc { proc, .. }, Some(b)) = (from, &mut self.board) {
                        b.finished(*proc, Instant::now());
                    }
                }
                Progress::Working(what) => {
                    let now = Instant::now();
                    let since = self.working.get(&key).map_or(now, |w| w.1);
                    self.working.insert(key, (what, since, now));
                }
            }
            self.draw_status();
            return;
        }
        // A build that failed prints no `Finished`; its error ends the work.
        if plain_text.trim_start().starts_with("error") {
            if let Some(key) = self.status_key(from) {
                self.working.remove(&key);
            }
        }
        match from {
            Source::Job(_) => match &mut self.held {
                Some(held) => held.push((
                    Instant::now(),
                    Held::Job {
                        text: text.to_owned(),
                        plain: plain_text,
                    },
                )),
                None => self.pass("hyve", Hue::Honey, text, &plain_text),
            },
            Source::Proc { session, proc } => {
                if *session != self.session {
                    return;
                }
                let Some(b) = &mut self.board else { return };
                let out = b.line(*proc, &plain_text, Instant::now());
                for o in out {
                    match o {
                        Out::Pass { label, framework } => {
                            let hue = hue(framework);
                            // The stage's own name is in the gutter already.
                            let own = framework.name();
                            let tidy = own_message(&plain_text, own);
                            let shown = if tidy.len() == plain_text.len() {
                                text.to_owned()
                            } else {
                                tidy.to_owned()
                            };
                            let plain_shown = strip_ansi(&shown);
                            self.pass(&label, hue, &shown, &plain_shown);
                        }
                        other => self.show(vec![other]),
                    }
                }
            }
        }
    }

    /// A kept line: `label │ text`.
    fn pass(&mut self, label: &str, hue: Hue, text: &str, plain_text: &str) {
        if !self.tty {
            return;
        }
        // An empty line separates what a compiler says; a run of them is one.
        let blank = plain_text.trim().is_empty();
        if blank && self.blank {
            return;
        }
        self.blank = blank;
        for row in self.pass_rows(label, hue, text, plain_text, self.width()) {
            self.write(&row);
        }
    }

    /// A kept line in rows that fit `width`. A line with colours of its
    /// own (a compiler message) is left as it is. A plain one is tidied
    /// (the home folder is `~`, the screen says how to stop, addresses
    /// stand out) and broken at spaces, going on under itself.
    fn pass_rows(
        &self,
        label: &str,
        hue: Hue,
        text: &str,
        plain_text: &str,
        width: usize,
    ) -> Vec<String> {
        let gutter = self.gutter_for(label, hue);
        if plain_text.len() != text.len() {
            return vec![format!("{gutter} {text}")];
        }
        let said = plain_text
            .strip_suffix(" (Ctrl-C stops)")
            .unwrap_or(plain_text);
        let said = match &self.home {
            Some(home) => said.replace(home.as_str(), "~"),
            None => said.to_owned(),
        };
        // Indents and aligned columns (a backtrace, a log level padded to
        // its width, a table) mean something: only a line of single spaces
        // is folded, and the rest is left to the terminal.
        if said.starts_with([' ', '\t']) || said.contains("  ") || said.contains('\t') {
            return vec![format!("{gutter} {}", highlight_addresses(&said))];
        }
        let next = self.gutter_for("", hue);
        wrap(&said, room(width, visible(&gutter) + 1))
            .iter()
            .enumerate()
            .map(|(i, row)| {
                let lead = if i == 0 { &gutter } else { &next };
                format!("{lead} {}", highlight_addresses(row))
            })
            .collect()
    }

    fn gutter_for(&self, label: &str, hue: Hue) -> String {
        let label = truncate(label, self.gutter, self.g.ellipsis);
        let pad = " ".repeat(self.gutter.saturating_sub(label.chars().count()));
        format!(
            " {}{pad} {}",
            brand::paint(&label, hue, Stream::Stderr),
            dim(self.g.bar).for_stderr()
        )
    }

    fn say(&mut self, mark: Mark, text: &str) {
        if !self.tty {
            plain(text);
            return;
        }
        let rows = self.say_rows(mark, text, self.width());
        self.blank = false;
        for row in rows {
            self.write(&row);
        }
    }

    /// ` hyve │ ▲ text`, in rows that fit `width`: the text is broken at
    /// spaces and goes on under itself.
    fn say_rows(&self, mark: Mark, text: &str, width: usize) -> Vec<String> {
        let (sign, cells) = match mark {
            Mark::Warn => (
                format!(
                    "{} ",
                    Style::new().yellow().for_stderr().apply_to(self.g.problem)
                ),
                self.g.problem.chars().count() + 1,
            ),
            Mark::Fail => (
                format!(
                    "{} ",
                    Style::new()
                        .red()
                        .bold()
                        .for_stderr()
                        .apply_to(self.g.failed)
                ),
                self.g.failed.chars().count() + 1,
            ),
            Mark::Help => (
                format!(
                    "{} ",
                    Style::new().cyan().bold().for_stderr().apply_to("help:")
                ),
                "help: ".len(),
            ),
            _ => (String::new(), 0),
        };
        let first = format!("{} {sign}", self.gutter_for("hyve", Hue::Honey));
        let next = format!("{} {}", self.gutter_for("", Hue::Honey), " ".repeat(cells));
        let room = room(width, visible(&first));
        wrap(text, room)
            .iter()
            .enumerate()
            .map(|(i, row)| {
                let body = if cells == 0 {
                    highlight_addresses(row)
                } else {
                    row.clone()
                };
                if i == 0 {
                    format!("{first}{body}")
                } else {
                    format!("{next}{body}")
                }
            })
            .collect()
    }

    /// Draws the lines said before the layout was known.
    fn unhold(&mut self) {
        for (_, held) in self.held.take().unwrap_or_default() {
            match held {
                Held::Said(mark, text) => self.say(mark, &text),
                Held::Done(e) => self.show(vec![Out::Event(e)]),
                Held::Job { text, plain } => self.pass("hyve", Hue::Honey, &text, &plain),
            }
        }
    }

    /// Draws the held lines once the first has waited `HOLD` at `now`, in
    /// the gutter there is, and holds what comes after for the layout.
    fn unhold_late(&mut self, now: Instant) {
        let late = self
            .held
            .as_ref()
            .and_then(|held| held.first())
            .is_some_and(|(at, _)| now.saturating_duration_since(*at) >= HOLD);
        if late {
            self.unhold();
            self.held = Some(Vec::new());
            self.floor = self.gutter;
        }
    }

    fn show(&mut self, out: Vec<Out>) {
        for o in out {
            match o {
                Out::Fold => {}
                Out::Pass { .. } => {}
                Out::Event(e) => {
                    if self.tty
                        && e.framework.is_none()
                        && matches!(e.mark, Mark::Help | Mark::Warn)
                    {
                        // Advice of `hyve`'s own is said beside its name, as
                        // the notes before the start are.
                        self.say(e.mark, &e.text);
                    } else if self.tty {
                        let rows = self.event_rows(&e, self.width());
                        self.blank = false;
                        for row in rows {
                            self.write(&row);
                        }
                    } else if let Some(p) = &e.plain {
                        plain(p);
                    } else if e.mark == Mark::Help || e.mark == Mark::Warn {
                        // A server that could not listen is worth a line in
                        // a log too.
                        plain(&e.text);
                    }
                }
                Out::Ready { elapsed } => {
                    self.ready.get_or_insert(elapsed);
                    if self.tty {
                        let line = self.ready_line(elapsed, self.width());
                        self.write("");
                        self.write(&line);
                        self.write("");
                        self.blank = true;
                    } else {
                        plain(&format!("ready in {}", board::duration(elapsed)));
                    }
                    self.write_timings();
                }
            }
        }
    }

    /// ` SERGE  web  ✓ Page ready on http://…   /v1 → api · 0.35 s`, in rows
    /// that fit `width`. The text is broken at spaces and an address is
    /// never cut. The details shrink to stay on the line (the spare ones go,
    /// a saved path is shortened), and move to a row of their own rather
    /// than be lost.
    fn event_rows(&self, e: &Event, width: usize) -> Vec<String> {
        let g = self.g;
        let badge = match e.framework {
            Some(Framework::Orbic) => brand::badge("ORBIC", Hue::Violet, Stream::Stderr),
            Some(Framework::Serge) => brand::badge("SERGE", Hue::Teal, Stream::Stderr),
            None => brand::badge("HYVE", Hue::Honey, Stream::Stderr) + " ",
        };
        let name = if self.names > 0 {
            let n = e.name.as_deref().unwrap_or("");
            let n = truncate(n, self.names, g.ellipsis);
            let pad = " ".repeat(self.names.saturating_sub(n.chars().count()));
            let hue = match e.framework {
                Some(f) => hue(f),
                None => Hue::Honey,
            };
            format!(" {}{pad}", brand::paint(&n, hue, Stream::Stderr))
        } else {
            String::new()
        };
        let mark = match e.mark {
            Mark::Ok => Style::new()
                .green()
                .for_stderr()
                .apply_to(g.ready)
                .to_string(),
            Mark::Reload => brand::paint(g.reloaded, Hue::Teal, Stream::Stderr),
            Mark::Fail => Style::new()
                .red()
                .bold()
                .for_stderr()
                .apply_to(g.failed)
                .to_string(),
            Mark::Warn => Style::new()
                .yellow()
                .for_stderr()
                .apply_to(g.problem)
                .to_string(),
            Mark::Info => brand::paint(g.arrow, Hue::Honey, Stream::Stderr),
            Mark::Help => Style::new()
                .cyan()
                .bold()
                .for_stderr()
                .apply_to("help:")
                .to_string(),
        };
        let lead = format!(" {badge}{name} {mark} ");
        // Where fewer than `NARROW` cells are left after the lead, the text
        // goes on rows of its own under it, four cells in, rather than past
        // the edge of the terminal.
        let left = width.saturating_sub(visible(&lead) + 1);
        let url = e.url.as_ref().map_or(0, |u| u.chars().count());
        let below = left < NARROW || url > left;
        let (indent, room) = if below {
            (" ".repeat(4), room(width, 4))
        } else {
            (" ".repeat(visible(&lead)), room(width, visible(&lead)))
        };
        let style = |text: &str| match e.mark {
            Mark::Fail => Style::new().bold().for_stderr().apply_to(text).to_string(),
            _ => text.to_owned(),
        };
        // Each row: how many cells it takes, and how it is drawn.
        let mut rows: Vec<(usize, String)> = wrap(&e.text, room)
            .iter()
            .map(|r| (r.chars().count(), style(r)))
            .collect();
        if let Some(url) = &e.url {
            let cells = url.chars().count();
            let shown = accent(url).underlined().for_stderr().to_string();
            match rows.last_mut() {
                Some(last) if last.0 + 1 + cells <= room => {
                    last.0 += 1 + cells;
                    last.1 = format!("{} {shown}", last.1);
                }
                _ => rows.push((cells, shown)),
            }
        }
        let choices = self.shrink(&e.extra);
        // After an address the details stand apart; after text, a `·`.
        let (gap, dot) = if e.url.is_some() {
            ("   ", String::new())
        } else {
            (" ", format!("{} ", g.dot))
        };
        let last = rows.last().map_or(0, |r| r.0);
        let here = choices
            .iter()
            .find(|c| last + gap.len() + dot.chars().count() + c.chars().count() <= room);
        match (here, rows.last_mut()) {
            (Some(c), Some(row)) => {
                if !c.is_empty() {
                    row.1 = format!("{}{gap}{}", row.1, dim(format!("{dot}{c}")).for_stderr());
                }
            }
            _ => {
                let own = choices
                    .iter()
                    .find(|c| c.chars().count() <= room)
                    .map_or_else(
                        || wrap(choices.last().map_or("", String::as_str), room),
                        |c| vec![c.clone()],
                    );
                rows.extend(
                    own.into_iter()
                        .filter(|r| !r.is_empty())
                        .map(|r| (r.chars().count(), dim(r).for_stderr().to_string())),
                );
            }
        }
        let alone = below.then(|| lead.trim_end().to_owned());
        alone
            .into_iter()
            .chain(rows.into_iter().enumerate().map(|(i, (_, row))| {
                if i == 0 && !below {
                    format!("{lead}{row}")
                } else {
                    format!("{indent}{row}")
                }
            }))
            .collect()
    }

    /// `details` as shown, from all of them to the fewest: the spare ones go
    /// first, then a saved path is shortened from the left. A hint, a time
    /// and a reason always stay.
    fn shrink(&self, details: &[Detail]) -> Vec<String> {
        let g = self.g;
        let sep = format!(" {} ", g.dot);
        let join = |details: &[Detail]| {
            details
                .iter()
                .map(|d| d.show(g.to))
                .collect::<Vec<_>>()
                .join(&sep)
        };
        let mut kept = details.to_vec();
        let mut choices = vec![join(&kept)];
        while let Some(i) = kept
            .iter()
            .position(|d| matches!(d, Detail::Spare(_) | Detail::Route { .. }))
        {
            kept.remove(i);
            choices.push(join(&kept));
        }
        for parts in [2, 1] {
            let shorter: Vec<Detail> = kept
                .iter()
                .map(|d| match d {
                    Detail::Saved { took, path } => Detail::Saved {
                        took: took.clone(),
                        path: short_path(path, parts, g.ellipsis),
                    },
                    other => other.clone(),
                })
                .collect();
            choices.push(join(&shorter));
        }
        choices.dedup();
        choices
    }

    /// ` ⬢ hyve ready in 524 ms  ·  h help  o open  q quit`, within `width`:
    /// the keys go first, then where the time went.
    fn ready_line(&self, elapsed: Duration, width: usize) -> String {
        let g = self.g;
        let line = format!(
            " {} {} {}",
            brand::wordmark(Stream::Stderr),
            dim("ready in").for_stderr(),
            Style::new()
                .bold()
                .for_stderr()
                .apply_to(board::duration(elapsed))
        );
        // A first run: where the time went.
        let slow: Vec<String> = self
            .phases
            .iter()
            .filter(|(_, d)| *d >= Duration::from_secs(1))
            .map(|(n, d)| format!("{n} {}", board::duration(*d)))
            .collect();
        let spent = if slow.is_empty() {
            String::new()
        } else {
            let before: Duration = self.phases.iter().map(|(_, d)| *d).sum();
            let rest = elapsed.saturating_sub(before);
            format!(
                " {}",
                dim(format!(
                    "({} {} build + start {})",
                    slow.join(&format!(" {} ", g.dot)),
                    g.dot,
                    board::duration(rest)
                ))
                .for_stderr()
            )
        };
        let keys = if self.header.keys {
            format!(
                "{}  {} help  {} open  {} quit",
                g.dot,
                Style::new().bold().for_stderr().apply_to("h"),
                Style::new().bold().for_stderr().apply_to("o"),
                Style::new().bold().for_stderr().apply_to("q"),
            )
        } else {
            format!("{}  Ctrl-C stops", g.dot)
        };
        let keys = format!("  {}", dim(keys).for_stderr());
        first_fitting(
            [
                format!("{line}{spent}{keys}"),
                format!("{line}{spent}"),
                line,
            ],
            width,
        )
    }

    fn header(&mut self) {
        let line = self.header_line(self.width());
        let _ = self.term.write_line(&line);
        let _ = self.term.write_line("");
        self.blank = true;
    }

    /// ` ⬢ hyve dev · notes · web + api · h for keys`, within `width`: the
    /// hint goes first, then what runs.
    fn header_line(&self, width: usize) -> String {
        let g = self.g;
        let sep = format!(" {} ", g.dot);
        let start = format!(
            " {} {}",
            brand::wordmark(Stream::Stderr),
            Style::new().bold().for_stderr().apply_to("dev"),
        );
        let hint = if self.header.keys {
            "h for keys"
        } else {
            "Ctrl-C stops"
        };
        let title = self.header.title.as_str();
        let mut rest = vec![title];
        if !self.header.parts.is_empty() {
            rest.push(&self.header.parts);
        }
        let line = |rest: &[&str]| {
            format!(
                "{start} {}",
                dim(format!("{} {}", g.dot, rest.join(&sep))).for_stderr()
            )
        };
        let mut all = rest.clone();
        all.push(hint);
        let cut = truncate(title, room(width, visible(&start) + 3), g.ellipsis);
        first_fitting(
            [line(&all), line(&rest), line(&[title]), line(&[&cut])],
            width,
        )
    }

    fn key(&mut self, key: Key) {
        if !self.tty {
            return;
        }
        let g = self.g;
        match key {
            Key::Help => {
                self.say(Mark::Info, "keys");
                for row in self.key_rows(self.width()) {
                    self.write(&row);
                }
            }
            Key::Urls => {
                let events = self
                    .board
                    .as_ref()
                    .map(Board::addresses)
                    .unwrap_or_default();
                if events.is_empty() {
                    self.say(Mark::Info, "nothing answers yet");
                }
                let rows: Vec<String> = events
                    .iter()
                    .flat_map(|e| self.event_rows(e, self.width()))
                    .collect();
                for row in rows {
                    self.write(&row);
                }
            }
            Key::Open => {
                let pages = self.board.as_ref().map(Board::pages).unwrap_or_default();
                if pages.is_empty() {
                    self.say(Mark::Info, "no page is ready yet");
                }
                for url in pages {
                    open(&url);
                    self.say(Mark::Info, &format!("opening {url}"));
                }
            }
            Key::Clear => {
                self.erase_status();
                let _ = self.term.clear_screen();
                self.header();
                self.draw_status();
            }
            Key::Enter => {
                let up = board::uptime(self.up.elapsed());
                let clock = now_clock();
                let text = match clock {
                    Some(c) => format!("{c} {} up {up}", g.dot),
                    None => format!("up {up}"),
                };
                let rule = if g.mark.is_empty() { "-" } else { "─" };
                let width = self.width().clamp(20, 100);
                let left = rule.repeat(4);
                let right = rule.repeat(width.saturating_sub(text.chars().count() + 8));
                self.write(&format!(
                    " {}",
                    dim(format!("{left} {text} {right}")).for_stderr()
                ));
                self.blank = false;
            }
            Key::Restart | Key::Quit | Key::Gone => {}
        }
    }

    /// The keys, each with what it does, cut to `width`.
    fn key_rows(&self, width: usize) -> Vec<String> {
        let rows = [
            ("o", "open the page in the browser"),
            ("u", "show the addresses again"),
            ("r", "restart everything and read the workspace again"),
            ("c", "clear the screen"),
            ("q", "quit"),
            (
                if self.g.mark.is_empty() {
                    "Enter"
                } else {
                    "⏎"
                },
                "a divider with the time",
            ),
        ];
        // What a key does is broken at spaces and goes on under itself,
        // as hyve's own notes do; nothing is cut.
        let mut out = Vec::new();
        for (k, what) in rows {
            let start = format!(
                "{}   {}  ",
                self.gutter_for("", Hue::Honey),
                Style::new().bold().for_stderr().apply_to(k),
            );
            let lead = visible(&start);
            let under = format!(
                "{}{}",
                self.gutter_for("", Hue::Honey),
                " ".repeat(lead.saturating_sub(visible(&self.gutter_for("", Hue::Honey))))
            );
            for (i, row) in wrap(what, room(width, lead)).iter().enumerate() {
                let head = if i == 0 { &start } else { &under };
                out.push(format!("{head}{}", dim(row).for_stderr()));
            }
        }
        out
    }

    /// Says why it ended, and takes the status rows away.
    fn close(&mut self, closing: Closing) {
        self.unhold();
        // The numbers first, while the board still has them.
        self.write_timings();
        if let Some(b) = self.board.take() {
            self.counts = add(self.counts, b.counts);
        }
        let up = board::uptime(self.up.elapsed());
        if !self.tty {
            if closing == Closing::Signal || closing == Closing::Quit {
                plain(&format!("stopped after {up}"));
            }
            return;
        }
        if closing == Closing::Failed {
            self.erase_status();
            return;
        }
        let line = self.closing_line(&up, self.width());
        self.erase_status();
        let _ = self.term.write_line(&line);
    }

    /// ` ⬢ stopped · up 4m 12s · 9 reloads · 3 restarts`, within `width`:
    /// the counts go from the last.
    fn closing_line(&self, up: &str, width: usize) -> String {
        let g = self.g;
        let mut parts = vec![format!("stopped {} up {up}", g.dot)];
        let c = self.counts;
        for (n, one, many) in [
            (c.reloads, "reload", "reloads"),
            (c.restarts, "restart", "restarts"),
            (c.failed_builds, "failed build", "failed builds"),
        ] {
            if n > 0 {
                parts.push(format!("{n} {}", if n == 1 { one } else { many }));
            }
        }
        let mark = brand::paint(
            if g.mark.is_empty() { "hyve" } else { g.mark },
            Hue::Honey,
            Stream::Stderr,
        );
        let sep = format!(" {} ", g.dot);
        let lines: Vec<String> = (1..=parts.len())
            .rev()
            .map(|n| format!(" {mark} {}", dim(parts[..n].join(&sep)).for_stderr()))
            .collect();
        first_fitting(lines, width)
    }

    /// `--timings`: the numbers as JSON, and one line saying where.
    fn write_timings(&mut self) {
        if self.timings_written {
            return;
        }
        let Some(path) = self.timings.clone() else {
            return;
        };
        let targets: Vec<TargetTiming> =
            self.board.as_ref().map(Board::timings).unwrap_or_default();
        let json = crate::dev::timings::json(&crate::dev::timings::Timings {
            ready: self.ready,
            phases: &self.phases,
            jobs: &self.jobs,
            targets: &targets,
        });
        self.timings_written = true;
        let written = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&path, json));
        // The target folder may be named through a link (`/var` is
        // `/private/var` on macOS): both are compared as they really are.
        let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let shown = real(&path)
            .strip_prefix(real(&self.root))
            .map_or_else(|_| path.clone(), Path::to_path_buf)
            .display()
            .to_string();
        let summary = crate::dev::timings::summary(self.ready, &self.phases, &targets, self.g.dot);
        match written {
            Ok(()) => self.say(
                Mark::Info,
                &format!("timings {summary} {} {shown}", self.g.to),
            ),
            Err(e) => self.say(Mark::Warn, &format!("could not write {shown}: {e}")),
        }
    }

    /// The terminal's width.
    fn width(&self) -> usize {
        usize::from(self.term.size().1)
    }

    fn write(&mut self, line: &str) {
        if !self.tty {
            return;
        }
        self.erase_status();
        let _ = self.term.write_line(line);
        self.draw_status();
    }

    fn probe(&mut self) {
        let Some(b) = &mut self.board else { return };
        let now = Instant::now();
        let due = b.due(now);
        let mut out = Vec::new();
        for (t, addr) in due {
            let knock = board::knock(&addr, Duration::from_millis(200));
            let now = Instant::now();
            out.extend(match knock {
                Knock::Answered => b.answered(t, now),
                Knock::Busy => b.busy(t, now),
                Knock::Nobody => b.missed(t, now),
            });
        }
        if !out.is_empty() {
            self.show(out);
        }
    }

    fn erase_status(&mut self) {
        if self.drawn > 0 {
            let _ = self.term.clear_last_lines(self.drawn);
            self.drawn = 0;
        }
    }

    /// The status rows: one per stage or job at work, at most four.
    fn draw_status(&mut self) {
        if !self.tty {
            return;
        }
        self.erase_status();
        if self.working.is_empty() {
            return;
        }
        let g = self.g;
        let spin = g.spinner[self.frame % g.spinner.len()];
        let mut rows: Vec<(&String, &(String, Instant, Instant))> = self.working.iter().collect();
        rows.sort_by_key(|(_, w)| w.1);
        let width = usize::from(self.term.size().1).saturating_sub(2).max(20);
        let label_width = rows
            .iter()
            .map(|(k, _)| k.trim_start_matches('\u{1}').chars().count())
            .max()
            .unwrap_or(0)
            .min(24);
        let more = rows.len().saturating_sub(4);
        let mut lines = Vec::new();
        for (key, (what, since, _)) in rows.iter().take(4) {
            let label = truncate(key.trim_start_matches('\u{1}'), label_width, g.ellipsis);
            let pad = " ".repeat(label_width - label.chars().count());
            let took = since.elapsed();
            let text = if took >= Duration::from_secs(1) {
                format!("{label}{pad}  {what} {} {}", g.dot, elapsed(took))
            } else {
                format!("{label}{pad}  {what}")
            };
            let text = truncate(&text, width.saturating_sub(3), g.ellipsis);
            lines.push(format!(
                " {} {}",
                brand::paint(spin, Hue::Honey, Stream::Stderr),
                dim(text).for_stderr()
            ));
        }
        if more > 0 {
            lines.push(format!("   {}", dim(format!("+{more} more")).for_stderr()));
        }
        for l in &lines {
            let _ = self.term.write_line(l);
        }
        self.drawn = lines.len();
    }
}

fn add(a: Counts, b: Counts) -> Counts {
    Counts {
        reloads: a.reloads + b.reloads,
        restarts: a.restarts + b.restarts,
        failed_builds: a.failed_builds + b.failed_builds,
    }
}

fn hue(framework: Framework) -> Hue {
    match framework {
        Framework::Orbic => Hue::Violet,
        Framework::Serge => Hue::Teal,
    }
}

/// Opens `url` in the browser, detached, with nothing of its output.
fn open(url: &str) {
    let mut cmd = if cfg!(target_os = "macos") {
        Command::new("open")
    } else if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/c", "start", ""]);
        c
    } else {
        Command::new("xdg-open")
    };
    cmd.arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Ok(mut child) = cmd.spawn() {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

/// The local time, `14:02:11`, from `date` (std has no time zones).
fn now_clock() -> Option<String> {
    if cfg!(windows) {
        return None;
    }
    let out = Command::new("date")
        .arg("+%H:%M:%S")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (out.status.success() && !text.is_empty()).then_some(text)
}

/// How many cells `text` takes (escapes take none).
fn visible(text: &str) -> usize {
    strip_ansi(text).chars().count()
}

/// The fewest cells text is lined up in after a lead; with less, an event's
/// text goes on rows of its own under its lead.
const NARROW: usize = 16;

/// How many cells are left for text on a row of `width` after `used`. The
/// last column stays empty: a terminal that has written it may already have
/// moved to the next row. Never more than there is, so that no row runs
/// past the edge; never none.
fn room(width: usize, used: usize) -> usize {
    width.saturating_sub(used + 1).max(1)
}

/// The first of `lines` that fits a row of `width`, or the last.
fn first_fitting(lines: impl IntoIterator<Item = String>, width: usize) -> String {
    let mut last = String::new();
    for line in lines {
        if visible(&line) < width {
            return line;
        }
        last = line;
    }
    last
}

/// `text` in rows of at most `room` characters, broken at spaces. A span in
/// backticks or parentheses is never broken, nor is a word: a command or an
/// address copies whole. Nor is a time (`903 ms`). One longer than a row
/// gets a row of its own, and the terminal folds it.
fn wrap(text: &str, room: usize) -> Vec<String> {
    if text.chars().count() <= room {
        return vec![text.to_owned()];
    }
    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();
    let (mut depth, mut ticked) = (0usize, false);
    for c in text.chars() {
        match c {
            '`' => ticked = !ticked,
            '(' if !ticked => depth += 1,
            ')' if !ticked => depth = depth.saturating_sub(1),
            ' ' if depth == 0 && !ticked => {
                if !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
                continue;
            }
            _ => {}
        }
        word.push(c);
    }
    if depth > 0 || ticked {
        // A span left open has no end to keep it whole to.
        words.extend(word.split(' ').filter(|w| !w.is_empty()).map(str::to_owned));
    } else if !word.is_empty() {
        words.push(word);
    }
    let mut kept: Vec<String> = Vec::new();
    for w in words {
        match kept.last_mut() {
            Some(number)
                if (w == "ms" || w == "s") && number.ends_with(|c: char| c.is_ascii_digit()) =>
            {
                number.push(' ');
                number.push_str(&w);
            }
            _ => kept.push(w),
        }
    }
    let words = kept;
    let mut rows = Vec::new();
    let mut row = String::new();
    for w in words {
        if !row.is_empty() && row.chars().count() + 1 + w.chars().count() > room {
            rows.push(std::mem::take(&mut row));
        }
        if !row.is_empty() {
            row.push(' ');
        }
        row.push_str(&w);
    }
    rows.push(row);
    rows
}

/// `path` cut from the left to its last `parts` parts: `…/components/a.rs`,
/// then `a.rs`.
fn short_path(path: &str, parts: usize, ellipsis: &str) -> String {
    let all: Vec<&str> = path.split('/').collect();
    match parts {
        1 => all.last().copied().unwrap_or(path).to_owned(),
        n if all.len() > n => format!("{ellipsis}/{}", all[all.len() - n..].join("/")),
        _ => path.to_owned(),
    }
}

pub(crate) enum Progress {
    /// Still at it: what the line said.
    Working(String),
    /// Cargo's `Finished`.
    Done,
}

/// Whether `plain` (no escapes) is a line of progress: Cargo's status
/// prefix, a verb right-aligned in twelve columns, or rustup's `info:`.
pub(crate) fn progress(plain: &str) -> Option<Progress> {
    if let Some(info) = plain.strip_prefix("info: ") {
        return Some(Progress::Working(info.trim().to_owned()));
    }
    let (prefix, rest) = plain.split_at_checked(12)?;
    if !rest.starts_with(' ') || !prefix.starts_with(' ') {
        return None;
    }
    let verb = prefix.trim_start();
    if !CARGO_VERBS.contains(&verb) {
        return None;
    }
    Some(match verb {
        // `cargo install` ends with `Installed`, a build with `Finished`.
        "Finished" | "Installed" | "Replaced" => Progress::Done,
        // Two stages share one build folder, and one waits for the other.
        "Blocking" => Progress::Working("waiting for another build to finish".into()),
        _ => {
            // `Compiling my-app v0.1.0 (/a/long/path)`: the path is noise here.
            let what = rest.trim();
            let what = what.split_once(" (").map_or(what, |(name, _)| name);
            Progress::Working(format!("{} {what}", verb.to_lowercase()))
        }
    })
}

/// `text` without terminal escapes (colour and the like).
pub(crate) fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        match chars.peek() {
            // CSI: parameters, then one final byte.
            Some('[') => {
                chars.next();
                for c in chars.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&c) {
                        break;
                    }
                }
            }
            // OSC: up to BEL or ESC \.
            Some(']') => {
                chars.next();
                while let Some(c) = chars.next() {
                    if c == '\u{7}' {
                        break;
                    }
                    if c == '\u{1b}' {
                        chars.next();
                        break;
                    }
                }
            }
            _ => {
                chars.next();
            }
        }
    }
    out
}

/// A tool's message without the tool's own name in front: the gutter says
/// who. `hyve-serge: serving …` from `serge` is `serving …`.
fn own_message<'a>(plain: &'a str, from: &str) -> &'a str {
    for prefix in [format!("hyve-{from}: "), format!("{from}: ")] {
        if let Some(rest) = plain.strip_prefix(prefix.as_str()) {
            return rest;
        }
    }
    plain
}

/// `text` with its `http://` and `https://` addresses made to stand out.
fn highlight_addresses(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = [rest.find("http://"), rest.find("https://")]
        .into_iter()
        .flatten()
        .min()
    {
        let end = rest[at..]
            .find(|c: char| c.is_whitespace() || matches!(c, ')' | ',' | '`' | '"' | '\''))
            .map_or(rest.len(), |n| at + n);
        out.push_str(&rest[..at]);
        out.push_str(&accent(&rest[at..end]).underlined().for_stderr().to_string());
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// At most `width` characters of `text`, ending in `ellipsis` when cut.
fn truncate(text: &str, width: usize, ellipsis: &str) -> String {
    if text.chars().count() <= width {
        return text.to_owned();
    }
    let keep = width.saturating_sub(ellipsis.chars().count());
    let mut cut: String = text.chars().take(keep).collect();
    cut.push_str(ellipsis);
    cut
}

/// `41s`, `2m 05s`.
fn elapsed(d: Duration) -> String {
    let s = d.as_secs();
    if s < 60 {
        format!("{s}s")
    } else {
        format!("{}m {:02}s", s / 60, s % 60)
    }
}

/// The home folder, to show paths under it as `~`.
fn home() -> Option<String> {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var(var).ok().filter(|h| h.len() > 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn working(line: &str) -> Option<String> {
        match progress(line)? {
            Progress::Working(what) => Some(what),
            Progress::Done => Some("done".into()),
        }
    }

    #[test]
    fn cargo_status_lines_are_progress_and_nothing_else_is() {
        assert_eq!(
            working("   Compiling tokio v1.48.0").as_deref(),
            Some("compiling tokio v1.48.0")
        );
        assert_eq!(
            working("    Blocking waiting for file lock on build directory").as_deref(),
            Some("waiting for another build to finish")
        );
        assert_eq!(
            working("   Compiling my-app v0.1.0 (/home/me/my-app)").as_deref(),
            Some("compiling my-app v0.1.0")
        );
        assert_eq!(
            working("    Finished `dev` profile [unoptimized + debuginfo] target(s) in 9.86s")
                .as_deref(),
            Some("done")
        );
        assert_eq!(
            working("   Installed package `orbic-cli v0.1.2` (executable `hyve-orbic`)").as_deref(),
            Some("done")
        );
        assert_eq!(
            working("  Installing orbic-cli v0.1.2").as_deref(),
            Some("installing orbic-cli v0.1.2")
        );
        assert_eq!(
            working("info: downloading component 'rust-std' for 'wasm32-unknown-unknown'")
                .as_deref(),
            Some("downloading component 'rust-std' for 'wasm32-unknown-unknown'")
        );
        // Results, warnings, errors and what an app prints are kept.
        for kept in [
            "hyve-serge: serving my-app at http://127.0.0.1:8080/",
            "warning: unused variable: `x`",
            "error[E0308]: mismatched types",
            "error: could not compile `my-app` (lib) due to 1 previous error",
            "  --> src/lib.rs:3:5",
            "Compiling is what I do",
            "   Compiling",
            "my-app backend on http://127.0.0.1:3000/v1 (Ctrl-C stops)",
            "     Serving the page",
            "",
        ] {
            assert!(progress(kept).is_none(), "{kept:?}");
        }
    }

    #[test]
    fn escapes_are_taken_out() {
        assert_eq!(
            strip_ansi("\u{1b}[1m\u{1b}[32m   Compiling\u{1b}[0m serge v0.1.2"),
            "   Compiling serge v0.1.2"
        );
        assert_eq!(strip_ansi("a\u{1b}]8;;http://x\u{7}b"), "ab");
        assert_eq!(strip_ansi("plain"), "plain");
    }

    #[test]
    fn a_tools_own_name_is_left_to_the_gutter() {
        assert_eq!(own_message("hyve-serge: serving", "serge"), "serving");
        assert_eq!(own_message("hyve: installing", "hyve"), "installing");
        assert_eq!(
            own_message("hyve-orbic: running", "serge"),
            "hyve-orbic: running"
        );
        assert_eq!(own_message("my-app backend", "orbic"), "my-app backend");
    }

    #[test]
    fn long_lines_are_cut_and_times_read_well() {
        assert_eq!(truncate("abcdef", 6, "…"), "abcdef");
        assert_eq!(truncate("abcdefg", 6, "…"), "abcde…");
        assert_eq!(truncate("abcdefg", 6, "..."), "abc...");
        assert_eq!(elapsed(Duration::from_secs(41)), "41s");
        assert_eq!(elapsed(Duration::from_secs(125)), "2m 05s");
        assert_eq!(visible("\u{1b}[1mab\u{1b}[0m✓"), 3);
    }

    #[test]
    fn addresses_are_found_whole() {
        console::set_colors_enabled_stderr(false);
        assert_eq!(
            highlight_addresses("serving at http://127.0.0.1:8080/ (Ctrl-C stops)"),
            "serving at http://127.0.0.1:8080/ (Ctrl-C stops)"
        );
        assert_eq!(highlight_addresses("no address"), "no address");
    }

    /// A screen for a workspace of web and api, drawn without colour.
    fn ui(single: bool) -> Ui {
        console::set_colors_enabled_stderr(false);
        let mut ui = Ui::new(
            true,
            Header {
                title: "notes".into(),
                parts: "web + api".into(),
                keys: true,
            },
        );
        ui.g = brand::unicode_glyphs();
        let proc = |framework, label: &str, app: Option<&str>| crate::dev::plan::Proc {
            framework,
            label: label.into(),
            app: app.map(Into::into),
            args: Vec::new(),
            env: Vec::new(),
            page: None,
            window: false,
        };
        ui.layout(&Plan {
            single,
            procs: if single {
                vec![
                    proc(Framework::Orbic, "orbic", None),
                    proc(Framework::Serge, "serge", Some("notes")),
                ]
            } else {
                vec![
                    proc(Framework::Orbic, "api", None),
                    proc(Framework::Serge, "web", Some("web")),
                ]
            },
            ..Plan::default()
        });
        ui
    }

    fn event(
        framework: Framework,
        name: &str,
        mark: Mark,
        text: &str,
        extra: Vec<Detail>,
    ) -> Event {
        Event {
            framework: Some(framework),
            name: Some(name.into()),
            mark,
            text: text.into(),
            url: None,
            extra,
            plain: None,
        }
    }

    /// Every row is narrower than `width`.
    fn fits(rows: &[String], width: usize) {
        for row in rows {
            assert!(visible(row) < width, "{} cells: {row:?}", visible(row));
        }
    }

    #[test]
    fn labels_set_the_gutter_and_event_lines_keep_their_urls() {
        let mut ui = ui(false);
        let plan = Plan {
            single: false,
            procs: vec![crate::dev::plan::Proc {
                framework: Framework::Serge,
                label: "admin-console".into(),
                app: Some("admin-console".into()),
                args: Vec::new(),
                env: Vec::new(),
                page: Some(18081),
                window: false,
            }],
            ..Plan::default()
        };
        ui.layout(&plan);
        assert_eq!((ui.gutter, ui.names), (12, 12), "at most 12");
        let e = Event {
            framework: Some(Framework::Serge),
            name: Some("web".into()),
            mark: Mark::Ok,
            text: "Page ready on".into(),
            url: Some("http://127.0.0.1:18080/".into()),
            extra: vec![
                Detail::Route {
                    prefix: "/v1".into(),
                    to: "api".into(),
                },
                Detail::Kept("0.35 s".into()),
            ],
            plain: None,
        };
        let rows = ui.event_rows(&e, 120);
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert!(rows[0].starts_with(" [SERGE] web          "), "{rows:?}");
        assert!(
            rows[0].contains("http://127.0.0.1:18080/   /v1 → api · 0.35 s"),
            "{rows:?}"
        );
        let e = Event {
            framework: None,
            name: None,
            mark: Mark::Ok,
            text: "Cargo.lock written".into(),
            url: None,
            extra: vec![Detail::Kept("0.41 s".into())],
            plain: None,
        };
        let rows = ui.event_rows(&e, 120);
        assert!(rows[0].starts_with(" [HYVE] "), "{rows:?}");
        assert!(rows[0].ends_with("Cargo.lock written · 0.41 s"), "{rows:?}");
    }

    #[test]
    fn event_lines_fit_the_width_and_lose_nothing_that_matters() {
        let hint = || Detail::Hint("starts again after the next save".into());
        // A stage's exit keeps its hint at 80 columns, in both layouts.
        for single in [false, true] {
            let ui = ui(single);
            let e = event(
                Framework::Serge,
                "web",
                Mark::Fail,
                "exited (exit status: 101)",
                vec![hint()],
            );
            let rows = ui.event_rows(&e, 80);
            assert_eq!(rows.len(), 1, "{rows:?}");
            assert!(
                rows[0].ends_with("exited (exit status: 101) · starts again after the next save"),
                "{rows:?}"
            );
        }
        // Where it cannot stay on the line, it gets a row of its own, under
        // the text.
        let ui = ui(false);
        let e = event(
            Framework::Orbic,
            "api",
            Mark::Fail,
            "hyve-orbic exited (signal: 9 (SIGKILL))",
            vec![hint()],
        );
        let rows = ui.event_rows(&e, 80);
        fits(&rows, 80);
        assert_eq!(
            rows,
            [
                " [ORBIC] api ✗ hyve-orbic exited (signal: 9 (SIGKILL))",
                "               starts again after the next save"
            ]
        );
        // A reload keeps the time after the save: the spare detail goes,
        // then the path is shortened from the left.
        let saved = Detail::Saved {
            took: "298 ms".into(),
            path: "apps/web/src/components/notes_list.rs".into(),
        };
        let e = event(
            Framework::Serge,
            "web",
            Mark::Reload,
            "Page reloaded",
            vec![Detail::Spare("rebuilt in 0.3 s".into()), saved.clone()],
        );
        let rows = ui.event_rows(&e, 120);
        assert!(
            rows[0].ends_with(
                "Page reloaded · rebuilt in 0.3 s · 298 ms after apps/web/src/components/notes_list.rs"
            ),
            "{rows:?}"
        );
        let rows = ui.event_rows(&e, 80);
        assert_eq!(
            rows,
            [" [SERGE] web ↻ Page reloaded · 298 ms after …/components/notes_list.rs"]
        );
        let rows = ui.event_rows(&e, 60);
        assert_eq!(
            rows,
            [" [SERGE] web ↻ Page reloaded · 298 ms after notes_list.rs"]
        );
        // At 40 columns the time moves under the text.
        let rows = ui.event_rows(&e, 40);
        fits(&rows, 40);
        let under: Vec<&str> = rows[1..].iter().map(|r| r.trim()).collect();
        assert_eq!(under.join(" "), "298 ms after notes_list.rs");
        // Narrower than the lead and 16 cells, the text goes under the
        // lead, and no row runs past the edge or splits a time.
        let done = event(
            Framework::Orbic,
            "api",
            Mark::Ok,
            "Server restarted",
            vec![Detail::Kept("60 ms".into())],
        );
        // An address that does not fit after the lead goes under it too.
        let page = event(
            Framework::Serge,
            "web",
            Mark::Ok,
            "Page ready on",
            Vec::new(),
        );
        let page = Event {
            url: Some("http://127.0.0.1:62680/".into()),
            ..page
        };
        for width in 31..=40 {
            let rows = ui.event_rows(&page, width);
            fits(&rows, width);
        }
        for width in [20, 24, 30, 33] {
            for e in [&e, &done] {
                let rows = ui.event_rows(e, width);
                fits(&rows, width);
                assert!(
                    rows.iter().any(|r| r.contains("ms"))
                        && !rows.iter().any(|r| r.ends_with(" 60")),
                    "{rows:?}"
                );
            }
            if width < 32 {
                let rows = ui.event_rows(&done, width);
                assert_eq!(rows[0], " [ORBIC] api ✓", "{rows:?}");
                assert!(rows[1..].iter().all(|r| r.starts_with("    ")), "{rows:?}");
            }
        }
        // A help line is broken at spaces, never inside its command.
        let help = Event {
            framework: None,
            name: None,
            mark: Mark::Help,
            text: "127.0.0.1:13001 was taken after hyve started: `lsof -nP -iTCP:13001 -sTCP:LISTEN` shows who; free it, then save".into(),
            url: None,
            extra: Vec::new(),
            plain: None,
        };
        for width in [60, 80, 100] {
            let rows = ui.event_rows(&help, width);
            fits(&rows, width);
            assert!(
                rows.iter()
                    .any(|r| r.contains("`lsof -nP -iTCP:13001 -sTCP:LISTEN`")),
                "{rows:?}"
            );
        }
    }

    #[test]
    fn a_tools_plain_lines_fold_under_their_gutter() {
        let mut ui = ui(false);
        ui.home = None;
        let text = "notes api on http://127.0.0.1:13001/v1";
        for width in [20, 30, 34, 40] {
            let rows = ui.pass_rows("api", Hue::Violet, text, text, width);
            let plain: Vec<String> = rows.iter().map(|r| strip_ansi(r)).collect();
            let bar = plain[0].find('│');
            assert!(
                plain[0].starts_with(" api ") && plain[0].contains("│ notes"),
                "{width}: {plain:?}"
            );
            assert!(
                plain
                    .iter()
                    .any(|r| r.ends_with("│ http://127.0.0.1:13001/v1")),
                "{width}: the address is whole on its own row: {plain:?}"
            );
            for row in &plain[1..] {
                assert!(
                    row.trim_start().starts_with("│ ") && row.find('│') == bar,
                    "{width}: under the first row's bar: {plain:?}"
                );
            }
            if width >= 34 {
                fits(&rows, width);
            }
        }
        // Wide enough, it is one row as before.
        assert_eq!(ui.pass_rows("api", Hue::Violet, text, text, 100).len(), 1);
        // A line with colours of its own is left to the terminal.
        let red = "\x1b[31merror\x1b[0m: a long message from the compiler about types";
        let rows = ui.pass_rows("web", Hue::Teal, red, &strip_ansi(red), 30);
        assert_eq!(rows.len(), 1, "{rows:?}");
        // So are an indent and aligned columns, kept as they were.
        for spaced in [
            "    at notes_api::handler (src/main.rs:10) while serving GET /v1/notes",
            "INFO   notes_api::routes   GET /v1/notes   200   elapsed 12 ms",
            "level=info\tmsg=\"served GET /v1/notes in 12 ms from the cache\"",
        ] {
            let rows = ui.pass_rows("api", Hue::Violet, spaced, spaced, 40);
            assert_eq!(rows.len(), 1, "{rows:?}");
            assert!(strip_ansi(&rows[0]).ends_with(spaced), "{rows:?}");
        }
    }

    #[test]
    fn hyves_own_lines_fit_and_keep_commands_whole() {
        let ui = ui(false);
        // What `hyve dev` says when a server's port is taken.
        let note = "13001 is taken (lsof -nP -iTCP:13001 -sTCP:LISTEN shows who); api moves to 13002 for this session";
        for width in [80, 100] {
            let rows = ui.say_rows(Mark::Warn, note, width);
            fits(&rows, width);
            assert_eq!(rows.len(), 2, "{rows:?}");
            assert!(
                rows[0].starts_with(
                    " hyve │ ▲ 13001 is taken (lsof -nP -iTCP:13001 -sTCP:LISTEN shows who);"
                ),
                "{rows:?}"
            );
            assert!(
                rows[1].starts_with("      │   "),
                "under the text: {rows:?}"
            );
            let joined: Vec<&str> = rows
                .iter()
                .map(|r| {
                    r.split('│')
                        .nth(1)
                        .unwrap_or("")
                        .trim_start_matches([' ', '▲'])
                })
                .collect();
            assert_eq!(joined.join(" "), note);
        }
        // The help after a server could not listen, as the screen says it.
        let help = "127.0.0.1:13001 was taken after hyve started: `lsof -nP -iTCP:13001 -sTCP:LISTEN` shows who; free it, then save";
        for width in [60, 80, 100] {
            let rows = ui.say_rows(Mark::Help, help, width);
            fits(&rows, width);
            assert!(
                rows[0].starts_with(" hyve │ help: 127.0.0.1:13001"),
                "{rows:?}"
            );
            assert!(
                rows.iter()
                    .any(|r| r.contains("`lsof -nP -iTCP:13001 -sTCP:LISTEN`")),
                "{rows:?}"
            );
        }
        // Short enough: one row, as it was.
        assert_eq!(ui.say_rows(Mark::Info, "keys", 80), [" hyve │ keys"]);
        // A time is not broken over two rows.
        let timings = "timings ready 903 ms · lock 60 ms · tools 93 ms · web 628 ms · api 903 ms → target/hyve/dev-timings.json";
        for width in 40..=100 {
            let rows = ui.say_rows(Mark::Info, timings, width);
            assert!(
                rows.iter().all(|r| !r.ends_with(char::is_numeric)),
                "{width}: {rows:?}"
            );
        }
        // The header, the ready line, the keys and the closing line give up
        // what they can spare.
        let mut ui = ui;
        ui.phases = vec![("tools", Duration::from_secs(118))];
        ui.counts = Counts {
            reloads: 9,
            restarts: 3,
            failed_builds: 1,
        };
        for width in [40, 60, 80, 120] {
            let header = ui.header_line(width);
            let ready = ui.ready_line(Duration::from_secs(134), width);
            let closing = ui.closing_line("14m 02s", width);
            fits(&[header.clone(), ready.clone(), closing.clone()], width);
            let keys = ui.key_rows(width);
            fits(&keys, width);
            // Nothing is cut: every word of what a key does is there.
            let said = keys
                .iter()
                .map(|r| strip_ansi(r))
                .collect::<Vec<_>>()
                .join(" ");
            for word in ["browser", "workspace", "again", "time"] {
                assert!(
                    said.split_whitespace().any(|w| w == word),
                    "{width}: {keys:?}"
                );
            }
            assert!(header.contains("dev · notes"), "{header:?}");
            assert!(ready.contains("ready in 2m 14s"), "{ready:?}");
            assert!(closing.contains("stopped · up 14m 02s"), "{closing:?}");
        }
        assert!(
            ui.header_line(120)
                .ends_with("notes · web + api · h for keys")
        );
        let ready = ui.ready_line(Duration::from_secs(134), 80);
        assert!(
            ready.contains("(tools 1m 58s · build + start 16.00 s)"),
            "{ready:?}"
        );
        assert!(!ready.contains("q quit"), "{ready:?}");
        assert!(
            ui.closing_line("14m 02s", 120)
                .ends_with("9 reloads · 3 restarts · 1 failed build")
        );
    }

    #[test]
    fn ascii_terminals_get_nothing_beyond_ascii() {
        let mut ui = ui(false);
        ui.g = brand::ascii_glyphs();
        let e = Event {
            framework: Some(Framework::Serge),
            name: Some("web".into()),
            mark: Mark::Ok,
            text: "Page ready on".into(),
            url: Some("http://127.0.0.1:18080/".into()),
            extra: vec![
                Detail::Route {
                    prefix: "/v1".into(),
                    to: "api".into(),
                },
                Detail::Saved {
                    took: "298 ms".into(),
                    path: "apps/web/src/components/notes_list.rs".into(),
                },
            ],
            plain: None,
        };
        let mut drawn = Vec::new();
        for width in [40, 80, 120] {
            drawn.extend(ui.event_rows(&e, width));
            drawn.extend(ui.say_rows(
                Mark::Warn,
                "a note that is long enough to be broken into rows of its own",
                width,
            ));
            drawn.extend(ui.key_rows(width));
            drawn.push(ui.closing_line("1s", width));
        }
        drawn.push(ui.gutter_for("a-very-long-label", Hue::Honey));
        drawn.push(truncate("compiling proc-macro2 v1.0.95", 12, ui.g.ellipsis));
        drawn.push(format!(
            "{} {}",
            ui.g.to,
            short_path("a/b/c/d.rs", 2, ui.g.ellipsis)
        ));
        for row in &drawn {
            assert!(row.is_ascii(), "{row:?}");
        }
        let wide = ui.event_rows(&e, 120);
        assert!(
            wide[0].ends_with("/v1 -> api - 298 ms after apps/web/src/components/notes_list.rs"),
            "{wide:?}"
        );
    }

    #[test]
    fn a_closed_screen_names_every_target_in_the_timings() {
        use crate::dev::plan::{Addr, Proc, Server};
        let dir = std::env::temp_dir().join(format!("hyve-timings-{}", std::process::id()));
        let path = dir.join("dev-timings.json");
        let mut ui = Ui::new(
            false,
            Header {
                title: "notes".into(),
                parts: String::new(),
                keys: false,
            },
        );
        let proc = |framework, label: &str, page| Proc {
            framework,
            label: label.into(),
            app: Some(label.into()),
            args: Vec::new(),
            env: Vec::new(),
            page,
            window: false,
        };
        let plan = Plan {
            procs: vec![
                proc(Framework::Orbic, "api", None),
                proc(Framework::Serge, "web", Some(18080)),
            ],
            servers: vec![Server {
                package: "api".into(),
                bin: Some("api".into()),
                label: "api".into(),
                addr: Some(Addr::local(13000)),
                var: "API_ADDR".into(),
                moved_from: None,
            }],
            ..Plan::default()
        };
        let t0 = Instant::now();
        ui.handle(Msg::Begin {
            begin: Box::new(Begin {
                plan,
                t0,
                root: dir.clone(),
                watched: Vec::new(),
                timings: Some(path.clone()),
            }),
            session: 1,
            taken: Vec::new(),
        });
        // The page answers; the server never does.
        let b = ui.board.as_mut().unwrap();
        b.spawned(0, t0);
        b.spawned(1, t0);
        let at = t0 + Duration::from_millis(610);
        let page = b
            .due(at)
            .into_iter()
            .find(|(_, a)| a.port() == 18080)
            .unwrap()
            .0;
        b.answered(page, at);
        ui.close(Closing::Quit);
        let json = std::fs::read_to_string(&path).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(json.contains("\"ready_ms\": null,"), "{json}");
        assert!(
            json.contains("{\"label\": \"web\", \"kind\": \"page\", \"url\": \"http://127.0.0.1:18080/\", \"ready_ms\": 610}"),
            "{json}"
        );
        assert!(
            json.contains("{\"label\": \"api\", \"kind\": \"server\", \"url\": \"http://127.0.0.1:13000\", \"ready_ms\": null}"),
            "{json}"
        );
    }

    #[test]
    fn hyves_own_lines_wait_for_the_layout_in_the_order_they_came() {
        // At the start, as between stopping and starting again, the
        // layout is not settled.
        let mut ui = ui(false);
        ui.handle(Msg::Say {
            mark: Mark::Info,
            text: "restarting: reading the workspace again".into(),
        });
        ui.line(
            &Source::Job("Cargo.lock".into()),
            "warning: unused manifest key: package.colour",
        );
        ui.handle(Msg::Done {
            job: "Cargo.lock".into(),
            text: "Cargo.lock written · 4 packages".into(),
            elapsed: Duration::from_millis(61),
        });
        let held: Vec<&str> = ui
            .held
            .iter()
            .flatten()
            .map(|(_, h)| match h {
                Held::Said(_, text) => text.as_str(),
                Held::Done(e) => e.text.as_str(),
                Held::Job { plain, .. } => plain.as_str(),
            })
            .collect();
        assert_eq!(
            held,
            [
                "restarting: reading the workspace again",
                "warning: unused manifest key: package.colour",
                "Cargo.lock written"
            ]
        );
        // The job's time is kept at once.
        assert_eq!(
            ui.jobs,
            [("Cargo.lock".to_owned(), Duration::from_millis(61))]
        );
    }

    #[test]
    fn a_job_that_prints_nothing_has_a_row_until_it_ends() {
        // The download of `wasm-bindgen` (dev/tools.rs) says it is at work,
        // then ends with a done row, or without one when it fails or stops.
        let mut ui = ui(false);
        let job = "wasm-bindgen-cli 0.2.130";
        ui.handle(Msg::Working {
            job: job.into(),
            what: "downloading".into(),
        });
        assert_eq!(
            ui.working.get(job).map(|w| w.0.as_str()),
            Some("downloading")
        );
        ui.handle(Msg::Ended {
            from: Source::Job(job.into()),
        });
        assert!(ui.working.is_empty());
        ui.handle(Msg::Working {
            job: job.into(),
            what: "downloading".into(),
        });
        ui.handle(Msg::Done {
            job: job.into(),
            text: format!("{job} downloaded · SHA-256 matched"),
            elapsed: Duration::from_millis(640),
        });
        assert!(ui.working.is_empty());
        // Without a terminal there are no rows to draw.
        let mut plain = Ui::new(
            false,
            Header {
                title: "notes".into(),
                parts: "web".into(),
                keys: false,
            },
        );
        plain.handle(Msg::Working {
            job: job.into(),
            what: "downloading".into(),
        });
        assert!(plain.working.is_empty());
    }

    #[test]
    fn a_slow_step_says_its_lines_while_it_runs() {
        // At the start: the gutter is not settled.
        let mut ui = ui(false);
        ui.gutter = 5;
        ui.held = Some(Vec::new());
        ui.line(
            &Source::Job("Cargo.lock".into()),
            "warning: spurious network error (2 tries remaining)",
        );
        let came = Instant::now();
        ui.unhold_late(came);
        assert_eq!(ui.held.as_ref().map(Vec::len), Some(1), "held a moment");
        // The step goes on: the line is drawn, and what comes next waits
        // for the layout again.
        ui.unhold_late(came + HOLD);
        assert_eq!(ui.held.as_ref().map(Vec::len), Some(0), "drawn");
        ui.handle(Msg::Done {
            job: "Cargo.lock".into(),
            text: "Cargo.lock written · 4 packages".into(),
            elapsed: Duration::from_secs(4),
        });
        assert_eq!(ui.held.as_ref().map(Vec::len), Some(1), "held again");
        // The layout keeps the gutter the line was drawn with, so that the
        // bars line up: its labels alone would make it 4 wide. So does every
        // layout after it (`r`).
        ui.layout(&Plan::default());
        assert_eq!(ui.gutter, 5);
        ui.layout(&Plan::default());
        assert_eq!(ui.gutter, 5, "for the whole run");
    }

    /// Before a session's plan is known, the gutter is the one its likely
    /// plan needs; once lines were drawn in one, no later plan narrows it.
    #[test]
    fn the_gutter_comes_before_the_session_and_never_narrows() {
        let plan = |labels: &[&str]| Plan {
            procs: labels
                .iter()
                .map(|label| crate::dev::plan::Proc {
                    framework: Framework::Orbic,
                    label: (*label).into(),
                    app: None,
                    args: Vec::new(),
                    env: Vec::new(),
                    page: None,
                    window: false,
                })
                .collect(),
            ..Plan::default()
        };
        let header = || Header {
            title: "notes".into(),
            parts: String::new(),
            keys: true,
        };
        // Nothing is drawn yet: a plan of short labels makes it narrower.
        let mut ui = Ui::new(true, header());
        ui.expect(&plan(&["api", "web"]));
        assert_eq!(ui.gutter, 4);
        // A label wider than the first gutter (5) widens it before the
        // start, for what a slow lockfile step says meanwhile.
        let mut ui = Ui::new(true, header());
        ui.expect(&plan(&["backend", "web"]));
        assert_eq!(ui.gutter, 7);
        ui.layout(&plan(&["backend", "web"]));
        assert_eq!(ui.gutter, 7);
        // `r` into narrower labels keeps it.
        ui.expect(&plan(&["api", "web"]));
        ui.layout(&plan(&["api", "web"]));
        assert_eq!(ui.gutter, 7);
    }

    #[test]
    fn a_stream_waits_while_the_screen_is_behind() {
        let gone = Arc::new(AtomicBool::new(false));
        let gate = Arc::new(Gate::new(Arc::clone(&gone)));
        for _ in 0..QUEUED {
            assert!(gate.enter());
        }
        let (tx, rx) = mpsc::channel();
        let waiting = Arc::clone(&gate);
        std::thread::spawn(move || {
            let _ = tx.send(waiting.enter());
        });
        assert!(
            rx.recv_timeout(Duration::from_millis(150)).is_err(),
            "full: the reader waits"
        );
        gate.leave();
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok(true));
        // Once the screen is gone, a reader stops waiting.
        let (tx, rx) = mpsc::channel();
        let waiting = Arc::clone(&gate);
        std::thread::spawn(move || {
            let _ = tx.send(waiting.enter());
        });
        gone.store(true, Ordering::SeqCst);
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok(false));
    }
}
