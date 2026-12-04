//! The questions `hyve init` and `hyve add` ask (`docs/01-dx-and-dsl.md`
//! §2, "`init`이 묻는다"): cliclack's prompts in hyve's look
//! (`docs/04-open-questions.md` #10).
//!
//! cliclack owns the keys and the line editor (arrows, `j`/`k`, Home/End,
//! Ctrl-A/E/W, Backspace/Delete, Esc and Ctrl-C to cancel) and redraws the
//! question in place. [`HyveTheme`] draws every frame from [`crate::brand`]:
//! the rail (`┌ │ └`), the states (`◆` asking, `◇` answered, `▲` a problem,
//! `■` cancelled), a hint on every row and the keys under every question. An
//! answered question folds to one line, `◇  Project name · notes`. Without
//! colour nothing but text is written (the cursor is `_` at the end of the
//! text and `|` inside it), and where the terminal cannot draw beyond ASCII
//! nothing beyond ASCII is drawn.
//!
//! For `hyve add`, the helpers below ask one question each and return
//! [`Fail::Cancelled`] when it was cancelled (Esc or Ctrl-C), which ends the
//! command with exit code 1 and prints nothing more: the question already
//! says "Cancelled; nothing was written".
//!
//! - [`intro`] opens a run of questions: `┌  ⬢ hyve 0.1.2 · <what>`.
//! - [`input`], [`select`], [`multiselect`] and [`confirm`] ask.
//! - [`warn`] draws a `▲` line between questions, [`outro`] closes the rail.
//! - [`Ink`] paints the result a command prints after its questions.
//!
//! Ask only when [`crate::term::interactive`] says someone can answer: the
//! questions draw on standard error, which must be a terminal.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use cliclack::{StringCursor, Theme, ThemeState};
use console::Style;
use textwrap::core::display_width;

use crate::Fail;
use crate::brand::{self, Depth, Glyphs, Hue, Stream};

/// What cliclack says when a required answer is missing; the theme says it
/// in hyve's words.
const INPUT_REQUIRED: &str = "Input required";

/// What a cancelled question says, until [`cancelled_says`] changes it.
static CANCELLED: std::sync::RwLock<&str> =
    std::sync::RwLock::new("Cancelled; nothing was written");

/// Sets what a cancelled question says from now on, for a command whose
/// cancel leaves something else unchanged: `hyve remove` says "Cancelled;
/// nothing was removed".
pub(crate) fn cancelled_says(words: &'static str) {
    if let Ok(mut said) = CANCELLED.write() {
        *said = words;
    }
}

/// Text in hyve's colours at one colour depth. With [`Depth::None`] every
/// method returns the text as it is, so a pipe or `NO_COLOR` gets no escape
/// codes at all.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Ink(pub(crate) Depth);

impl Ink {
    /// The colours standard output can show.
    pub(crate) fn stdout() -> Ink {
        Ink(brand::depth(Stream::Stdout))
    }

    /// The colours standard error can show (where the questions are).
    pub(crate) fn stderr() -> Ink {
        Ink(brand::depth(Stream::Stderr))
    }

    /// Whether this ink writes colour at all.
    pub(crate) fn colours(self) -> bool {
        self.0 != Depth::None
    }

    fn paint(self, text: &str, f: impl FnOnce(Style) -> Style) -> String {
        if self.colours() {
            f(Style::new().force_styling(true))
                .apply_to(text)
                .to_string()
        } else {
            text.to_owned()
        }
    }

    /// An aside: a hint, a path, the rail.
    pub(crate) fn dim(self, text: &str) -> String {
        self.paint(text, Style::dim)
    }

    /// A name or a heading.
    pub(crate) fn bold(self, text: &str) -> String {
        self.paint(text, Style::bold)
    }

    /// An answer, a URL, something to type.
    pub(crate) fn cyan(self, text: &str) -> String {
        self.paint(text, Style::cyan)
    }

    /// Done, chosen.
    pub(crate) fn green(self, text: &str) -> String {
        self.paint(text, Style::green)
    }

    /// A problem that needs a look.
    pub(crate) fn yellow(self, text: &str) -> String {
        self.paint(text, Style::yellow)
    }

    /// Cancelled, failed.
    pub(crate) fn red(self, text: &str) -> String {
        self.paint(text, Style::red)
    }

    /// `text` in one of the brand's hues: honey, serge's teal, orbic's
    /// violet.
    pub(crate) fn hue(self, text: &str, hue: Hue) -> String {
        match hue.colour(self.0) {
            Some(c) => self.paint(text, |s| s.fg(c)),
            None => text.to_owned(),
        }
    }

    /// `text` in honey, bold: the question being asked.
    fn honey_bold(self, text: &str) -> String {
        match Hue::Honey.colour(self.0) {
            Some(c) => self.paint(text, |s| s.fg(c).bold()),
            None => text.to_owned(),
        }
    }

    /// The text cursor over `text` (one character, or a space at the end).
    fn cursor(self, text: &str) -> String {
        self.paint(text, Style::reverse)
    }

    /// A forced style for cliclack's own `Style` parameters.
    fn style(self, f: impl FnOnce(Style) -> Style) -> Style {
        if self.colours() {
            f(Style::new().force_styling(true))
        } else {
            // No colour, no attribute: nothing to write whatever the stream.
            Style::new()
        }
    }
}

/// hyve's look for cliclack's prompts. One is set for each question (the
/// keys line and the label width differ); [`input`], [`select`],
/// [`multiselect`] and [`confirm`] do that.
pub(crate) struct HyveTheme {
    g: &'static Glyphs,
    ink: Ink,
    /// The terminal's width: rows are cut to one less, so nothing wraps.
    width: usize,
    /// The keys line under the question while it is asked.
    keys: String,
    /// The keys line while a text field is still empty (it names the
    /// default).
    empty_keys: Option<String>,
    /// The width list labels are padded to, so that the hints line up.
    label_width: usize,
    /// An answer shown as something else on its answered line (`.` as the
    /// folder's name).
    alias: Option<(String, String)>,
    /// A dim note beside the question while it is asked (what answering
    /// does), or under it, whole, where the row has no room for it; the
    /// answered and the cancelled question leave it out.
    aside: Option<String>,
    /// What a cancelled question says.
    cancelled: String,
    /// How many chosen items an answered multiselect has drawn.
    joined: AtomicUsize,
    /// How many cells the answered row has left for its answer.
    answer_room: AtomicUsize,
    /// Whether the text field drawn last was empty.
    empty: AtomicBool,
}

/// The fewest cells an answered question leaves for its answer: enough
/// for `Yes` or `No`, the answers a long question (`Remove <name>?`) has.
const ANSWER_ROOM: usize = 4;

impl HyveTheme {
    /// A theme for this terminal: its glyphs, standard error's colours and
    /// its width.
    pub(crate) fn new(keys: impl Into<String>) -> HyveTheme {
        let width = usize::from(console::Term::stderr().size().1);
        HyveTheme::with(brand::glyphs(), Ink::stderr(), width, keys)
    }

    fn with(g: &'static Glyphs, ink: Ink, width: usize, keys: impl Into<String>) -> HyveTheme {
        HyveTheme {
            g,
            ink,
            width: width.max(20),
            keys: keys.into(),
            empty_keys: None,
            label_width: 0,
            alias: None,
            aside: None,
            cancelled: CANCELLED
                .read()
                .map_or("Cancelled; nothing was written", |said| *said)
                .into(),
            joined: AtomicUsize::new(0),
            answer_room: AtomicUsize::new(width),
            empty: AtomicBool::new(false),
        }
    }

    fn rail(&self) -> String {
        self.ink.dim(self.g.rail)
    }

    /// `text` cut so that a row of `used` cells and it fit the width.
    fn fit(&self, used: usize, text: &str) -> String {
        self.cut(self.width.saturating_sub(1).saturating_sub(used), text)
    }

    /// `text` cut to `room` cells, with an ellipsis where it was cut.
    fn cut(&self, room: usize, text: &str) -> String {
        if display_width(text) <= room {
            return text.to_owned();
        }
        let room = room.saturating_sub(display_width(self.g.ellipsis));
        let mut out = String::new();
        let mut taken = 0;
        for c in text.chars() {
            let w = display_width(c.encode_utf8(&mut [0; 4]));
            if taken + w > room {
                break;
            }
            taken += w;
            out.push(c);
        }
        format!("{}{}", out.trim_end(), self.g.ellipsis)
    }

    /// `label` padded to the list's label width.
    fn padded(&self, label: &str) -> String {
        let pad = self.label_width.saturating_sub(display_width(label));
        format!("{label}{}", " ".repeat(pad))
    }

    /// The answer as its answered line shows it, cut to the room the row
    /// has left (each of a multiselect's in turn, after its `, `).
    fn answer(&self, text: &str) -> String {
        let shown = match &self.alias {
            Some((from, to)) if from == text => to.as_str(),
            _ => text,
        };
        let room = self.answer_room.load(Ordering::Relaxed);
        let shown = self.cut(room, shown);
        self.answer_room.store(
            room.saturating_sub(display_width(&shown)),
            Ordering::Relaxed,
        );
        self.ink.cyan(&shown)
    }

    /// `└  text` in `paint`, cut to the width.
    fn bottom(&self, text: &str, paint: impl Fn(&str) -> String) -> String {
        let line = format!("{}  {}", self.g.rail_end, self.fit(3, text));
        format!("{}\n", paint(line.trim_end()))
    }

    /// `text` wrapped onto lines that each fit the width after a lead of
    /// three cells (`└  `, `│  `), so that the redraw counts them right.
    /// Lines break only at spaces, never after a slash or at a hyphen:
    /// `apps/customer-portal` stays one path. Only a word wider than the
    /// whole row is broken, where the row ends.
    fn wrapped(&self, text: &str) -> Vec<String> {
        let room = self.width.saturating_sub(1).saturating_sub(3).max(10);
        // First fit: textwrap's balanced layout lets a line run past
        // `room` when that looks better (see `term::wrap`).
        let options = textwrap::Options::new(room)
            .wrap_algorithm(textwrap::WrapAlgorithm::FirstFit)
            .word_separator(textwrap::WordSeparator::AsciiSpace)
            .word_splitter(textwrap::WordSplitter::NoHyphenation);
        textwrap::wrap(text, options)
            .into_iter()
            .map(|line| line.into_owned())
            .collect()
    }

    /// `└  text` in `paint`, whole: wrapped onto indented lines that each
    /// fit the width. For what must be read in full (why an answer cannot be
    /// used).
    fn bottom_whole(&self, text: &str, paint: impl Fn(&str) -> String) -> String {
        self.wrapped(text)
            .iter()
            .enumerate()
            .map(|(i, line)| {
                let lead = if i == 0 { self.g.rail_end } else { " " };
                format!("{}\n", paint(format!("{lead}  {line}").trim_end()))
            })
            .collect()
    }
}

impl Theme for HyveTheme {
    fn bar_color(&self, state: &ThemeState) -> Style {
        match state {
            ThemeState::Cancel => self.ink.style(Style::red),
            ThemeState::Error(_) => self.ink.style(Style::yellow),
            _ => self.ink.style(Style::dim),
        }
    }

    fn state_symbol_color(&self, state: &ThemeState) -> Style {
        match state {
            ThemeState::Submit => self.ink.style(Style::green),
            ThemeState::Active => match Hue::Honey.colour(self.ink.0) {
                Some(c) => self.ink.style(|s| s.fg(c).bold()),
                None => Style::new(),
            },
            _ => self.bar_color(state),
        }
    }

    fn state_symbol(&self, state: &ThemeState) -> String {
        match state {
            ThemeState::Active => self.ink.honey_bold(self.g.active),
            ThemeState::Submit => self.ink.green(self.g.answered),
            ThemeState::Cancel => self.ink.red(self.g.cancelled),
            ThemeState::Error(_) => self.ink.yellow(self.g.problem),
        }
    }

    fn radio_symbol(&self, _: &ThemeState, selected: bool) -> String {
        if selected {
            self.ink.green(self.g.radio_on)
        } else {
            self.ink.dim(self.g.radio_off)
        }
    }

    fn checkbox_symbol(&self, _: &ThemeState, selected: bool, _: bool) -> String {
        if selected {
            self.ink.green(self.g.check_on)
        } else {
            self.ink.dim(self.g.check_off)
        }
    }

    fn remark_symbol(&self) -> String {
        self.rail()
    }

    fn info_symbol(&self) -> String {
        self.ink.hue(self.g.active, Hue::Honey)
    }

    fn warning_symbol(&self) -> String {
        self.ink.yellow(self.g.problem)
    }

    fn error_symbol(&self) -> String {
        self.ink.red(self.g.cancelled)
    }

    fn active_symbol(&self) -> String {
        self.ink.honey_bold(self.g.active)
    }

    fn submit_symbol(&self) -> String {
        self.ink.green(self.g.answered)
    }

    fn checkbox_style(&self, _: &ThemeState, selected: bool, active: bool) -> Style {
        match (selected, active) {
            (_, true) => self.ink.style(Style::bold),
            (true, false) => self.ink.style(|s| s),
            (false, false) => self.ink.style(Style::dim),
        }
    }

    fn input_style(&self, _: &ThemeState) -> Style {
        self.ink.style(|s| s)
    }

    fn placeholder_style(&self, _: &ThemeState) -> Style {
        self.ink.style(Style::dim)
    }

    fn cursor_with_style(&self, cursor: &StringCursor, style: &Style) -> String {
        let (left, at, right) = cursor.split();
        if !self.ink.colours() {
            // No reverse video: an underscore where the next letter goes at
            // the end, and a bar between the letters inside the text (an
            // underscore there would read as part of the name).
            return if right.is_empty() && at == " " {
                format!("{left}_")
            } else {
                format!("{left}|{at}{right}")
            };
        }
        format!(
            "{}{}{}",
            style.apply_to(left),
            self.ink.cursor(&at),
            style.apply_to(right)
        )
    }

    fn format_intro(&self, title: &str) -> String {
        format!(
            "{}  {title}\n{}\n",
            self.ink.dim(self.g.rail_start),
            self.rail()
        )
    }

    fn format_outro(&self, message: &str) -> String {
        format!("{}  {message}\n", self.ink.dim(self.g.rail_end))
    }

    fn format_outro_cancel(&self, message: &str) -> String {
        self.bottom(message, |t| self.ink.red(t))
    }

    fn format_header(&self, state: &ThemeState, prompt: &str) -> String {
        let symbol = self.state_symbol(state);
        match state {
            // Answered: the question and its answer on one line; the bodies
            // add only the answer, the footer ends the line.
            ThemeState::Submit => {
                self.joined.store(0, Ordering::Relaxed);
                // The question keeps room for a short answer after it; the
                // answer may take the rest, to the last column: the row is
                // not drawn again.
                let question = self.fit(3 + 3 + ANSWER_ROOM, prompt);
                let used = 3 + display_width(&question) + 3;
                self.answer_room
                    .store(self.width.saturating_sub(used), Ordering::Relaxed);
                format!(
                    "{symbol}  {} {} ",
                    self.ink.bold(&question),
                    self.ink.dim(self.g.dot)
                )
            }
            _ => {
                let question = self.fit(3, prompt);
                let head = format!("{symbol}  {}", self.ink.bold(&question));
                let aside = match (&self.aside, state) {
                    (Some(aside), ThemeState::Active | ThemeState::Error(_)) => aside,
                    _ => return format!("{head}\n"),
                };
                // What answering does is read in full: beside the question
                // where the row has room, else on rail lines under it.
                if 3 + display_width(&question) + 2 + display_width(aside) < self.width {
                    return format!("{head}  {}\n", self.ink.dim(aside));
                }
                let mut out = format!("{head}\n");
                for line in self.wrapped(aside) {
                    out.push_str(&format!("{}  {}\n", self.rail(), self.ink.dim(&line)));
                }
                out
            }
        }
    }

    fn format_footer_with_message(&self, state: &ThemeState, message: &str) -> String {
        match state {
            ThemeState::Submit => format!("\n{}\n", self.rail()),
            ThemeState::Cancel => self.bottom(&self.cancelled, |t| self.ink.red(t)),
            ThemeState::Error(why) => {
                let why = if why == INPUT_REQUIRED {
                    "choose at least one"
                } else {
                    why.as_str()
                };
                self.bottom_whole(why, |t| self.ink.yellow(t))
            }
            ThemeState::Active => {
                let keys = match &self.empty_keys {
                    Some(keys) if self.empty.load(Ordering::Relaxed) => keys,
                    _ => &self.keys,
                };
                let line = if message.is_empty() {
                    keys.clone()
                } else {
                    format!("{keys}  {message}")
                };
                self.bottom(&line, |t| self.ink.dim(t))
            }
        }
    }

    fn format_scroll_indicator(&self, _: &ThemeState, above: bool, below: bool) -> String {
        match (above, below) {
            (false, false) => String::new(),
            (true, true) => format!("{} more", self.g.arrows),
            (true, false) => "more above".into(),
            (false, true) => "more below".into(),
        }
    }

    fn format_input(&self, state: &ThemeState, cursor: &StringCursor) -> String {
        match state {
            ThemeState::Submit => self.answer(cursor.to_string().trim()),
            ThemeState::Cancel => String::new(),
            _ => {
                self.empty.store(false, Ordering::Relaxed);
                format!(
                    "{}  {}\n",
                    self.rail(),
                    self.cursor_with_style(cursor, &self.input_style(state))
                )
            }
        }
    }

    fn format_placeholder(&self, state: &ThemeState, cursor: &StringCursor) -> String {
        match state {
            ThemeState::Submit => self.answer(&cursor.to_string()),
            ThemeState::Cancel => String::new(),
            _ => {
                self.empty.store(true, Ordering::Relaxed);
                // Without colour a placeholder looks typed; the keys line
                // names the default instead.
                let field = if self.ink.colours() {
                    self.cursor_with_style(cursor, &self.placeholder_style(state))
                } else {
                    "_".into()
                };
                format!("{}  {field}\n", self.rail())
            }
        }
    }

    fn format_select_item(
        &self,
        state: &ThemeState,
        selected: bool,
        label: &str,
        hint: &str,
    ) -> String {
        match state {
            ThemeState::Submit if selected => self.answer(label),
            ThemeState::Submit | ThemeState::Cancel => String::new(),
            _ => {
                let radio = if selected {
                    self.g.radio_on
                } else {
                    self.g.radio_off
                };
                let label = self.padded(label);
                let hint = hint.replace('·', self.g.dot);
                // `│  ● ` then the label and two spaces.
                let used = 3 + display_width(radio) + 1 + display_width(&label) + 2;
                let hint = self.fit(used, &hint);
                let row = if selected {
                    format!(
                        "{} {}  {}",
                        self.ink.green(radio),
                        self.ink.bold(&label),
                        self.ink.dim(&hint)
                    )
                } else {
                    self.ink.dim(&format!("{radio} {label}  {hint}"))
                };
                format!("{}  {}\n", self.rail(), row.trim_end())
            }
        }
    }

    fn format_multiselect_item(
        &self,
        state: &ThemeState,
        selected: bool,
        active: bool,
        label: &str,
        hint: &str,
    ) -> String {
        match state {
            ThemeState::Submit if selected => {
                let before = self.joined.fetch_add(1, Ordering::Relaxed);
                if before == 0 {
                    return self.answer(label);
                }
                // Another answer goes on whole where it fits; where it does
                // not, one `…` says there are more, and the rest are left
                // out.
                let room = self.answer_room.load(Ordering::Relaxed);
                if 2 + display_width(label) <= room {
                    self.answer_room.store(room - 2, Ordering::Relaxed);
                    return format!(", {}", self.answer(label));
                }
                self.answer_room.store(0, Ordering::Relaxed);
                if room >= 2 + display_width(self.g.ellipsis) {
                    format!(", {}", self.ink.cyan(self.g.ellipsis))
                } else {
                    String::new()
                }
            }
            ThemeState::Submit | ThemeState::Cancel => String::new(),
            _ => {
                let pointer = if active {
                    self.ink.hue(self.g.pointer, Hue::Honey)
                } else {
                    " ".repeat(display_width(self.g.pointer))
                };
                let check = if selected {
                    self.ink.green(self.g.check_on)
                } else {
                    self.ink.dim(self.g.check_off)
                };
                let label = self.padded(label);
                let hint = hint.replace('·', self.g.dot);
                // `│ › ◼ ` then the label and two spaces.
                let used = 2
                    + display_width(self.g.pointer)
                    + 1
                    + display_width(self.g.check_on)
                    + 1
                    + display_width(&label)
                    + 2;
                let hint = self.fit(used, &hint);
                let label = match (active, selected) {
                    (true, _) => self.ink.bold(&label),
                    (false, true) => label,
                    (false, false) => self.ink.dim(&label),
                };
                format!(
                    "{} {pointer} {check} {label}  {}\n",
                    self.rail(),
                    self.ink.dim(&hint)
                )
                .replace("  \n", "\n")
            }
        }
    }

    fn format_confirm(&self, state: &ThemeState, yes: bool) -> String {
        match state {
            ThemeState::Submit => self.answer(if yes { "Yes" } else { "No" }),
            ThemeState::Cancel => String::new(),
            _ => {
                let (on, off) = (self.g.radio_on, self.g.radio_off);
                let row = if yes {
                    format!(
                        "{} {} {}",
                        self.ink.green(on),
                        self.ink.bold("Yes"),
                        self.ink.dim(&format!("/ {off} No"))
                    )
                } else {
                    format!(
                        "{} {} {}",
                        self.ink.dim(&format!("{off} Yes /")),
                        self.ink.green(on),
                        self.ink.bold("No")
                    )
                };
                format!("{}  {row}\n", self.rail())
            }
        }
    }

    fn spinner_chars(&self) -> String {
        self.g.spinner.concat()
    }

    fn format_log_with_spacing(&self, text: &str, symbol: &str, spacing: bool) -> String {
        let mut out = String::new();
        for (i, line) in text.lines().enumerate() {
            if i == 0 {
                out.push_str(&format!("{symbol}  {line}\n"));
            } else {
                out.push_str(&format!("{}  {line}\n", self.rail()));
            }
        }
        if spacing {
            out.push_str(&format!("{}\n", self.rail()));
        }
        out
    }
}

/// A question was cancelled (Esc, Ctrl-C), or the terminal failed.
fn asked<T>(answer: std::io::Result<T>) -> Result<T, Fail> {
    answer.map_err(|e| match e.kind() {
        std::io::ErrorKind::Interrupted => Fail::Cancelled,
        _ => Fail::Failed(
            format!("could not read the answer: {e}"),
            Some("give the answers as options; `--help` lists them".into()),
        ),
    })
}

/// The keys line of a list: `↑↓ move · enter choose · esc cancel`.
fn list_keys(g: &Glyphs, last: &str) -> String {
    format!(
        "{arrows} move {dot} {last} {dot} esc cancel",
        arrows = g.arrows,
        dot = g.dot
    )
}

/// The width of the longest label.
fn label_width<'a>(labels: impl Iterator<Item = &'a str>) -> usize {
    labels.map(display_width).max().unwrap_or(0)
}

/// Opens a run of questions on standard error: `┌  ⬢ hyve 0.1.2 · <what>`
/// and a rail line. Draw it once, before the first question.
pub(crate) fn intro(what: &str) -> Result<(), Fail> {
    let theme = HyveTheme::new("");
    let mark = brand::wordmark(Stream::Stderr);
    // Cut to the width, as the rail's rows are: a wrapped title has no rail.
    let rest = theme.fit(
        3 + console::measure_text_width(&mark) + 1,
        &format!("{} {} {what}", crate::templates::HYVE, theme.g.dot),
    );
    let title = format!("{mark} {}", theme.ink.dim(&rest));
    cliclack::set_theme(theme);
    asked(cliclack::intro(title))
}

/// Closes the rail on standard error: `└  <text>`.
pub(crate) fn outro(text: &str) -> Result<(), Fail> {
    cliclack::set_theme(HyveTheme::new(""));
    asked(cliclack::outro(text))
}

/// A `▲  text` line on standard error, in yellow, between questions.
pub(crate) fn warn(text: &str) {
    let g = brand::glyphs();
    let ink = Ink::stderr();
    // In a terminal, broken at spaces to its width and carried on along the
    // rail; a pipe gets one line.
    let stderr = console::Term::stderr();
    let lines = if stderr.is_term() {
        crate::term::wrap(text, usize::from(stderr.size().1).max(20) - 4)
    } else {
        vec![text.to_owned()]
    };
    for (i, line) in lines.iter().enumerate() {
        let lead = if i == 0 {
            ink.yellow(g.problem)
        } else {
            ink.dim(g.rail)
        };
        eprintln!("{lead}  {}", ink.yellow(line));
    }
}

/// Asks for a line of text. Enter on an empty field answers `default`
/// (shown as the placeholder). `check` gets the trimmed answer and says why
/// it cannot be used; the typed text then stays for editing. An answer equal
/// to `alias.0` is shown as `alias.1` on its answered line (`.` as the
/// folder's name). Returns the trimmed answer.
pub(crate) fn input(
    question: &str,
    default: &str,
    alias: Option<(String, String)>,
    check: impl Fn(&str) -> Result<(), String> + 'static,
) -> Result<String, Fail> {
    let g = brand::glyphs();
    let mut theme = HyveTheme::new(format!("enter confirms {} esc cancels", g.dot));
    theme.empty_keys = Some(format!("enter uses {default} {} esc cancels", g.dot));
    theme.alias = alias;
    cliclack::set_theme(theme);
    let answer: String = asked(
        cliclack::input(question)
            .placeholder(default)
            .default_input(default)
            .validate(move |answer: &String| check(answer.trim()))
            .interact(),
    )?;
    Ok(answer.trim().to_owned())
}

/// Asks for one of `items`: (value, label, hint). A hint is drawn on every
/// row. Starts on `initial`, or the first item.
pub(crate) fn select<T: Clone + Eq>(
    question: &str,
    items: &[(T, &str, String)],
    initial: Option<T>,
) -> Result<T, Fail> {
    let g = brand::glyphs();
    let mut theme = HyveTheme::new(list_keys(g, "enter choose"));
    theme.label_width = label_width(items.iter().map(|(_, l, _)| *l));
    cliclack::set_theme(theme);
    let mut prompt = cliclack::select(question);
    for (value, label, hint) in items {
        prompt = prompt.item(value.clone(), label, hint);
    }
    if let Some(initial) = initial {
        prompt = prompt.initial_value(initial);
    }
    asked(prompt.interact())
}

/// Asks for one or more of `items`: (value, label, hint), with `initial`
/// already on. Enter with none on says "choose at least one" and asks on.
pub(crate) fn multiselect<T: Clone + Eq>(
    question: &str,
    items: &[(T, &str, String)],
    initial: &[T],
) -> Result<Vec<T>, Fail> {
    let g = brand::glyphs();
    let mut theme = HyveTheme::new(format!(
        "{arrows} move {dot} space toggle {dot} enter confirm",
        arrows = g.arrows,
        dot = g.dot
    ));
    theme.label_width = label_width(items.iter().map(|(_, l, _)| *l));
    cliclack::set_theme(theme);
    let mut prompt = cliclack::multiselect(question).required(true);
    for (value, label, hint) in items {
        prompt = prompt.item(value.clone(), label, hint);
    }
    asked(prompt.initial_values(initial.to_vec()).interact())
}

/// Asks yes or no; `y` and `n` answer at once, Enter takes `initial`.
/// `note` follows the keys on the line under the question.
pub(crate) fn confirm(question: &str, initial: bool, note: Option<&str>) -> Result<bool, Fail> {
    confirm_aside(question, None, initial, note)
}

/// [`confirm`] with `aside` dim beside the question while it is asked: what
/// a yes does (`deletes apps/admin (4 files, all committed)`). Where the row
/// has no room for it, it is wrapped onto the lines under the question, never
/// cut.
pub(crate) fn confirm_aside(
    question: &str,
    aside: Option<&str>,
    initial: bool,
    note: Option<&str>,
) -> Result<bool, Fail> {
    let g = brand::glyphs();
    let mut keys = format!("y / n {} enter", g.dot);
    if let Some(note) = note {
        keys.push_str(&format!(" {} {note}", g.dot));
    }
    let mut theme = HyveTheme::new(keys);
    theme.aside = aside.map(|a| a.replace('·', g.dot));
    cliclack::set_theme(theme);
    asked(
        cliclack::confirm(question)
            .initial_value(initial)
            .interact(),
    )
}

/// Asks for `expected` to be typed, for a step that cannot be undone
/// (`hyve remove` of work git does not have). There is no default: Enter on
/// anything else says what to type and asks on; Esc and Ctrl-C cancel.
pub(crate) fn typed(question: &str, expected: &str) -> Result<(), Fail> {
    let (keys, empty_keys, refused) = typed_says(brand::glyphs(), expected);
    let mut theme = HyveTheme::new(keys);
    theme.empty_keys = Some(empty_keys);
    cliclack::set_theme(theme);
    let want = expected.to_owned();
    let _: String = asked(
        cliclack::input(question)
            .required(false)
            .validate(move |answer: &String| {
                if answer.trim() == want {
                    Ok(())
                } else {
                    Err(refused.clone())
                }
            })
            .interact(),
    )?;
    Ok(())
}

/// What [`typed`] says under its field: the keys while something is typed,
/// the keys while nothing is, and why another answer is refused. Esc is
/// named the same in all three, as in every question, and says nothing of
/// how many members are kept: the cancelled line says that.
fn typed_says(g: &Glyphs, expected: &str) -> (String, String, String) {
    (
        format!("type {expected} {dot} enter {dot} esc cancels", dot = g.dot),
        format!("type {expected} {} esc cancels", g.dot),
        format!("type {expected} to go on, or press esc to cancel"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn theme(ascii: bool, depth: Depth, width: usize) -> HyveTheme {
        let g = if ascii {
            brand::ascii_glyphs()
        } else {
            brand::unicode_glyphs()
        };
        let mut t = HyveTheme::with(g, Ink(depth), width, list_keys(g, "enter choose"));
        t.label_width = 14;
        t
    }

    /// What removing a member with a long name does: too long for the row
    /// of its question at 80 columns.
    const ASIDE: &str = "deletes apps/customer-portal (2 files, git does not have all of them) and drops it from members";

    fn cursor(text: &str) -> StringCursor {
        let mut c = StringCursor::default();
        for ch in text.chars() {
            c.insert(ch);
        }
        c
    }

    /// Every frame of every question, in every state.
    fn every_frame(t: &HyveTheme) -> String {
        let states = [
            ThemeState::Active,
            ThemeState::Submit,
            ThemeState::Cancel,
            ThemeState::Error(INPUT_REQUIRED.into()),
        ];
        let mut out = t.format_intro("hyve 0.1.2") + &t.format_outro("done");
        out += &t.format_outro_cancel("stopped");
        for s in &states {
            out += &t.format_header(s, "What are you building?");
            out += &t.format_input(s, &cursor("notes"));
            out += &t.format_placeholder(s, &cursor("my-app"));
            for (selected, active) in [(true, true), (false, false), (true, false)] {
                out += &t.format_select_item(s, selected, "Monorepo", "a · b");
                out += &t.format_multiselect_item(s, selected, active, "Web", "a page");
            }
            out += &t.format_confirm(s, true);
            out += &t.format_confirm(s, false);
            out += &t.format_footer_with_message(s, "");
            out += &t.format_scroll_indicator(s, true, true);
            out += &t.state_symbol(s);
        }
        out + &t.spinner_chars() + &t.format_log("a\nb", &t.warning_symbol())
    }

    /// [`theme`] with [`ASIDE`] beside its questions.
    fn with_aside(ascii: bool, depth: Depth, width: usize) -> HyveTheme {
        let mut t = theme(ascii, depth, width);
        t.aside = Some(ASIDE.into());
        t
    }

    #[test]
    fn ascii_draws_nothing_beyond_ascii() {
        for depth in [Depth::None, Depth::Basic, Depth::True] {
            for width in [40, 80, 160] {
                let all = every_frame(&with_aside(true, depth, width));
                assert!(all.is_ascii(), "{all}");
            }
        }
    }

    #[test]
    fn no_colour_writes_no_escape_codes() {
        for width in [40, 160] {
            let all = every_frame(&with_aside(false, Depth::None, width));
            assert!(!all.contains('\u{1b}'), "{all:?}");
            let colour = every_frame(&with_aside(false, Depth::Ansi256, width));
            assert!(colour.contains('\u{1b}'));
        }
    }

    /// An answered question is one line: `◇  Question · answer`, then the
    /// rail.
    #[test]
    fn an_answer_folds_to_one_line() {
        let t = theme(false, Depth::None, 80);
        let submit = ThemeState::Submit;
        let input = t.format_header(&submit, "Project name")
            + &t.format_input(&submit, &cursor("notes"))
            + &t.format_footer_with_message(&submit, "");
        assert_eq!(input, "◇  Project name · notes\n│\n");
        let mut chosen = t.format_header(&submit, "Where does the UI run?");
        for (on, label) in [(true, "Web"), (false, "Desktop"), (true, "iOS")] {
            chosen += &t.format_multiselect_item(&submit, on, false, label, "hint");
        }
        chosen += &t.format_footer_with_message(&submit, "");
        assert_eq!(chosen, "◇  Where does the UI run? · Web, iOS\n│\n");
        // A second question starts the count again.
        let again = t.format_header(&submit, "Q")
            + &t.format_multiselect_item(&submit, true, false, "Web", "")
            + &t.format_footer_with_message(&submit, "");
        assert_eq!(again, "◇  Q · Web\n│\n");
        let mut select = t.format_header(&submit, "What are you building?");
        for (on, label) in [(false, "Full-stack app"), (true, "Monorepo")] {
            select += &t.format_select_item(&submit, on, label, "hint");
        }
        select += &t.format_footer_with_message(&submit, "");
        assert_eq!(select, "◇  What are you building? · Monorepo\n│\n");
        let confirm = t.format_header(&submit, "Start hyve dev now?")
            + &t.format_confirm(&submit, false)
            + &t.format_footer_with_message(&submit, "");
        assert_eq!(confirm, "◇  Start hyve dev now? · No\n│\n");
    }

    #[test]
    fn an_answer_can_be_shown_as_its_meaning() {
        let mut t = theme(false, Depth::None, 80);
        t.alias = Some((".".into(), "notes".into()));
        assert_eq!(t.format_input(&ThemeState::Submit, &cursor(".")), "notes");
        assert_eq!(t.format_input(&ThemeState::Submit, &cursor("x")), "x");
    }

    #[test]
    fn nothing_chosen_says_choose_at_least_one() {
        let t = theme(false, Depth::None, 80);
        let error = ThemeState::Error(INPUT_REQUIRED.into());
        assert_eq!(
            t.format_footer_with_message(&error, ""),
            "└  choose at least one\n"
        );
        let other = ThemeState::Error("`1bad` cannot be a package name".into());
        assert_eq!(
            t.format_footer_with_message(&other, ""),
            "└  `1bad` cannot be a package name\n"
        );
        assert_eq!(t.format_header(&error, "Q"), "▲  Q\n");
        assert_eq!(
            t.format_footer_with_message(&ThemeState::Cancel, ""),
            "└  Cancelled; nothing was written\n"
        );
    }

    #[test]
    fn without_colour_the_cursor_is_an_underscore() {
        let t = theme(false, Depth::None, 80);
        let active = ThemeState::Active;
        assert_eq!(t.format_input(&active, &cursor("notes")), "│  notes_\n");
        assert_eq!(t.format_placeholder(&active, &cursor("my-app")), "│  _\n");
        // Inside the text a bar stands where the next letter goes, so each
        // place the cursor moves to is drawn differently.
        let mut moved = cursor("notes");
        let mut drawn = vec![t.format_input(&active, &moved)];
        for _ in 0..5 {
            moved.move_left();
            drawn.push(t.format_input(&active, &moved));
        }
        assert_eq!(
            drawn,
            [
                "│  notes_\n",
                "│  note|s\n",
                "│  not|es\n",
                "│  no|tes\n",
                "│  n|otes\n",
                "│  |notes\n",
            ]
        );
        // With colour the cursor is reverse video, not an underscore.
        let t = theme(false, Depth::Basic, 80);
        let drawn = t.format_input(&active, &cursor("notes"));
        assert!(
            drawn.contains("\u{1b}[7m") && !drawn.contains('_'),
            "{drawn:?}"
        );
    }

    #[test]
    fn the_keys_line_names_the_default_while_the_field_is_empty() {
        let mut t = theme(false, Depth::None, 80);
        t.keys = "enter confirms".into();
        t.empty_keys = Some("enter uses my-app".into());
        let active = ThemeState::Active;
        t.format_placeholder(&active, &cursor("my-app"));
        assert_eq!(
            t.format_footer_with_message(&active, ""),
            "└  enter uses my-app\n"
        );
        t.format_input(&active, &cursor("n"));
        assert_eq!(
            t.format_footer_with_message(&active, ""),
            "└  enter confirms\n"
        );
    }

    #[test]
    fn why_an_answer_is_refused_is_wrapped_not_cut() {
        let t = theme(false, Depth::None, 40);
        let why =
            "`1bad` cannot be a package name: letters, digits, `-` and `_`, starting with a letter";
        let drawn = t.format_footer_with_message(&ThemeState::Error(why.into()), "");
        assert!(drawn.lines().count() > 1, "{drawn}");
        for line in drawn.lines() {
            assert!(display_width(line) < 40, "{line:?}");
        }
        let words: Vec<&str> = drawn
            .lines()
            .map(|l| l.trim_start_matches('└').trim())
            .collect();
        assert_eq!(words.join(" "), why);
    }

    /// What a yes to `Remove customer-portal?` does is read in full: beside
    /// the question where the row has room, else on rail lines under it,
    /// each one inside the width. Lines break only at spaces, so a path
    /// that falls at the break goes to the next line whole.
    #[test]
    fn an_answered_row_fits_the_width() {
        let long = format!("Remove {}?", "a".repeat(64));
        for width in [40, 66, 79, 80] {
            let t = theme(false, Depth::None, width);
            let row = format!(
                "{}{}",
                t.format_header(&ThemeState::Submit, &long),
                t.answer("No")
            );
            assert!(display_width(&row) <= width, "{width}: {row:?}");
            assert!(row.ends_with("No"), "{row:?}");
        }
        // A multiselect's answers stop at the edge, with one `…`.
        let t = theme(false, Depth::None, 40);
        let mut row = t.format_header(&ThemeState::Submit, "Where does the UI run?");
        for platform in ["Web", "Desktop", "iOS", "Android"] {
            row.push_str(&t.format_multiselect_item(
                &ThemeState::Submit,
                true,
                false,
                platform,
                "",
            ));
        }
        assert_eq!(row, "◇  Where does the UI run? · Web, Desktop");
        let t = theme(false, Depth::None, 44);
        let mut row = t.format_header(&ThemeState::Submit, "Where does the UI run?");
        for platform in ["Web", "Desktop", "iOS", "Android"] {
            row.push_str(&t.format_multiselect_item(
                &ThemeState::Submit,
                true,
                false,
                platform,
                "",
            ));
        }
        assert_eq!(row, "◇  Where does the UI run? · Web, Desktop, …");
        // A short question keeps all of a longer answer that fits.
        let t = theme(false, Depth::None, 40);
        let row = format!(
            "{}{}",
            t.format_header(&ThemeState::Submit, "What are you building?"),
            t.answer("Monorepo")
        );
        assert_eq!(row, "◇  What are you building? · Monorepo");
    }

    #[test]
    fn the_aside_is_wrapped_under_the_question_not_cut() {
        let question = "Remove customer-portal?";
        let active = ThemeState::Active;
        assert_eq!(
            with_aside(false, Depth::None, 160).format_header(&active, question),
            format!("◆  {question}  {ASIDE}\n")
        );
        // At 30 columns `apps/customer-portal` falls at the break; at 40
        // the second of two paths does.
        let both = "deletes apps/admin, apps/customer-portal (4 files, git does not have all of them) and drops them from members";
        // A balanced layout would run these past the row by a cell or two.
        let long = format!(
            "deletes apps/{} (12 files, git does not have all of them) and drops it from members",
            "a".repeat(64)
        );
        let half = format!(
            "deletes apps/{} (12 files, git does not have all of them) and drops it from members",
            "a".repeat(50)
        );
        for (asked, aside, width) in [
            (question, ASIDE, 80),
            (question, ASIDE, 40),
            (question, ASIDE, 30),
            ("Remove admin and customer-portal?", both, 40),
            (question, long.as_str(), 79),
            (question, long.as_str(), 80),
            (question, half.as_str(), 66),
        ] {
            let mut t = theme(false, Depth::None, width);
            t.aside = Some(aside.into());
            let drawn = t.format_header(&active, asked);
            let lines: Vec<&str> = drawn.lines().collect();
            assert_eq!(lines[0], format!("◆  {asked}"), "{drawn}");
            for line in &lines {
                assert!(display_width(line) < width, "{line:?}");
            }
            let under: Vec<&str> = lines[1..]
                .iter()
                .map(|l| l.strip_prefix("│  ").unwrap_or_else(|| panic!("{drawn}")))
                .collect();
            assert_eq!(under.join(" "), aside, "{drawn}");
            assert!(!drawn.contains('…'), "{drawn}");
        }
        // Narrower than the path, the path is broken to fit the row, and
        // still nothing of the aside is lost.
        let drawn = with_aside(false, Depth::None, 20).format_header(&active, question);
        for line in drawn.lines() {
            assert!(display_width(line) < 20, "{line:?}");
        }
        let under: String = drawn
            .lines()
            .skip(1)
            .map(|l| l.strip_prefix("│  ").unwrap_or_else(|| panic!("{drawn}")))
            .collect();
        assert_eq!(under.replace(' ', ""), ASIDE.replace(' ', ""), "{drawn}");
        // The answered and the cancelled question leave it out.
        let t = with_aside(false, Depth::None, 80);
        assert_eq!(
            t.format_header(&ThemeState::Submit, "Remove admin?"),
            "◇  Remove admin? · "
        );
        assert_eq!(
            t.format_header(&ThemeState::Cancel, "Remove admin?"),
            "■  Remove admin?\n"
        );
    }

    /// Esc is named the same while the field is empty, while something is
    /// typed and after a wrong answer, on the one question that deletes.
    #[test]
    fn a_typed_confirmation_names_esc_one_way() {
        let (keys, empty, refused) = typed_says(brand::unicode_glyphs(), "billing");
        assert_eq!(keys, "type billing · enter · esc cancels");
        assert_eq!(empty, "type billing · esc cancels");
        assert_eq!(refused, "type billing to go on, or press esc to cancel");
    }

    #[test]
    fn rows_have_hints_and_fit_the_width() {
        let t = theme(false, Depth::None, 40);
        let active = ThemeState::Active;
        let on = t.format_select_item(
            &active,
            true,
            "Full-stack app",
            "UI + API server in one package",
        );
        assert!(on.starts_with("│  ● Full-stack app  UI + API"), "{on}");
        let off = t.format_select_item(&active, false, "UI app", "pages and windows");
        assert!(off.starts_with("│  ○ UI app          pages"), "{off}");
        let m = t.format_multiselect_item(&active, true, true, "Web", "a page in the browser");
        assert!(m.starts_with("│ › ◼ Web             a page"), "{m}");
        let m = t.format_multiselect_item(&active, false, false, "Desktop", "a window");
        assert!(m.starts_with("│   ◻ Desktop         a window"), "{m}");
        for row in [on, off, m, t.format_footer_with_message(&active, "")] {
            for line in row.lines() {
                assert!(display_width(line) < 40, "{line:?}");
            }
        }
    }
}
