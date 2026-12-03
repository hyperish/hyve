//! `hyve --help` and `hyve <command> --help` (`docs/01-dx-and-dsl.md` §2,
//! "터미널 출력"): one line per command in the overview, and a command's
//! options on its own page.

use crate::term::{accent, bold, dim};

/// A command as its help shows it.
pub(crate) struct Page {
    pub(crate) name: &'static str,
    pub(crate) summary: &'static str,
    usage: &'static [&'static str],
    options: &'static [(&'static str, &'static str)],
    notes: &'static [&'static str],
}

/// The commands, in the order a new project meets them.
pub(crate) const PAGES: [Page; 7] = [
    Page {
        name: "init",
        summary: "create a project (asks what to build)",
        usage: &["hyve init [<path>] [options]"],
        options: &[
            ("<path>", "the folder to create; its name names the package"),
            (
                "--template <name>",
                "fullstack (UI and its API server), serge-app (UI only), orbic-service (API server only)",
            ),
            (
                "--platforms <list>",
                "where the UI runs, comma-separated: web, desktop, ios, android",
            ),
            ("-y, --yes", "do not ask; use the defaults (fullstack, web)"),
            ("--force", "overwrite files that are already there"),
        ],
        notes: &[
            "In a terminal, `hyve init` asks for whatever the options leave out.",
            "Elsewhere (scripts, CI) it asks nothing and uses the defaults.",
        ],
    },
    Page {
        name: "dev",
        summary: "run the project locally, reloading on save",
        usage: &["hyve dev [options]"],
        options: &[
            ("--web", "only the page in the browser (and the server)"),
            ("--native", "only the desktop window (and the server)"),
            (
                "--no-install",
                "do not install missing tools; say what is missing",
            ),
            (
                "--verbose",
                "show every line the build tools print, as they print it",
            ),
        ],
        notes: &[
            "With no option it starts what the project has: the server, the page, the window.",
            "The first run installs the build tools it lacks, which takes a few minutes.",
            "Ctrl-C stops everything.",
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

fn rows(rows: &[(&str, &str)]) {
    let width = rows
        .iter()
        .map(|(left, _)| left.chars().count())
        .max()
        .unwrap_or(0);
    for (left, right) in rows {
        // Padding is added outside the styled text: escapes have no width.
        let pad = " ".repeat(width - left.chars().count());
        println!("  {}{pad}   {right}", accent(left));
    }
}

/// `hyve --help`, and what bare `hyve` shows.
pub(crate) fn overview() {
    println!(
        "{} {}  {}",
        bold("hyve"),
        env!("CARGO_PKG_VERSION"),
        dim("the Hyperish workflow on top of Cargo")
    );
    println!();
    println!("{} hyve <command> [options]", bold("Usage:"));
    println!();
    println!("{}", bold("Commands:"));
    let commands: Vec<(&str, &str)> = PAGES.iter().map(|p| (p.name, p.summary)).collect();
    rows(&commands);
    println!();
    println!("{}", bold("Options:"));
    rows(&[
        (
            "-h, --help",
            "this help; `hyve <command> --help` for one command",
        ),
        ("-V, --version", "the version"),
    ]);
    println!();
    println!(
        "{} {} then {}",
        dim("New here?"),
        accent("hyve init"),
        accent("hyve dev")
    );
    println!(
        "{}",
        dim("Exit codes: 0 success, 1 failure, 2 usage error. A failed cargo run keeps its own.")
    );
}

/// `hyve <command> --help`.
pub(crate) fn command(page: &Page) {
    println!(
        "{} {}  {}",
        bold("hyve"),
        bold(page.name),
        dim(page.summary)
    );
    println!();
    println!("{}", bold("Usage:"));
    for usage in page.usage {
        println!("  {usage}");
    }
    if !page.options.is_empty() {
        println!();
        println!("{}", bold("Options:"));
        rows(page.options);
    }
    if !page.notes.is_empty() {
        println!();
        for note in page.notes {
            println!("{note}");
        }
    }
}

/// The page of `name`, if it is a command.
pub(crate) fn page(name: &str) -> Option<&'static Page> {
    PAGES.iter().find(|p| p.name == name)
}
