//! The screen of `hyve dev` (`docs/01-dx-and-dsl.md` §2, "`hyve dev`의
//! 화면"): what the stages print, drawn again by `hyve`.
//!
//! Cargo's progress lines are not stacked. They become one line at the
//! bottom that says which stage is working, on what, and for how long, and
//! it goes away when the work is done. Every other line is kept and shown
//! with the name of the stage it came from. Nothing is interpreted beyond
//! telling those two kinds apart.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, IsTerminal, Read};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use console::Term;

use crate::term::{accent, bold, dim, symbols};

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

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
const SPINNER_ASCII: [&str; 4] = ["-", "\\", "|", "/"];

enum Event {
    /// A line from a stage, or from `hyve` itself.
    Line {
        from: String,
        text: String,
    },
    /// A stage's output ended: it is not working on anything any more.
    Ended {
        from: String,
    },
    Close,
}

/// The screen: a thread that draws, and a way to send it lines.
pub(crate) struct Screen {
    lines: Sender<Event>,
    drawer: Option<JoinHandle<()>>,
    colour: bool,
}

impl Screen {
    /// Starts the screen when standard error is a terminal that can redraw
    /// a line. Otherwise there is none, and the stages write for themselves.
    pub(crate) fn start(title: &str) -> Option<Screen> {
        if !std::io::stderr().is_terminal() || std::env::var("TERM").is_ok_and(|t| t == "dumb") {
            return None;
        }
        let term = Term::stderr();
        let s = symbols();
        let _ = term.write_line(&format!(
            "{} {} {} {} {}",
            bold("hyve dev").for_stderr(),
            dim(s.dot).for_stderr(),
            bold(title).for_stderr(),
            dim(s.dot).for_stderr(),
            dim("Ctrl-C stops").for_stderr(),
        ));
        let _ = term.write_line("");
        let (lines, incoming) = mpsc::channel();
        let home = home();
        let drawer = std::thread::spawn(move || {
            let mut drawn = Drawn {
                term,
                home,
                working: HashMap::new(),
                status: false,
                frame: 0,
                blank: true,
            };
            loop {
                match incoming.recv_timeout(Duration::from_millis(90)) {
                    Ok(Event::Line { from, text }) => drawn.line(&from, &text),
                    Ok(Event::Ended { from }) => drawn.ended(&from),
                    Ok(Event::Close) | Err(RecvTimeoutError::Disconnected) => break,
                    Err(RecvTimeoutError::Timeout) => drawn.tick(),
                }
            }
            drawn.erase_status();
        });
        Some(Screen {
            lines,
            drawer: Some(drawer),
            colour: console::colors_enabled_stderr(),
        })
    }

    /// Makes `cmd` write to the screen instead of the terminal. Cargo keeps
    /// its colours, which it would drop for a pipe.
    pub(crate) fn pipe(&self, cmd: &mut Command) {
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

    /// Shows what `child` prints, as lines of `label`. The child was
    /// started from a command given to [`Screen::pipe`].
    pub(crate) fn attach(&self, label: &str, child: &mut Child) {
        if let Some(out) = child.stdout.take() {
            self.read(label, out);
        }
        if let Some(err) = child.stderr.take() {
            self.read(label, err);
        }
    }

    fn read(&self, label: &str, stream: impl Read + Send + 'static) {
        let (lines, from) = (self.lines.clone(), label.to_owned());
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
                let sent = lines.send(Event::Line {
                    from: from.clone(),
                    text: text.to_owned(),
                });
                if sent.is_err() {
                    return;
                }
            }
            let _ = lines.send(Event::Ended { from });
        });
    }

    /// A line of `hyve`'s own.
    pub(crate) fn say(&self, text: &str) {
        let _ = self.lines.send(Event::Line {
            from: "hyve".into(),
            text: text.to_owned(),
        });
    }

    /// Draws what is left and takes the status line away.
    pub(crate) fn finish(mut self) {
        // Lines the stages wrote just before they ended are still on their
        // way through the reader threads.
        std::thread::sleep(Duration::from_millis(60));
        let _ = self.lines.send(Event::Close);
        if let Some(drawer) = self.drawer.take() {
            let _ = drawer.join();
        }
    }
}

/// What the drawing thread keeps.
struct Drawn {
    term: Term,
    home: Option<String>,
    /// The stages that are building: what each last said, and since when.
    working: HashMap<String, (String, Instant, Instant)>,
    /// Whether the status line is on the screen (as the last line, with the
    /// cursor on the empty line below it).
    status: bool,
    frame: usize,
    /// Whether the last line shown was empty (and at the start, so that the
    /// screen does not open with one).
    blank: bool,
}

impl Drawn {
    fn line(&mut self, from: &str, text: &str) {
        let plain = strip_ansi(text);
        if let Some(progress) = progress(&plain) {
            match progress {
                Progress::Done => {
                    self.working.remove(from);
                }
                Progress::Working(what) => {
                    let now = Instant::now();
                    let since = self.working.get(from).map_or(now, |w| w.1);
                    self.working.insert(from.to_owned(), (what, since, now));
                }
            }
            self.draw_status();
            return;
        }
        // An empty line separates what a compiler says; a run of them is one.
        let blank = plain.trim().is_empty();
        if blank && self.blank {
            return;
        }
        self.blank = blank;
        // A build that failed prints no `Finished`; its error ends the work.
        if plain.trim_start().starts_with("error") {
            self.working.remove(from);
        }
        self.erase_status();
        let _ = self.term.write_line(&self.shown(from, text, &plain));
        self.draw_status();
    }

    /// The line as it is shown: the stage's name, then what it said.
    fn shown(&self, from: &str, text: &str, plain: &str) -> String {
        let s = symbols();
        let bar = if s.done == "*" { "|" } else { "│" };
        let gutter = format!("{:>5} {bar}", from);
        // A line with colours of its own (a compiler message) is left as
        // it is. A plain one is tidied: the tool's own name is in the
        // gutter already, the home folder is `~`, addresses stand out.
        let body = if plain.len() != text.len() {
            text.to_owned()
        } else {
            // The first line of the screen already says how to stop.
            let said = own_message(plain, from);
            let said = said.strip_suffix(" (Ctrl-C stops)").unwrap_or(said);
            let said = match &self.home {
                Some(home) => said.replace(home.as_str(), "~"),
                None => said.to_owned(),
            };
            highlight_addresses(&said)
        };
        format!("{} {body}", dim(gutter).for_stderr())
    }

    fn ended(&mut self, from: &str) {
        if self.working.remove(from).is_some() {
            self.draw_status();
        }
    }

    fn tick(&mut self) {
        if !self.working.is_empty() {
            self.frame += 1;
            self.draw_status();
        }
    }

    fn erase_status(&mut self) {
        if self.status {
            let _ = self.term.clear_last_lines(1);
            self.status = false;
        }
    }

    fn draw_status(&mut self) {
        self.erase_status();
        // The stage that spoke last.
        let Some((from, (what, since, _))) = self.working.iter().max_by_key(|(_, w)| w.2) else {
            return;
        };
        let s = symbols();
        let spin = if s.done == "*" {
            SPINNER_ASCII[self.frame % SPINNER_ASCII.len()]
        } else {
            SPINNER[self.frame % SPINNER.len()]
        };
        let others = self.working.len() - 1;
        let more = if others > 0 {
            format!(" (+{others})")
        } else {
            String::new()
        };
        let text = format!(
            "{from}{more} {} {what} {} {}",
            s.dot,
            s.dot,
            elapsed(since.elapsed())
        );
        // One line, never wrapped: a wrapped line could not be taken away.
        let width = usize::from(self.term.size().1).saturating_sub(4).max(20);
        let text = truncate(&text, width);
        let _ = self.term.write_line(&format!(
            "{} {}",
            accent(spin).for_stderr(),
            dim(text).for_stderr()
        ));
        self.status = true;
    }
}

enum Progress {
    /// Still at it: what the line said.
    Working(String),
    /// Cargo's `Finished`.
    Done,
}

/// Whether `plain` (no escapes) is a line of progress: Cargo's status
/// prefix, a verb right-aligned in twelve columns, or rustup's `info:`.
fn progress(plain: &str) -> Option<Progress> {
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
fn strip_ansi(text: &str) -> String {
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
/// it. `hyve-serge: serving …` from `serge` is `serving …`.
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

/// At most `width` characters of `text`, ending in `…` when cut.
fn truncate(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_owned();
    }
    let mut cut: String = text.chars().take(width.saturating_sub(1)).collect();
    cut.push('…');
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
        assert_eq!(truncate("abcdef", 6), "abcdef");
        assert_eq!(truncate("abcdefg", 6), "abcde…");
        assert_eq!(elapsed(Duration::from_secs(41)), "41s");
        assert_eq!(elapsed(Duration::from_secs(125)), "2m 05s");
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
}
