//! What the command draws on a terminal: colour and symbols
//! (`docs/01-dx-and-dsl.md` §2, "터미널 출력"). The questions are
//! [`crate::theme`]'s.
//!
//! Colour goes only to a terminal, and never when `NO_COLOR` is set. The
//! meaning never depends on it: a symbol or a word says the same thing.
//! Questions are asked only when someone can answer ([`interactive`]).

use std::fmt::Display;
use std::io::{self, IsTerminal};

use console::{StyledObject, style};

/// Applies `NO_COLOR` before anything is drawn. The rest (no colour into a
/// pipe or a file, the Windows console's escape handling) is `console`'s.
pub(crate) fn setup() {
    if std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()) {
        console::set_colors_enabled(false);
        console::set_colors_enabled_stderr(false);
    }
}

/// Whether someone can answer a question: standard input, output and error
/// are all terminals, and the terminal is not `dumb`. The questions draw on
/// standard error; standard output is checked too so that `hyve init | tee
/// log` asks nothing.
pub(crate) fn interactive() -> bool {
    io::stdin().is_terminal()
        && io::stdout().is_terminal()
        && io::stderr().is_terminal()
        && std::env::var("TERM").map_or(true, |t| t != "dumb")
}

/// Whether the terminal is expected to draw symbols beyond ASCII. The
/// classic Windows console often cannot, so it gets the ASCII set unless a
/// newer host announces itself.
pub(crate) fn unicode() -> bool {
    if cfg!(windows) {
        std::env::var_os("WT_SESSION").is_some()
            || std::env::var("TERM_PROGRAM").is_ok_and(|v| v == "vscode")
            || std::env::var("TERM").is_ok_and(|v| v.starts_with("xterm"))
    } else {
        std::env::var("TERM").map_or(true, |v| v != "linux")
    }
}

/// The symbols the command draws, with an ASCII set for terminals that
/// cannot draw the others. The questions' glyphs are [`crate::brand`]'s.
pub(crate) struct Symbols {
    pub(crate) done: &'static str,
    pub(crate) dot: &'static str,
}

pub(crate) fn symbols() -> Symbols {
    if unicode() {
        Symbols {
            done: "✔",
            dot: "·",
        }
    } else {
        Symbols {
            done: "*",
            dot: "-",
        }
    }
}

/// Emphasis for a name or a heading.
pub(crate) fn bold<D: Display>(text: D) -> StyledObject<D> {
    style(text).bold()
}

/// Something to type, or the thing an answer chose.
pub(crate) fn accent<D: Display>(text: D) -> StyledObject<D> {
    style(text).cyan()
}

/// An aside: a hint, a path, a default.
pub(crate) fn dim<D: Display>(text: D) -> StyledObject<D> {
    style(text).dim()
}

/// A finished step.
pub(crate) fn good<D: Display>(text: D) -> StyledObject<D> {
    style(text).green()
}

/// Prints an error on standard error: `error:` and what failed, then how to
/// go on.
pub(crate) fn error(message: &str, help: Option<&str>) {
    // In a terminal the lines are broken at spaces to its width, each one
    // under the text after `error:` or `help:`, so a command stays whole;
    // a pipe gets each on one line.
    let stderr = console::Term::stderr();
    let room = stderr
        .is_term()
        .then(|| usize::from(stderr.size().1).max(20) - 1);
    let lines = |text: &str, lead: usize| match room {
        Some(room) => wrap(text, room.saturating_sub(lead)),
        None => vec![text.to_owned()],
    };
    for (i, line) in lines(message, 7).iter().enumerate() {
        match i {
            0 => eprintln!("{} {line}", style("error:").red().bold().for_stderr()),
            _ => eprintln!("       {line}"),
        }
    }
    if let Some(help) = help {
        for (i, line) in lines(help, 8).iter().enumerate() {
            match i {
                0 => eprintln!("  {} {line}", style("help:").cyan().bold().for_stderr()),
                _ => eprintln!("        {line}"),
            }
        }
    }
}

/// `text` on lines of at most `room` cells, broken only at spaces, never
/// inside a path. A no-break space keeps two words together (`hyve dev`)
/// and is given back as a space; so are the spaces of a command in
/// backticks, which stays whole where it fits on a line.
pub(crate) fn wrap(text: &str, room: usize) -> Vec<String> {
    let room = room.max(10);
    // A command in backticks moves to the next line whole when it fits on
    // one; a longer one breaks at its own spaces, so the name in it stays
    // whole and can still be copied.
    let mut joined = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('`') {
        // An unpaired backtick quotes nothing: the rest goes as it is.
        let Some(len) = rest[open + 1..].find('`') else {
            break;
        };
        joined.push_str(&rest[..open]);
        let span = &rest[open..open + len + 2];
        if textwrap::core::display_width(span) <= room {
            joined.push_str(&span.replace(' ', "\u{a0}"));
        } else {
            joined.push_str(span);
        }
        rest = &rest[open + len + 2..];
    }
    joined.push_str(rest);
    // First fit: the balanced layout textwrap otherwise picks lets a line
    // run past `room` when that looks better. A word wider than the room
    // (a long name) is not cut: that line runs over instead.
    let options = textwrap::Options::new(room)
        .wrap_algorithm(textwrap::WrapAlgorithm::FirstFit)
        .word_separator(textwrap::WordSeparator::AsciiSpace)
        .word_splitter(textwrap::WordSplitter::NoHyphenation)
        .break_words(false);
    textwrap::wrap(&joined, options)
        .iter()
        .map(|line| line.replace('\u{a0}', " "))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unpaired_backtick_keeps_the_text_once() {
        let text = "Cargo.toml has `members = [\"a\" and nothing after it";
        assert_eq!(wrap(text, 80).join(" "), text);
        let text = "run `hyve dev` here, then ` alone";
        assert_eq!(wrap(text, 80).join(" "), text);
    }
}
