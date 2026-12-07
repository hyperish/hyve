//! hyve's look: the mark, its colours and the glyphs every screen shares
//! (`docs/01-dx-and-dsl.md` §2, "터미널 출력").
//!
//! The mark is `⬢` (a hive cell) beside `hyve` in a honey gradient. The
//! frameworks have a colour each: serge teal, orbic violet. Meaning never
//! rides on colour alone: every coloured thing also has a word or a symbol,
//! and without colour (`NO_COLOR`, a pipe, `TERM=dumb`) a badge is
//! `[ORBIC]`.
//!
//! `console` writes 24-bit escapes whenever colour is on, so the depth is
//! chosen here: 24-bit where the terminal says it draws it, 256 colours where
//! `TERM` says so, otherwise the 16 basic ones.

use console::{Color, Style};

/// How many colours a stream can show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Depth {
    /// No colour: `NO_COLOR`, not a terminal, or `TERM=dumb`.
    None,
    /// The 16 basic colours.
    Basic,
    /// 256 colours (`TERM` names `256color`; Apple Terminal).
    Ansi256,
    /// 24-bit colour (`COLORTERM=truecolor`, Windows Terminal, iTerm2, …).
    True,
}

/// Which output a piece of text goes to: colour is decided per stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stream {
    Stdout,
    Stderr,
}

/// The colour depth of `stream`.
pub(crate) fn depth(stream: Stream) -> Depth {
    let enabled = match stream {
        Stream::Stdout => console::colors_enabled(),
        Stream::Stderr => console::colors_enabled_stderr(),
    };
    if !enabled {
        return Depth::None;
    }
    depth_from(
        std::env::var("COLORTERM").ok().as_deref(),
        std::env::var("TERM").ok().as_deref(),
        std::env::var("TERM_PROGRAM").ok().as_deref(),
        std::env::var_os("WT_SESSION").is_some(),
    )
}

/// The depth a terminal announces through its environment, with colour on.
pub(crate) fn depth_from(
    colorterm: Option<&str>,
    term: Option<&str>,
    term_program: Option<&str>,
    windows_terminal: bool,
) -> Depth {
    if matches!(colorterm, Some("truecolor" | "24bit"))
        || windows_terminal
        || matches!(
            term_program,
            Some("iTerm.app" | "WezTerm" | "vscode" | "ghostty")
        )
    {
        Depth::True
    } else if term.is_some_and(|t| t.contains("256color")) {
        Depth::Ansi256
    } else {
        Depth::Basic
    }
}

/// The colours of the brand, each at three depths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hue {
    /// Honey: the mark, the active question, the spinner, hyve's badge.
    Honey,
    /// serge: pages and windows.
    Teal,
    /// orbic: servers.
    Violet,
}

impl Hue {
    /// The colour at `depth`; `None` without colour.
    pub(crate) fn colour(self, depth: Depth) -> Option<Color> {
        let (rgb, ansi256, basic) = match self {
            Hue::Honey => ((255, 176, 32), 214, Color::Yellow),
            Hue::Teal => ((45, 212, 191), 44, Color::Cyan),
            Hue::Violet => ((167, 139, 250), 141, Color::Magenta),
        };
        match depth {
            Depth::None => None,
            Depth::Basic => Some(basic),
            Depth::Ansi256 => Some(Color::Color256(ansi256)),
            Depth::True => Some(Color::TrueColor(rgb.0, rgb.1, rgb.2)),
        }
    }
}

fn style_for(stream: Stream) -> Style {
    let style = Style::new();
    match stream {
        Stream::Stdout => style,
        Stream::Stderr => style.for_stderr(),
    }
}

/// `text` in `hue` on `stream` (plain without colour).
pub(crate) fn paint(text: &str, hue: Hue, stream: Stream) -> String {
    match hue.colour(depth(stream)) {
        Some(c) => style_for(stream).fg(c).apply_to(text).to_string(),
        None => text.to_owned(),
    }
}

/// A filled badge: ` ORBIC ` in black on the hue, bold. Without colour it is
/// `[ORBIC]`, the same width.
pub(crate) fn badge(label: &str, hue: Hue, stream: Stream) -> String {
    match hue.colour(depth(stream)) {
        Some(c) => style_for(stream)
            .fg(Color::Black)
            .bg(c)
            .bold()
            .apply_to(format!(" {label} "))
            .to_string(),
        None => format!("[{label}]"),
    }
}

/// The four stops of the wordmark's gradient, one per letter of `hyve`.
const GRADIENT: [((u8, u8, u8), u8); 4] = [
    ((255, 210, 74), 221),
    ((255, 181, 46), 214),
    ((255, 154, 31), 208),
    ((255, 122, 0), 202),
];

/// `⬢ hyve`: the mark in honey and the word in its gradient, bold. Without
/// colour it is `hyve` alone when the glyphs are ASCII, `⬢ hyve` otherwise.
pub(crate) fn wordmark(stream: Stream) -> String {
    let g = glyphs();
    let depth = depth(stream);
    let mark = if g.mark.is_empty() {
        String::new()
    } else {
        format!("{} ", paint(g.mark, Hue::Honey, stream))
    };
    let word: String = match depth {
        Depth::None => "hyve".into(),
        Depth::Basic => style_for(stream)
            .yellow()
            .bold()
            .apply_to("hyve")
            .to_string(),
        Depth::Ansi256 | Depth::True => "hyve"
            .chars()
            .zip(GRADIENT)
            .map(|(c, (rgb, n))| {
                let colour = if depth == Depth::True {
                    Color::TrueColor(rgb.0, rgb.1, rgb.2)
                } else {
                    Color::Color256(n)
                };
                style_for(stream).fg(colour).bold().apply_to(c).to_string()
            })
            .collect(),
    };
    format!("{mark}{word}")
}

/// The symbols every screen uses, with an ASCII set for terminals that
/// cannot draw the others ([`crate::term::unicode`]).
#[derive(Debug)]
pub(crate) struct Glyphs {
    /// The brand mark; empty in ASCII.
    pub(crate) mark: &'static str,
    pub(crate) rail_start: &'static str,
    pub(crate) rail: &'static str,
    pub(crate) rail_end: &'static str,
    /// The question being answered.
    pub(crate) active: &'static str,
    /// An answered question.
    pub(crate) answered: &'static str,
    /// A problem with the answer, or a warning.
    pub(crate) problem: &'static str,
    /// A cancelled question.
    pub(crate) cancelled: &'static str,
    pub(crate) radio_on: &'static str,
    pub(crate) radio_off: &'static str,
    pub(crate) check_on: &'static str,
    pub(crate) check_off: &'static str,
    pub(crate) pointer: &'static str,
    pub(crate) ready: &'static str,
    pub(crate) reloaded: &'static str,
    pub(crate) failed: &'static str,
    pub(crate) arrow: &'static str,
    pub(crate) dot: &'static str,
    /// The label gutter's bar on the dev screen.
    pub(crate) bar: &'static str,
    pub(crate) spinner: &'static [&'static str],
    /// The keys that move through a list, in a hint.
    pub(crate) arrows: &'static str,
    /// Where text was cut to fit.
    pub(crate) ellipsis: &'static str,
    /// A line taken out, in a list of changes (`− "apps/admin"`).
    pub(crate) minus: &'static str,
    /// Between where something is and where it goes (`/v1 → api`); the
    /// smaller arrow beside [`Glyphs::arrow`]'s `➜`.
    pub(crate) to: &'static str,
}

const UNICODE: Glyphs = Glyphs {
    mark: "⬢",
    rail_start: "┌",
    rail: "│",
    rail_end: "└",
    active: "◆",
    answered: "◇",
    problem: "▲",
    cancelled: "■",
    radio_on: "●",
    radio_off: "○",
    check_on: "◼",
    check_off: "◻",
    pointer: "›",
    ready: "✓",
    reloaded: "↻",
    failed: "✗",
    arrow: "➜",
    dot: "·",
    bar: "│",
    spinner: &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"],
    arrows: "↑↓",
    ellipsis: "…",
    minus: "−",
    to: "→",
};

const ASCII: Glyphs = Glyphs {
    mark: "",
    rail_start: "+",
    rail: "|",
    rail_end: "+",
    active: "*",
    answered: "o",
    problem: "!",
    cancelled: "x",
    radio_on: "(*)",
    radio_off: "( )",
    check_on: "[x]",
    check_off: "[ ]",
    pointer: ">",
    ready: "ok",
    reloaded: "~",
    failed: "x",
    arrow: "->",
    dot: "-",
    bar: "|",
    spinner: &["-", "\\", "|", "/"],
    arrows: "up/down",
    ellipsis: "...",
    minus: "-",
    to: "->",
};

/// The glyphs for this terminal.
pub(crate) fn glyphs() -> &'static Glyphs {
    if crate::term::unicode() {
        &UNICODE
    } else {
        &ASCII
    }
}

/// The ASCII set, for tests and for callers that must not draw beyond it.
#[cfg(test)]
pub(crate) fn ascii_glyphs() -> &'static Glyphs {
    &ASCII
}

/// The full set, for tests that must not depend on the terminal.
#[cfg(test)]
pub(crate) fn unicode_glyphs() -> &'static Glyphs {
    &UNICODE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_depth_follows_what_the_terminal_announces() {
        assert_eq!(
            depth_from(Some("truecolor"), None, None, false),
            Depth::True
        );
        assert_eq!(depth_from(None, None, None, true), Depth::True);
        assert_eq!(
            depth_from(None, None, Some("iTerm.app"), false),
            Depth::True
        );
        assert_eq!(
            depth_from(None, Some("xterm-256color"), Some("Apple_Terminal"), false),
            Depth::Ansi256
        );
        assert_eq!(depth_from(None, Some("xterm"), None, false), Depth::Basic);
    }

    #[test]
    fn the_ascii_glyphs_are_ascii() {
        let g = ascii_glyphs();
        let all = [
            g.mark,
            g.rail_start,
            g.rail,
            g.rail_end,
            g.active,
            g.answered,
            g.problem,
            g.cancelled,
            g.radio_on,
            g.radio_off,
            g.check_on,
            g.check_off,
            g.pointer,
            g.ready,
            g.reloaded,
            g.failed,
            g.arrow,
            g.dot,
            g.bar,
            g.arrows,
            g.ellipsis,
            g.minus,
            g.to,
        ];
        for s in all.iter().chain(g.spinner) {
            assert!(s.is_ascii(), "{s:?}");
        }
    }
}
