//! What the command draws on a terminal: colour, symbols and questions
//! (`docs/01-dx-and-dsl.md` §2, "터미널 출력" and "`init`이 묻는다").
//!
//! Colour goes only to a terminal, and never when `NO_COLOR` is set. The
//! meaning never depends on it: a symbol or a word says the same thing.
//! Questions are asked only when someone can answer, which is when both
//! standard input and standard output are terminals.

use std::fmt::Display;
use std::io::{self, IsTerminal};

use console::{Key, StyledObject, Term, style};

/// Applies `NO_COLOR` before anything is drawn. The rest (no colour into a
/// pipe or a file, the Windows console's escape handling) is `console`'s.
pub(crate) fn setup() {
    if std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()) {
        console::set_colors_enabled(false);
        console::set_colors_enabled_stderr(false);
    }
}

/// Whether someone can answer a question: standard input and standard
/// output are both terminals.
pub(crate) fn interactive() -> bool {
    io::stdin().is_terminal() && io::stdout().is_terminal()
}

/// Whether the terminal is expected to draw symbols beyond ASCII. The
/// classic Windows console often cannot, so it gets the ASCII set unless a
/// newer host announces itself.
fn unicode() -> bool {
    if cfg!(windows) {
        std::env::var_os("WT_SESSION").is_some()
            || std::env::var("TERM_PROGRAM").is_ok_and(|v| v == "vscode")
            || std::env::var("TERM").is_ok_and(|v| v.starts_with("xterm"))
    } else {
        std::env::var("TERM").map_or(true, |v| v != "linux")
    }
}

/// The symbols the command draws, with an ASCII set for terminals that
/// cannot draw the others.
pub(crate) struct Symbols {
    pub(crate) done: &'static str,
    pub(crate) ask: &'static str,
    pub(crate) pointer: &'static str,
    pub(crate) on: &'static str,
    pub(crate) off: &'static str,
    pub(crate) dot: &'static str,
    pub(crate) input: &'static str,
    pub(crate) arrows: &'static str,
}

pub(crate) fn symbols() -> Symbols {
    if unicode() {
        Symbols {
            done: "✔",
            ask: "?",
            pointer: "❯",
            on: "◉",
            off: "◯",
            dot: "·",
            input: "›",
            arrows: "↑/↓",
        }
    } else {
        Symbols {
            done: "*",
            ask: "?",
            pointer: ">",
            on: "[x]",
            off: "[ ]",
            dot: "-",
            input: ">",
            arrows: "up/down",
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
    eprintln!("{} {message}", style("error:").red().bold().for_stderr());
    if let Some(help) = help {
        eprintln!("  {} {help}", style("help:").cyan().bold().for_stderr());
    }
}

/// One thing to choose: its name and a few words on what it is.
pub(crate) struct Choice {
    pub(crate) label: &'static str,
    pub(crate) hint: &'static str,
}

/// The answered question, on one line where the question was.
fn answered(term: &Term, question: &str, answer: &str) -> io::Result<()> {
    let s = symbols();
    term.write_line(&format!(
        "{} {} {} {}",
        good(s.done),
        bold(question),
        dim(s.dot),
        accent(answer)
    ))
}

/// Asks for a line of text; an empty answer is `default`. `check` says why
/// an answer cannot be used, and the question is asked again. `None` when
/// the input ended (Ctrl-D).
pub(crate) fn text(
    question: &str,
    default: &str,
    check: impl Fn(&str) -> Result<(), String>,
) -> io::Result<Option<String>> {
    let term = Term::stdout();
    let s = symbols();
    let mut complaint: Option<String> = None;
    loop {
        if let Some(why) = &complaint {
            term.write_line(&format!("  {}", style(why).yellow()))?;
        }
        term.write_str(&format!(
            "{} {} {} {} ",
            accent(s.ask).bold(),
            bold(question),
            dim(format!("({default})")),
            dim(s.input)
        ))?;
        let mut line = String::new();
        if io::stdin().read_line(&mut line)? == 0 {
            term.write_line("")?;
            return Ok(None);
        }
        // The question, the typed answer and its newline are one line on
        // the screen (two with the complaint above it).
        term.clear_last_lines(1 + usize::from(complaint.is_some()))?;
        let answer = match line.trim() {
            "" => default,
            typed => typed,
        };
        match check(answer) {
            Ok(()) => {
                answered(&term, question, answer)?;
                return Ok(Some(answer.to_owned()));
            }
            Err(why) => complaint = Some(why),
        }
    }
}

/// How far the pointer moves for a key, if it does.
fn moved(key: &Key, at: usize, len: usize) -> Option<usize> {
    match key {
        Key::ArrowUp | Key::Char('k') => Some(at.checked_sub(1).unwrap_or(len - 1)),
        Key::ArrowDown | Key::Char('j') | Key::Tab => Some((at + 1) % len),
        Key::Char(c) => c
            .to_digit(10)
            .and_then(|d| usize::try_from(d).ok())
            .filter(|d| (1..=len).contains(d))
            .map(|d| d - 1),
        _ => None,
    }
}

fn label_width(choices: &[Choice]) -> usize {
    choices
        .iter()
        .map(|c| c.label.chars().count())
        .max()
        .unwrap_or(0)
}

/// Asks for one of `choices`, starting at `start`. `None` when the answer
/// was Esc (nothing chosen).
pub(crate) fn select(
    question: &str,
    choices: &[Choice],
    start: usize,
) -> io::Result<Option<usize>> {
    let term = Term::stdout();
    let s = symbols();
    let width = label_width(choices);
    let mut at = start.min(choices.len() - 1);
    let mut drawn = 0;
    loop {
        if drawn > 0 {
            term.clear_last_lines(drawn)?;
        }
        term.write_line(&format!("{} {}", accent(s.ask).bold(), bold(question)))?;
        for (i, c) in choices.iter().enumerate() {
            let label = format!("{:width$}", c.label);
            if i == at {
                term.write_line(&format!(
                    "{} {}   {}",
                    accent(s.pointer),
                    accent(label).bold(),
                    dim(c.hint)
                ))?;
            } else {
                term.write_line(&format!("  {label}   {}", dim(c.hint)))?;
            }
        }
        term.write_line(&format!(
            "  {}",
            dim(format!("{} move {} enter choose", s.arrows, s.dot))
        ))?;
        drawn = choices.len() + 2;
        match term.read_key() {
            Ok(Key::Enter) => {
                term.clear_last_lines(drawn)?;
                answered(&term, question, choices[at].label)?;
                return Ok(Some(at));
            }
            Ok(Key::Escape | Key::CtrlC) | Err(_) => return Ok(None),
            Ok(key) => {
                if let Some(to) = moved(&key, at, choices.len()) {
                    at = to;
                }
            }
        }
    }
}

/// Asks for any of `choices`; `on` holds which are chosen, before and
/// after. At least one must be. `None` when the answer was Esc.
pub(crate) fn multiselect(
    question: &str,
    choices: &[Choice],
    on: &mut [bool],
) -> io::Result<Option<()>> {
    let term = Term::stdout();
    let s = symbols();
    let width = label_width(choices);
    let mut at = 0;
    let mut drawn = 0;
    let mut complaint = false;
    loop {
        if drawn > 0 {
            term.clear_last_lines(drawn)?;
        }
        term.write_line(&format!("{} {}", accent(s.ask).bold(), bold(question)))?;
        for (i, c) in choices.iter().enumerate() {
            let label = format!("{:width$}", c.label);
            let mark = if on[i] {
                good(s.on).to_string()
            } else {
                dim(s.off).to_string()
            };
            if i == at {
                term.write_line(&format!(
                    "{} {mark} {}   {}",
                    accent(s.pointer),
                    accent(label).bold(),
                    dim(c.hint)
                ))?;
            } else {
                term.write_line(&format!("  {mark} {label}   {}", dim(c.hint)))?;
            }
        }
        let keys = format!(
            "{} move {} space turn on or off {} enter confirm",
            s.arrows, s.dot, s.dot
        );
        if complaint {
            term.write_line(&format!(
                "  {}",
                style(format!("choose at least one ({keys})")).yellow()
            ))?;
        } else {
            term.write_line(&format!("  {}", dim(keys)))?;
        }
        drawn = choices.len() + 2;
        match term.read_key() {
            Ok(Key::Enter) => {
                if on.iter().any(|&chosen| chosen) {
                    term.clear_last_lines(drawn)?;
                    let chosen: Vec<&str> = choices
                        .iter()
                        .zip(on.iter())
                        .filter(|&(_, &chosen)| chosen)
                        .map(|(c, _)| c.label)
                        .collect();
                    answered(&term, question, &chosen.join(", "))?;
                    return Ok(Some(()));
                }
                complaint = true;
            }
            Ok(Key::Char(' ')) => {
                on[at] = !on[at];
                complaint = false;
            }
            Ok(Key::Escape | Key::CtrlC) | Err(_) => return Ok(None),
            Ok(key) => {
                if let Some(to) = moved(&key, at, choices.len()) {
                    at = to;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pointer_wraps_and_jumps_to_a_number() {
        assert_eq!(moved(&Key::ArrowUp, 0, 3), Some(2));
        assert_eq!(moved(&Key::ArrowDown, 2, 3), Some(0));
        assert_eq!(moved(&Key::Char('j'), 0, 3), Some(1));
        assert_eq!(moved(&Key::Char('k'), 1, 3), Some(0));
        assert_eq!(moved(&Key::Char('3'), 0, 3), Some(2));
        assert_eq!(moved(&Key::Char('4'), 0, 3), None);
        assert_eq!(moved(&Key::Char('0'), 0, 3), None);
        assert_eq!(moved(&Key::Char('x'), 1, 3), None);
    }
}
