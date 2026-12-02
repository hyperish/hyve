//! `hyve init` (`docs/01-dx-and-dsl.md` §2, "`init`이 묻는다"): asks what to
//! create when someone can answer, writes only what was chosen, and says
//! what to type next.

use std::path::{Path, PathBuf};

use hyve_diagnostics::suggest;

use crate::templates::{self, PLATFORMS, Platforms, TEMPLATES};
use crate::term::{self, Choice, accent, bold, dim, good};
use crate::{Fail, unknown_option};

const OPTIONS: [&str; 5] = ["--template", "--platforms", "--yes", "-y", "--force"];

/// What the templates are called when a person reads them, in the order of
/// [`TEMPLATES`].
const KINDS: [Choice; 3] = [
    Choice {
        label: "Full-stack app",
        hint: "a UI and its API server (serge + orbic)",
    },
    Choice {
        label: "UI app",
        hint: "a UI only (serge)",
    },
    Choice {
        label: "API server",
        hint: "an HTTP API and its database (orbic)",
    },
];

/// Where a UI runs, in the order of [`PLATFORMS`].
const PLACES: [Choice; 4] = [
    Choice {
        label: "Web",
        hint: "a page in the browser",
    },
    Choice {
        label: "Desktop",
        hint: "a window on macOS, Windows and Linux",
    },
    Choice {
        label: "iOS",
        hint: "an Xcode project (building needs a Mac)",
    },
    Choice {
        label: "Android",
        hint: "a native activity (building needs the Android SDK)",
    },
];

/// The name `hyve init` offers when it asks for one.
const DEFAULT_NAME: &str = "my-app";

#[derive(Default)]
struct Options {
    path: Option<String>,
    template: Option<&'static str>,
    platforms: Option<Platforms>,
    yes: bool,
    force: bool,
}

fn parse(args: &[String]) -> Result<Options, Fail> {
    let mut o = Options::default();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--template" => {
                let Some(t) = it.next() else {
                    return Err(Fail::Usage(
                        "`--template` needs a name".into(),
                        Some(format!("one of {}", TEMPLATES.join(", "))),
                    ));
                };
                let Some(known) = TEMPLATES.iter().find(|k| **k == t.as_str()) else {
                    let help = suggest(t, TEMPLATES)
                        .map(|s| format!("did you mean `{s}`?"))
                        .or_else(|| Some(format!("templates: {}", TEMPLATES.join(", "))));
                    return Err(Fail::Usage(format!("unknown template `{t}`"), help));
                };
                o.template = Some(known);
            }
            "--platforms" => {
                let Some(list) = it.next() else {
                    return Err(Fail::Usage(
                        "`--platforms` needs a list".into(),
                        Some(format!("any of {}, comma-separated", PLATFORMS.join(", "))),
                    ));
                };
                o.platforms = Some(platforms(list)?);
            }
            "--yes" | "-y" => o.yes = true,
            "--force" => o.force = true,
            a if !a.starts_with('-') && o.path.is_none() => o.path = Some(a.to_owned()),
            other => return Err(unknown_option("init", other, &OPTIONS)),
        }
    }
    if o.template == Some("orbic-service") && o.platforms.is_some() {
        return Err(Fail::Usage(
            "`--platforms` says where a UI runs, and `orbic-service` has none".into(),
            Some("leave `--platforms` out, or use `--template fullstack`".into()),
        ));
    }
    Ok(o)
}

/// A `--platforms` list.
fn platforms(list: &str) -> Result<Platforms, Fail> {
    let mut on = [false; 4];
    for name in list.split(',').map(str::trim).filter(|n| !n.is_empty()) {
        let Some(i) = PLATFORMS.iter().position(|known| *known == name) else {
            let help = suggest(name, PLATFORMS)
                .map(|s| format!("did you mean `{s}`?"))
                .or_else(|| Some(format!("platforms: {}", PLATFORMS.join(", "))));
            return Err(Fail::Usage(format!("unknown platform `{name}`"), help));
        };
        on[i] = true;
    }
    let chosen = Platforms::from_flags(on);
    if !chosen.any() {
        return Err(Fail::Usage(
            "`--platforms` needs at least one platform".into(),
            Some(format!("any of {}, comma-separated", PLATFORMS.join(", "))),
        ));
    }
    Ok(chosen)
}

/// The package name a directory gives: its last component.
fn package_name(dir: &Path) -> String {
    dir.components()
        .filter_map(|c| match c {
            std::path::Component::Normal(n) => Some(n.to_string_lossy().into_owned()),
            _ => None,
        })
        .next_back()
        .unwrap_or_default()
}

fn bad_name(name: &str) -> Fail {
    Fail::Usage(
        format!("`{name}` cannot be a package name (the directory names the package)"),
        Some("use letters, digits, `-` and `_`, starting with a letter: `hyve init my-app`".into()),
    )
}

/// Nothing was written because the answer was Esc or the input ended.
fn cancelled() -> Fail {
    Fail::Failed("cancelled; nothing was written".into(), None)
}

fn asking_failed(e: std::io::Error) -> Fail {
    Fail::Failed(
        format!("could not read the answer: {e}"),
        Some("`hyve init --yes` uses the defaults without asking".into()),
    )
}

pub(crate) fn run(args: &[String]) -> Result<(), Fail> {
    let o = parse(args)?;
    let cwd = std::env::current_dir()
        .map_err(|e| Fail::Failed(format!("no working directory: {e}"), None))?;
    // Someone can answer, and did not say not to ask.
    let asking = term::interactive() && !o.yes;
    let asks_anything = asking
        && (o.path.is_none()
            || o.template.is_none()
            || (o.platforms.is_none() && o.template != Some("orbic-service")));
    if asks_anything {
        println!(
            "{} {}  {}",
            bold("hyve"),
            env!("CARGO_PKG_VERSION"),
            dim("new project")
        );
        println!();
    }

    // 1. Where, which is also the name.
    let path = match &o.path {
        Some(p) => Some(p.clone()),
        None if asking => {
            let here = package_name(&cwd);
            let answer = term::text("Project name", DEFAULT_NAME, |answer| {
                let name = if answer == "." { here.as_str() } else { answer };
                if answer != "." && (answer.contains('/') || answer.contains('\\')) {
                    return Err("a name, not a path (`hyve init <path>` takes a path)".into());
                }
                if !templates::valid_name(name) {
                    return Err(format!(
                        "`{name}` cannot be a package name: letters, digits, `-` and `_`, starting with a letter"
                    ));
                }
                if answer != "." && cwd.join(answer).exists() {
                    return Err(format!("`{answer}` is already here; choose another name"));
                }
                Ok(())
            })
            .map_err(asking_failed)?
            .ok_or_else(cancelled)?;
            (answer != ".").then_some(answer)
        }
        // Nobody to ask: this folder, as before.
        None => None,
    };
    let dir: PathBuf = match &path {
        Some(p) => cwd.join(p),
        None => cwd.clone(),
    };
    let name = package_name(&dir);
    if !templates::valid_name(&name) {
        return Err(bad_name(&name));
    }

    // 2. What to build.
    let template = match o.template {
        Some(t) => t,
        None if asking => {
            let chosen = term::select("What are you building?", &KINDS, 0)
                .map_err(asking_failed)?
                .ok_or_else(cancelled)?;
            TEMPLATES[chosen]
        }
        None => TEMPLATES[0],
    };
    let ui = template != "orbic-service";

    // 3. Where its UI runs.
    let platforms = match o.platforms {
        _ if !ui => Platforms::default(),
        Some(p) => p,
        None if asking => {
            let mut on = Platforms::DEFAULT.flags();
            term::multiselect("Where does the UI run?", &PLACES, &mut on)
                .map_err(asking_failed)?
                .ok_or_else(cancelled)?;
            Platforms::from_flags(on)
        }
        None => Platforms::DEFAULT,
    };

    let files = templates::render(template, &name, platforms);
    let taken: Vec<&str> = files
        .iter()
        .filter(|(p, _)| dir.join(p).exists())
        .map(|(p, _)| p.as_str())
        .collect();
    if !taken.is_empty() && !o.force {
        return Err(Fail::Failed(
            format!(
                "{} already exist{} in {}: {}",
                if taken.len() == 1 { "a file" } else { "files" },
                if taken.len() == 1 { "s" } else { "" },
                dir.display(),
                taken.join(", ")
            ),
            Some("nothing was written; `--force` overwrites them".into()),
        ));
    }
    for (p, text) in &files {
        let target = dir.join(p);
        let written = target
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&target, text));
        if let Err(e) = written {
            return Err(Fail::Failed(format!("{}: {e}", target.display()), None));
        }
    }

    report(&Created {
        name: &name,
        path: path.as_deref(),
        template,
        platforms,
        files: files.len(),
        // Say so when the choice was the default and nobody was asked.
        defaulted: !asking && (o.template.is_none() || (ui && o.platforms.is_none())),
    });
    Ok(())
}

struct Created<'a> {
    name: &'a str,
    path: Option<&'a str>,
    template: &'a str,
    platforms: Platforms,
    files: usize,
    defaulted: bool,
}

/// What was made, in a few words: "full-stack app for web, desktop".
fn kind(template: &str, platforms: Platforms) -> String {
    match template {
        "orbic-service" => "API server".to_owned(),
        "serge-app" => format!("UI app for {}", platforms.names().join(", ")),
        _ => format!("full-stack app for {}", platforms.names().join(", ")),
    }
}

/// What `hyve dev` starts for this project, in a few words. `None` when it
/// has nothing to run on this machine (a phone app only).
fn starts(template: &str, platforms: Platforms) -> Option<String> {
    let mut parts = Vec::new();
    if template != "serge-app" {
        parts.push("the API server");
    }
    if template != "orbic-service" {
        if platforms.web {
            parts.push("the page");
        }
        if platforms.desktop {
            parts.push("the desktop window");
        }
        if !platforms.web && !platforms.desktop {
            return (template == "fullstack").then(|| "the API server".to_owned());
        }
    }
    Some(match parts.as_slice() {
        [one] => (*one).to_owned(),
        [first, second] => format!("{first} and {second}"),
        [first, middle, last] => format!("{first}, {middle} and {last}"),
        _ => parts.join(", "),
    })
}

fn report(c: &Created) {
    let s = term::symbols();
    let what = kind(c.template, c.platforms);
    println!();
    println!(
        "{} Created {} {} {what}",
        good(s.done),
        bold(c.name),
        dim(s.dot),
    );
    let place = c
        .path
        .map_or_else(|| "this folder".to_owned(), |p| format!("./{p}"));
    let files = format!("{} files in {place}", c.files);
    if c.defaulted {
        println!(
            "  {}",
            dim(format!(
                "{files} (the defaults; `hyve init --help` lists the choices)"
            ))
        );
    } else {
        println!("  {}", dim(files));
    }
    println!();
    println!("{}", bold("Next:"));
    if let Some(p) = c.path {
        println!("  {}", accent(format!("cd {p}")));
    }
    match starts(c.template, c.platforms) {
        Some(what) => {
            println!(
                "  {}   {}",
                accent("hyve dev"),
                dim(format!("starts {what}; reloads when you save"))
            );
        }
        None => {
            let format = if c.platforms.ios { "ios-sim" } else { "apk" };
            println!(
                "  {}   {}",
                accent(format!("hyve build --format {format}")),
                dim("builds the app; README.md says what it needs")
            );
        }
    }
    println!();
    println!(
        "{}",
        dim("The first `hyve dev` installs the build tools it lacks (a few minutes, once).")
    );
    println!(
        "{}",
        dim("`hyve dev --no-install` only says what is missing. README.md has more.")
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn options_give_every_answer() {
        let o = parse(&args(&[
            "notes",
            "--template",
            "serge-app",
            "--platforms",
            "web, ios",
            "-y",
        ]))
        .ok()
        .unwrap();
        assert_eq!(o.path.as_deref(), Some("notes"));
        assert_eq!(o.template, Some("serge-app"));
        assert_eq!(
            o.platforms,
            Some(Platforms::from_flags([true, false, true, false]))
        );
        assert!(o.yes && !o.force);
    }

    #[test]
    fn a_platform_must_be_known_and_a_server_has_none() {
        assert!(parse(&args(&["--platforms", "web,tv"])).is_err());
        assert!(parse(&args(&["--platforms", ","])).is_err());
        assert!(parse(&args(&["--platforms"])).is_err());
        assert!(
            parse(&args(&[
                "--template",
                "orbic-service",
                "--platforms",
                "web"
            ]))
            .is_err()
        );
    }

    #[test]
    fn what_was_made_and_what_dev_starts() {
        let web = Platforms::DEFAULT;
        let all = Platforms::from_flags([true; 4]);
        let phone = Platforms::from_flags([false, false, true, false]);
        assert_eq!(kind("fullstack", web), "full-stack app for web");
        assert_eq!(
            kind("serge-app", all),
            "UI app for web, desktop, ios, android"
        );
        assert_eq!(kind("orbic-service", web), "API server");
        assert_eq!(
            starts("fullstack", web).as_deref(),
            Some("the API server and the page")
        );
        assert_eq!(
            starts("fullstack", all).as_deref(),
            Some("the API server, the page and the desktop window")
        );
        assert_eq!(starts("serge-app", web).as_deref(), Some("the page"));
        assert_eq!(
            starts("orbic-service", web).as_deref(),
            Some("the API server")
        );
        assert_eq!(starts("serge-app", phone), None);
        assert_eq!(
            starts("fullstack", phone).as_deref(),
            Some("the API server")
        );
    }
}
