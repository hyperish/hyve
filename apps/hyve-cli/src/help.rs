//! `hyve --help` and `hyve <command> --help` (`docs/01-dx-and-dsl.md` §2,
//! "터미널 출력"): one line per command in the overview, and a command's
//! options on its own page.

use textwrap::core::display_width;

use crate::term::{accent, bold, dim};

/// A command as its help shows it.
pub(crate) struct Page {
    pub(crate) name: &'static str,
    pub(crate) summary: &'static str,
    usage: &'static [&'static str],
    options: &'static [(&'static str, &'static str)],
    /// Paragraphs, each wrapped to the window.
    notes: &'static [&'static str],
}

/// The options of `new` and `init`, after a first row that says what
/// `<path>` is for that command.
macro_rules! making {
    ($path:expr) => {
        &[
            ("<path>", $path),
            (
                "--template <name>",
                "fullstack (UI and its API server), serge-app (UI only), orbic-service (API server only), monorepo (apps/web, apps/api, crates/shared)",
            ),
            (
                "--platforms <list>",
                "where the UI runs, comma-separated: web, desktop, ios, android",
            ),
            (
                "--dev",
                "start `hyve dev` in the new project when it is written",
            ),
            ("--no-dev", "do not ask whether to start `hyve dev`"),
            (
                "--standalone",
                "inside another Cargo workspace: make a project of its own (and keep it out of that workspace's members)",
            ),
            ("-y, --yes", "do not ask; use the defaults (fullstack, web)"),
            ("--force", "overwrite files that are already there"),
        ]
    };
}

/// The commands, in the order a new project meets them.
pub(crate) const PAGES: [Page; 10] = [
    Page {
        name: "new",
        summary: "create a project in a new folder (asks what to build)",
        usage: &["hyve new [<path>] [options]"],
        options: making!("the folder to create (`.` is this one); its name names the project"),
        notes: &[
            "In a terminal, `hyve new` asks for the name (when no path is given) and whatever the options leave out, then whether to start `hyve dev` now. Esc or Ctrl-C at any question writes nothing.",
            "Elsewhere (scripts, CI) or with --yes it asks nothing: give the path, and it uses the defaults.",
        ],
    },
    Page {
        name: "init",
        summary: "create a project in this folder (asks what to build)",
        usage: &["hyve init [<path>] [options]"],
        options: making!("another folder to create it in; the folder's name names the project"),
        notes: &[
            "In a terminal, `hyve init` asks for whatever the options leave out, then whether to start `hyve dev` now. Esc or Ctrl-C at any question writes nothing.",
            "Elsewhere (scripts, CI) it asks nothing and uses the defaults.",
            "`hyve new <name>` makes a new folder instead.",
        ],
    },
    Page {
        name: "add",
        summary: "add an app or a library to a monorepo",
        usage: &["hyve add [ui|api|lib] [<name>] [options]"],
        options: &[
            (
                "ui <name>",
                "a serge UI app in apps/<name>; its page gets the next free port from 8080",
            ),
            (
                "api <name>",
                "an orbic API server in apps/<name> (GET /v1/health), on the next free port from 3001",
            ),
            (
                "lib <name>",
                "a library in crates/<name>, in [workspace.dependencies] for the apps to use",
            ),
            (
                "--platforms <list>",
                "ui: where it runs, comma-separated: web, desktop, ios, android (default web)",
            ),
            ("--port <n>", "ui, api: the port `hyve dev` serves it on"),
            (
                "--api <server>",
                "ui: the API server its /v1 reaches under `hyve dev`",
            ),
            ("-y, --yes", "do not ask; use the defaults"),
        ],
        notes: &[
            "It edits only the root Cargo.toml's [workspace] members (and [workspace.dependencies] for a library), and changes nothing when `cargo metadata` does not accept the result.",
            "In a terminal it asks for whatever the arguments leave out.",
            "Start a monorepo with `hyve new <name> --template monorepo`.",
        ],
    },
    Page {
        name: "remove",
        summary: "remove apps or libraries from a monorepo",
        usage: &["hyve remove [<name|path>...] [options]"],
        options: &[
            (
                "<name|path>",
                "a member's package name or folder; several go together: hyve remove web api shared",
            ),
            ("-y, --yes", "do not ask; needed outside a terminal"),
            (
                "--force",
                "also delete work git does not have (uncommitted or untracked files)",
            ),
            (
                "--keep-files",
                "take it out of members and into [workspace] exclude; keep its folder",
            ),
        ],
        notes: &[
            "It refuses while another member depends on one it would remove, and keeps the last member.",
            "Before it deletes work git does not have, a terminal asks you to type the name.",
            "The workspace's migrations/ and database stay.",
        ],
    },
    Page {
        name: "dev",
        summary: "run the project locally, reloading on save",
        usage: &["hyve dev [<app>...] [--web] [--native] [--no-install] [--verbose] [--timings]"],
        options: &[
            ("<app>", "only these UI apps (every server still runs)"),
            ("--web", "only the pages in the browser (and the servers)"),
            ("--native", "only the desktop windows (and the servers)"),
            (
                "--no-install",
                "do not install missing tools; say what is missing",
            ),
            (
                "--verbose",
                "show every line the build tools print, as they print it",
            ),
            (
                "--timings",
                "write where the time went to target/hyve/dev-timings.json",
            ),
        ],
        notes: &[
            "With no option it starts what the project has: the servers, the pages, the windows.",
            "Ports come from [package.metadata.hyve] dev-port and server-port; a taken one moves.",
            "The first run installs the build tools it lacks, which takes a few minutes.",
            "Keys in a terminal: h help, o open, u addresses, r restart, c clear, q quit.",
            "q or Ctrl-C stops everything. q exits 0; a signal n exits 128+n (Ctrl-C 130).",
        ],
    },
    Page {
        name: "test",
        summary: "run the workspace's tests",
        usage: &["hyve test [-p <package>]... [--release] [-- <test args>...]"],
        options: &[
            ("-p, --package <name>", "only this package (repeatable)"),
            ("--release", "test the optimized build"),
            ("-- <args>", "passed to the tests"),
        ],
        notes: &["Server features a package declares are turned on for its tests."],
    },
    Page {
        name: "build",
        summary: "build for release, and package",
        usage: &["hyve build [-p <package>]... [--debug] [--format <list>]"],
        options: &[
            ("-p, --package <name>", "only this package (repeatable)"),
            ("--debug", "an unoptimized build"),
            (
                "--format <list>",
                "packages to make: app, dmg, wix, nsis, deb, appimage, apk, aab, ios-sim, ipa",
            ),
        ],
        notes: &["A server a package declares is built too, with the features it declares."],
    },
    Page {
        name: "lint",
        summary: "check formatting, Clippy and API compatibility",
        usage: &[
            "hyve lint",
            "hyve lint --schema <baseline> <current>",
            "hyve lint --expand [cargo expand options]",
        ],
        options: &[
            (
                "--schema <baseline> <current>",
                "compare two local OpenAPI documents",
            ),
            (
                "--expand",
                "print the current package's Rust with macros expanded",
            ),
        ],
        notes: &[],
    },
    Page {
        name: "codegen",
        summary: "run the frameworks' code generation",
        usage: &["hyve codegen [--check]"],
        options: &[(
            "--check",
            "fail if generated files are out of date, without writing",
        )],
        notes: &[],
    },
    Page {
        name: "update",
        summary: "sign or apply desktop update deltas",
        usage: &["hyve update keygen|create|apply"],
        options: &[],
        notes: &["`hyve update --help` shows each step's arguments."],
    },
];

/// The width help is laid out for: one less than the terminal's, so that
/// a full line never wraps; 79 into a pipe.
fn width() -> usize {
    usize::from(console::Term::stdout().size().1).max(40) - 1
}

/// `text` on lines of at most `room` cells, broken only at spaces, so that
/// an option or a path stays whole, and never inside backticks, so that a
/// command (`cargo metadata`) does.
fn wrap(text: &str, room: usize) -> Vec<String> {
    let mut quoted = false;
    let kept: String = text
        .chars()
        .map(|c| {
            quoted ^= c == '`';
            if quoted && c == ' ' { '\u{a0}' } else { c }
        })
        .collect();
    // First fit: the balanced layout textwrap otherwise picks lets a line
    // run past `room` when that looks better.
    let options = textwrap::Options::new(room.max(10))
        .wrap_algorithm(textwrap::WrapAlgorithm::FirstFit)
        .word_separator(textwrap::WordSeparator::AsciiSpace)
        .word_splitter(textwrap::WordSplitter::NoHyphenation);
    textwrap::wrap(&kept, options)
        .iter()
        .map(|line| line.replace('\u{a0}', " "))
        .collect()
}

/// Two columns, the text of each row wrapped under its own column; on a
/// window too narrow for that, under its row's name.
fn rows(out: &mut String, rows: &[(&str, &str)], width: usize) {
    let left = rows
        .iter()
        .map(|(left, _)| display_width(left))
        .max()
        .unwrap_or(0);
    let column = 2 + left + 3;
    let beside = width.saturating_sub(column) >= 24;
    for (name, text) in rows {
        // Padding is added outside the styled text: escapes have no width.
        let pad = " ".repeat(left - display_width(name));
        if beside {
            for (i, line) in wrap(text, width - column).iter().enumerate() {
                if i == 0 {
                    out.push_str(&format!("  {}{pad}   {line}\n", accent(name)));
                } else {
                    out.push_str(&format!("{}{line}\n", " ".repeat(column)));
                }
            }
        } else {
            out.push_str(&format!("  {}\n", accent(name)));
            for line in wrap(text, width.saturating_sub(6)) {
                out.push_str(&format!("      {line}\n"));
            }
        }
    }
}

/// A paragraph, wrapped; `indent` before each line after the first.
fn paragraph(out: &mut String, text: &str, width: usize, indent: &str, dimmed: bool) {
    for (i, line) in wrap(text, width.saturating_sub(indent.len()))
        .iter()
        .enumerate()
    {
        let lead = if i == 0 { "" } else { indent };
        if dimmed {
            out.push_str(&format!("{lead}{}\n", dim(line)));
        } else {
            out.push_str(&format!("{lead}{line}\n"));
        }
    }
}

/// A page's first line: `left` (`left_width` cells) and what it is about,
/// which goes on lines of its own when the window has no room for both.
fn head(out: &mut String, left: &str, left_width: usize, about: &str, width: usize) {
    if left_width + 2 + display_width(about) <= width {
        out.push_str(&format!("{left}  {}\n\n", dim(about)));
    } else {
        out.push_str(&format!("{left}\n"));
        paragraph(out, about, width, "", true);
        out.push('\n');
    }
}

/// `hyve --help`, and what bare `hyve` shows.
pub(crate) fn overview() {
    print!("{}", overview_text(width()));
}

fn overview_text(width: usize) -> String {
    let mut out = String::new();
    let version = env!("CARGO_PKG_VERSION");
    head(
        &mut out,
        &format!("{} {version}", bold("hyve")),
        display_width(&format!("hyve {version}")),
        "the Hyperish workflow on top of Cargo",
        width,
    );
    out.push_str(&format!("{} hyve <command> [options]\n\n", bold("Usage:")));
    out.push_str(&format!("{}\n", bold("Commands:")));
    let commands: Vec<(&str, &str)> = PAGES.iter().map(|p| (p.name, p.summary)).collect();
    rows(&mut out, &commands, width);
    out.push_str(&format!("\n{}\n", bold("Options:")));
    rows(
        &mut out,
        &[
            (
                "-h, --help",
                "this help; `hyve <command> --help` for one command",
            ),
            ("-V, --version", "the version"),
        ],
        width,
    );
    out.push_str(&format!(
        "\n{} {} then {}\n",
        dim("New here?"),
        accent("hyve new"),
        accent("hyve dev")
    ));
    paragraph(&mut out, EXIT_CODES, width, "", true);
    out
}

/// What the exit codes say, in the overview.
const EXIT_CODES: &str = "Exit codes: 0 success, 1 failure, 2 usage error; `hyve dev` stopped by a signal exits 128+n (Ctrl-C 130). A failed cargo run keeps its own.";

/// `hyve <command> --help`.
pub(crate) fn command(page: &Page) {
    print!("{}", page_text(page, width()));
}

fn page_text(page: &Page, width: usize) -> String {
    let mut out = String::new();
    head(
        &mut out,
        &format!("{} {}", bold("hyve"), bold(page.name)),
        display_width(&format!("hyve {}", page.name)),
        page.summary,
        width,
    );
    out.push_str(&format!("{}\n", bold("Usage:")));
    for usage in page.usage {
        out.push_str("  ");
        paragraph(&mut out, usage, width.saturating_sub(2), "      ", false);
    }
    if !page.options.is_empty() {
        out.push_str(&format!("\n{}\n", bold("Options:")));
        rows(&mut out, page.options, width);
    }
    if !page.notes.is_empty() {
        out.push('\n');
        for note in page.notes {
            paragraph(&mut out, note, width, "", false);
        }
    }
    out
}

/// The page of `name`, if it is a command.
pub(crate) fn page(name: &str) -> Option<&'static Page> {
    PAGES.iter().find(|p| p.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every page fits the window it is laid out for, so a terminal never
    /// breaks a word of it: the default 80 columns, and 61.
    #[test]
    fn every_page_fits_its_width() {
        for width in [79, 60] {
            let mut texts = vec![("overview", overview_text(width))];
            texts.extend(PAGES.iter().map(|p| (p.name, page_text(p, width))));
            for (name, text) in texts {
                for line in text.lines() {
                    assert!(
                        console::measure_text_width(line) <= width,
                        "{name} at {width}: {line:?}\n{text}"
                    );
                }
            }
        }
        // A wrapped description goes on under its own column.
        for name in ["new", "init"] {
            let text = page_text(page(name).unwrap(), 79);
            let template = text.lines().position(|l| l.contains("--template")).unwrap();
            let next = text.lines().nth(template + 1).unwrap();
            assert!(
                next.starts_with(&" ".repeat(23)) && !next.trim().starts_with('-'),
                "{text}"
            );
        }
        // A command in backticks is never broken.
        for text in PAGES.iter().map(|p| page_text(p, 79)) {
            for line in text.lines() {
                assert_eq!(line.matches('`').count() % 2, 0, "{line:?}\n{text}");
            }
        }
        // On the narrowest window, the title goes above what the command
        // does.
        let mut texts = vec![overview_text(39)];
        texts.extend(PAGES.iter().map(|p| page_text(p, 39)));
        for text in texts {
            for line in text.lines().take_while(|l| !l.is_empty()) {
                assert!(console::measure_text_width(line) <= 39, "{line:?}\n{text}");
            }
        }
        assert!(overview_text(79).contains("128+n"));
        assert!(page_text(page("dev").unwrap(), 79).contains("128+n"));
    }
}
