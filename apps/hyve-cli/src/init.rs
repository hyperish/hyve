//! `hyve new` and `hyve init` (`docs/01-dx-and-dsl.md` §2, "`init`이
//! 묻는다" and "`new`와 `init`"): ask what to create when someone can answer
//! (what it is, where its UI runs, whether to start `hyve dev` now, and for
//! `new` without a path the name), write only what was chosen, and say what
//! to type next. `new` makes a new folder, as `cargo new` does; `init` makes
//! the project in this folder (or the path given), as `cargo init` does.
//!
//! The questions are [`crate::theme`]'s and draw on standard error; the
//! result goes to standard output. Without a terminal nothing is asked and
//! the result is the plain block scripts and CI have always read.

use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use hyve_diagnostics::suggest;
use textwrap::core::display_width;

use crate::brand::{self, Hue};
use crate::manifest;
use crate::templates::{self, PLATFORMS, Platforms, TEMPLATES};
use crate::term::{self, accent, bold, dim, good, wrap};
use crate::theme::{self, Ink};
use crate::{Fail, unknown_option};

const OPTIONS: [&str; 8] = [
    "--template",
    "--platforms",
    "--dev",
    "--no-dev",
    "--standalone",
    "--yes",
    "-y",
    "--force",
];

/// What the templates are called when a person reads them, in the order of
/// [`TEMPLATES`]: (label, hint). A `·` in a hint is drawn as the terminal's
/// separator glyph.
const KINDS: [(&str, &str); 4] = [
    (
        "Full-stack app",
        "UI + API server in one package · serge + orbic",
    ),
    ("UI app", "pages and windows · serge only"),
    ("API server", "HTTP API + database (WAS) · orbic only"),
    (
        "Monorepo",
        "apps/web, apps/api, crates/shared · grows with hyve add",
    ),
];

/// Where a UI runs, in the order of [`PLATFORMS`]: (label, hint). `hyve add
/// ui` asks the same.
pub(crate) const PLACES: [(&str, &str); 4] = [
    ("Web", "a page in the browser"),
    ("Desktop", "a window on macOS, Windows and Linux"),
    ("iOS", "an Xcode project (building needs a Mac)"),
    (
        "Android",
        "a native activity (building needs the Android SDK)",
    ),
];

/// The name `hyve new` offers when it asks for one.
const DEFAULT_NAME: &str = "my-app";

#[derive(Default)]
struct Options {
    /// `new` or `init`, as the result and the refusals name the command.
    command: &'static str,
    path: Option<String>,
    template: Option<&'static str>,
    platforms: Option<Platforms>,
    /// `--dev` (`Some(true)`) or `--no-dev` (`Some(false)`).
    dev: Option<bool>,
    standalone: bool,
    yes: bool,
    force: bool,
}

fn parse(command: &'static str, args: &[String]) -> Result<Options, Fail> {
    let mut o = Options {
        command,
        ..Options::default()
    };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        // `--template=x` as well as `--template x`.
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) if matches!(flag, "--template" | "--platforms") => {
                (flag, Some(value.to_owned()))
            }
            _ => (arg.as_str(), None),
        };
        match flag {
            "--template" => {
                let Some(t) = inline.or_else(|| it.next().cloned()) else {
                    return Err(Fail::Usage(
                        "`--template` needs a name".into(),
                        Some(format!("one of {}", TEMPLATES.join(", "))),
                    ));
                };
                let Some(known) = TEMPLATES.iter().find(|k| **k == t.as_str()) else {
                    let help = suggest(&t, TEMPLATES)
                        .map(|s| format!("did you mean `{s}`?"))
                        .or_else(|| Some(format!("templates: {}", TEMPLATES.join(", "))));
                    return Err(Fail::Usage(format!("unknown template `{t}`"), help));
                };
                o.template = Some(known);
            }
            "--platforms" => {
                let Some(list) = inline.or_else(|| it.next().cloned()) else {
                    return Err(Fail::Usage(
                        "`--platforms` needs a list".into(),
                        Some(format!("any of {}, comma-separated", PLATFORMS.join(", "))),
                    ));
                };
                o.platforms = Some(platforms(&list)?);
            }
            "--dev" | "--no-dev" => {
                let dev = flag == "--dev";
                if o.dev.is_some_and(|before| before != dev) {
                    return Err(Fail::Usage(
                        "`--dev` and `--no-dev` say opposite things".into(),
                        Some("give one of them".into()),
                    ));
                }
                o.dev = Some(dev);
            }
            "--standalone" => o.standalone = true,
            "--yes" | "-y" => o.yes = true,
            "--force" => o.force = true,
            a if !a.starts_with('-') && o.path.is_none() => o.path = Some(a.to_owned()),
            _ => return Err(unknown_option(command, arg, &OPTIONS)),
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
pub(crate) fn platforms(list: &str) -> Result<Platforms, Fail> {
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
pub(crate) fn package_name(dir: &Path) -> String {
    dir.components()
        .filter_map(|c| match c {
            Component::Normal(n) => Some(n.to_string_lossy().into_owned()),
            _ => None,
        })
        .next_back()
        .unwrap_or_default()
}

/// `path` with `.` and `..` resolved by name, so that walking its parents
/// walks the folders it is really in.
fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// Where a project is made.
struct Place {
    /// The folder: absolute, with `.` and `..` resolved.
    dir: PathBuf,
    /// What `cd` takes there from the working directory: `notes`,
    /// `../notes`, `~/code/notes`. `None` for the working directory itself.
    cd: Option<String>,
    /// Whether it is below the working directory.
    below: bool,
}

impl Place {
    /// The folder `path` names from `cwd` (resolved already); `cwd` itself
    /// for none. `..` is the folder above, named as that folder is.
    fn new(cwd: &Path, path: Option<&str>) -> Place {
        let dir = lexical(&cwd.join(path.unwrap_or(".")));
        // An absolute path is compared as the folder it is (`/tmp` is
        // `/private/tmp` on macOS, as the working directory says); a
        // relative one as it was typed.
        let absolute = path.is_some_and(|p| Path::new(p).is_absolute());
        let (from, to) = if absolute {
            (real(cwd), real(&dir))
        } else {
            (cwd.to_path_buf(), dir.clone())
        };
        if to == from {
            return Place {
                dir,
                cd: None,
                below: false,
            };
        }
        let below = to.starts_with(&from);
        let cd = if below || !absolute {
            // A folder named `~` or `-d` is a path from here, not the home
            // folder or an option of `cd`.
            let path = relative(&from, &to);
            if path.starts_with(['~', '-']) {
                format!("./{path}")
            } else {
                path
            }
        } else {
            shown_path(&dir)
        };
        Place {
            dir,
            cd: Some(cd),
            below,
        }
    }

    /// The folder in a sentence: `./notes`, `../notes`, `~/code/notes`, or
    /// `this folder`.
    fn shown(&self) -> String {
        match &self.cd {
            None => "this folder".into(),
            Some(cd) if self.below && !cd.starts_with("./") => format!("./{cd}"),
            Some(cd) => cd.clone(),
        }
    }
}

/// `path` with its links resolved, as far as it exists: the folder it
/// names, whatever way leads there.
fn real(path: &Path) -> PathBuf {
    for base in path.ancestors() {
        if let Ok(found) = base.canonicalize() {
            return match path.strip_prefix(base) {
                Ok(rest) if !rest.as_os_str().is_empty() => found.join(rest),
                _ => found,
            };
        }
    }
    path.to_path_buf()
}

/// `to` from `from`, both absolute and resolved, `/`-separated: `notes`,
/// `../notes`.
fn relative(from: &Path, to: &Path) -> String {
    let from: Vec<Component> = from.components().collect();
    let to: Vec<Component> = to.components().collect();
    let same = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    std::iter::repeat_n("..".to_owned(), from.len() - same)
        .chain(
            to[same..]
                .iter()
                .map(|c| c.as_os_str().to_string_lossy().into_owned()),
        )
        .collect::<Vec<_>>()
        .join("/")
}

/// What a name `templates::project_name_problem` refuses cannot be, for
/// projects of `template`.
fn cannot_be(name: &str, template: Option<&str>, why: &str) -> String {
    if template == Some("monorepo") {
        format!("`{name}` cannot name the project: {why}")
    } else {
        format!("`{name}` cannot be a package name: {why}")
    }
}

/// What to type instead of a folder `name` that cannot name a project of
/// `template` at `place`, given to `hyve <command>`: "the folder's name
/// names the package: `hyve new my-co`", with its lowercase form where that
/// is a name. For this folder, the command that makes a new one.
fn named_instead(command: &str, name: &str, place: &Place, template: Option<&str>) -> String {
    let names = if template == Some("monorepo") {
        "project"
    } else {
        "package"
    };
    let other = templates::lowercase_name(name).unwrap_or_else(|| DEFAULT_NAME.to_owned());
    match place.cd {
        None => {
            format!("the folder's name names the {names}; `hyve new {other}` makes a new folder")
        }
        Some(_) => format!("the folder's name names the {names}: `hyve {command} {other}`"),
    }
}

/// The refusal of a folder's name for a project of `template` (`None`: the
/// default one, nobody being there to ask), as `args` asked for it.
fn bad_name(
    name: &str,
    why: &str,
    place: &Place,
    o: &Options,
    template: Option<&str>,
    args: &[String],
) -> Fail {
    let mut help = named_instead(o.command, name, place, template);
    // A monorepo, whose packages have names of their own, may be what the
    // name was meant for.
    if template.is_none() && templates::project_name_problem(Some("monorepo"), name).is_none() {
        help.push_str(&format!(
            "; a monorepo takes it as it is: `{}`",
            command_line(o.command, args, "--template monorepo")
        ));
    }
    Fail::Usage(cannot_be(name, template, why), Some(help))
}

/// The files every template writes at its root: one of them in the folder
/// stops `hyve new` and `hyve init` there, unless `--force`.
const ROOT_FILES: [&str; 3] = ["Cargo.toml", "README.md", ".gitignore"];

/// Which of [`ROOT_FILES`] are in `dir`.
fn root_files_in(dir: &Path) -> Vec<&'static str> {
    ROOT_FILES
        .into_iter()
        .filter(|f| dir.join(f).exists())
        .collect()
}

/// The refusal for files a template would write over. At the root of a
/// Cargo workspace `--force` would write a package over its manifest, so
/// it is not offered there: a monorepo's `hyve add` is, typed where it
/// works, and a project of its own outside it. In this folder, `hyve new`
/// is offered beside `--force`.
fn already_there(place: &Place, taken: &[&str]) -> Fail {
    let one = taken.len() == 1;
    // A new project beside the workspace rather than in it, which `hyve
    // new` would make a member of it.
    let elsewhere = match &place.cd {
        None => "`hyve new <name>` in another folder makes a project of its own",
        Some(_) => "`hyve new <name>` makes a new folder",
    };
    let help = match workspace_at(&place.dir) {
        Some(ws) if ws.virtual_root => {
            let add = match &place.cd {
                None => "`hyve add`".to_owned(),
                Some(p) => format!("`{} && hyve add`", cd_command(p)),
            };
            format!(
                "nothing was written; {} is a Cargo workspace: {add} adds an app to it, and {elsewhere}",
                place.shown()
            )
        }
        Some(_) => format!(
            "nothing was written; {} is a Cargo workspace's root: {elsewhere}",
            place.shown()
        ),
        None if place.cd.is_none() => {
            "nothing was written; `hyve new <name>` makes a new folder, and `--force` overwrites them".into()
        }
        None => "nothing was written; `--force` overwrites them".into(),
    };
    Fail::Failed(
        format!(
            "{} already exist{} in {}: {}",
            if one { "a file" } else { "files" },
            if one { "s" } else { "" },
            place.shown(),
            taken.join(", ")
        ),
        Some(help),
    )
}

/// What in `place` is the other kind of thing than `files` need there: a
/// file where they need a folder (a file `src` in the way of
/// `src/main.rs`), or a folder where one of them goes. `--force` replaces
/// files, not these, so they stop the project either way.
fn wrong_kind(place: &Place, files: &[(String, String)]) -> Option<Fail> {
    for (path, _) in files {
        let parts: Vec<&str> = path.split('/').collect();
        let mut at = place.dir.clone();
        for (i, part) in parts.iter().enumerate() {
            at.push(part);
            if !at.exists() {
                break;
            }
            let (is, needs) = match (i + 1 == parts.len(), at.is_dir()) {
                (true, true) => ("a folder", "a file"),
                (false, false) => ("a file", "a folder"),
                _ => continue,
            };
            return Some(Fail::Failed(
                format!(
                    "{} in {} is {is} where the project needs {needs}",
                    parts[..=i].join("/"),
                    place.shown()
                ),
                Some("nothing was written; move it out of the way".into()),
            ));
        }
    }
    None
}

/// What stops the project `o` and `args` ask for at `place` before
/// anything is asked: a file where its folder would be, a name that cannot
/// name it, and, when questions follow, a project there already (nobody
/// should answer them for a refusal). Without questions that is left to
/// the check just before writing, which lists every file in the way.
///
/// While what to build is still to be asked, the name needs only what a
/// monorepo needs, as the answer may be one; [`make`] holds it to the rule
/// of the answer.
fn in_the_way(
    place: &Place,
    cwd: &Path,
    o: &Options,
    args: &[String],
    questions: bool,
) -> Result<(), Fail> {
    if let Some(file) = place
        .dir
        .ancestors()
        .find(|a| a.exists())
        .filter(|a| !a.is_dir())
    {
        let file = Place::new(cwd, file.to_str()).shown();
        return Err(Fail::Failed(
            format!("{file} is a file, not a folder"),
            Some("nothing was written; name a folder: `hyve new my-app`".into()),
        ));
    }
    let name = package_name(&place.dir);
    // With questions and no template, what to build is one of them.
    let template = match o.template {
        None if questions => Some("monorepo"),
        given => given,
    };
    if let Some(why) = templates::project_name_problem(template, &name) {
        return Err(bad_name(&name, &why, place, o, template, args));
    }
    let found = root_files_in(&place.dir);
    if questions && !o.force && !found.is_empty() {
        return Err(already_there(place, &found));
    }
    Ok(())
}

/// Why a typed project name cannot be used for a project of `template`, if
/// it cannot.
fn name_problem(
    answer: &str,
    here: &str,
    cwd: &Path,
    template: Option<&str>,
    force: bool,
) -> Result<(), String> {
    let name = if answer == "." { here } else { answer };
    if answer != "." && (answer.contains('/') || answer.contains('\\')) {
        return Err("a name, not a path (`hyve new <path>` takes a path)".into());
    }
    if let Some(why) = templates::project_name_problem(template, name) {
        return Err(cannot_be(name, template, &why));
    }
    if answer == "." {
        let found = root_files_in(cwd);
        if !force && !found.is_empty() {
            return Err(format!(
                "this folder has a {} already; type a name for a new folder",
                found.join(" and a ")
            ));
        }
        // What a project of its own here would take from the workspace
        // around it, told now rather than after the other questions.
        if let Some(ws) = enclosing_workspace(cwd) {
            let kept_out = taken_in(&ws, cwd).is_ok_and(|t| t.is_some());
            if let (false, Ok(Some(held))) = (kept_out, holds_members(&ws, cwd, &[])) {
                let base = relative(&ws.root, cwd);
                return Err(format!(
                    "{}; type a name for a new folder",
                    held.why(&ws, &base)
                ));
            }
        }
    } else if cwd.join(answer).exists() {
        return Err(format!("`{answer}` is already here; choose another name"));
    }
    Ok(())
}

/// Asks for the project's name, which is a new folder in `cwd` (`.`:
/// `cwd` itself), for a project of `template`, offering `default`.
fn ask_name(
    cwd: &Path,
    template: Option<&'static str>,
    force: bool,
    default: &str,
) -> Result<Place, Fail> {
    let here = package_name(cwd);
    let alias = Some((".".to_owned(), here.clone()));
    let folder = cwd.to_path_buf();
    let answer = theme::input("Project name", default, alias, move |answer| {
        name_problem(answer, &here, &folder, template, force)
    })?;
    Ok(Place::new(cwd, Some(&answer)))
}

/// A Cargo workspace that a new package at `target` would be inside:
/// the nearest `Cargo.toml` strictly above `target` with a `[workspace]`
/// table. A line scan, so that a manifest hyve's TOML reader does not take
/// (`[[bin]]`) is still seen.
struct Enclosing {
    /// Its root folder.
    root: PathBuf,
    /// Whether the root is a virtual manifest (no `[package]`), the kind
    /// `hyve add` adds to.
    virtual_root: bool,
}

fn enclosing_workspace(target: &Path) -> Option<Enclosing> {
    target.ancestors().skip(1).find_map(workspace_at)
}

/// The Cargo workspace whose root is `dir`, if its `Cargo.toml` has a
/// `[workspace]` table.
fn workspace_at(dir: &Path) -> Option<Enclosing> {
    // A byte order mark may come before the first line's header.
    let header = |line: &str, table: &str| {
        line.trim_start_matches('\u{feff}')
            .trim()
            .strip_prefix(table)
            .is_some_and(|rest| rest.trim().is_empty() || rest.trim().starts_with('#'))
    };
    let text = std::fs::read_to_string(dir.join("Cargo.toml")).ok()?;
    text.lines()
        .any(|l| header(l, "[workspace]"))
        .then(|| Enclosing {
            root: dir.to_path_buf(),
            virtual_root: !text.lines().any(|l| header(l, "[package]")),
        })
}

/// The folder that a project at `dir` puts in the way of the workspace at
/// `ws`, as that workspace names it (`crates/tools`), and the pattern of
/// its `members` that takes it in (`crates/*`), when one does and its
/// `exclude` does not leave it out. That is `dir`, or a folder `hyve init`
/// makes on the way to it (`crates/t` for `crates/t/sub`): Cargo reads a
/// folder a pattern takes in as a member, and fails on every command in the
/// workspace when it has a `[workspace]` of its own or no Cargo.toml at
/// all. The topmost is the one to leave out, as what is under it goes with
/// it; a folder that is there already is not, as it may be a member. An
/// error when hyve cannot read the root's `members`.
fn taken_in(ws: &Enclosing, dir: &Path) -> Result<Option<(String, String)>, manifest::Unreadable> {
    let Some(lists) = Lists::of(ws)? else {
        return Ok(None);
    };
    let path = relative(&ws.root, dir);
    let parts: Vec<&str> = path.split('/').collect();
    Ok((1..=parts.len()).find_map(|n| {
        let folder = parts[..n].join("/");
        if n < parts.len() && ws.root.join(&folder).exists() {
            return None;
        }
        lists
            .takes_in(&folder)
            .map(|pattern| (folder, pattern.clone()))
    }))
}

/// The `members` and `exclude` of a workspace's root, as written.
struct Lists {
    members: Vec<String>,
    excluded: Vec<String>,
}

impl Lists {
    /// Those of the workspace at `ws`, read on their own lines where the
    /// rest of `[workspace]` is more than hyve reads; none when its root
    /// cannot be read at all.
    fn of(ws: &Enclosing) -> Result<Option<Lists>, manifest::Unreadable> {
        let Ok(text) = std::fs::read_to_string(ws.root.join("Cargo.toml")) else {
            return Ok(None);
        };
        Ok(Some(Lists {
            members: manifest::listed(&text, "members")?,
            excluded: manifest::listed(&text, "exclude").unwrap_or_default(),
        }))
    }

    /// The pattern of `members` that takes `folder` (relative to the root,
    /// `/`-separated) in, when one does and `exclude` does not leave it out.
    fn takes_in(&self, folder: &str) -> Option<&String> {
        // Cargo leaves out what is under a folder `exclude` lists.
        let left_out = self.excluded.iter().any(|e| {
            let e = e.replace('\\', "/");
            Path::new(folder).starts_with(e.trim_start_matches("./"))
        });
        if left_out {
            return None;
        }
        self.members
            .iter()
            .find(|m| manifest::is_pattern(m) && glob_matches(m, folder))
    }
}

/// What a separate project at `dir` would take of the workspace at `ws`,
/// when nothing leaves `dir` itself out of it: a folder a pattern of its
/// `members` takes in, one the project writes (`crates/src` for `hyve init
/// .` in `crates/`, `crates/t/src` for `crates/*/*`) or one there already,
/// or a member or another package under `dir`, which the project's own
/// `[workspace]` would take from where it is. Cargo then fails on every
/// command in that workspace, or in that package.
enum Held {
    /// A pattern takes in `folder` (relative to the root).
    Taken {
        pattern: String,
        folder: String,
        written: bool,
    },
    /// A member listed by name is under `dir`.
    Member(String),
    /// A package that is in no workspace of its own is under `dir`.
    Package(String),
    /// `dir` is the workspace's root itself (`--force` over it).
    Root,
}

impl Held {
    fn why(&self, ws: &Enclosing, base: &str) -> String {
        let shown = shown_path(&ws.root.join("Cargo.toml"));
        match self {
            Held::Taken {
                pattern,
                folder,
                written: true,
            } => format!(
                "`{pattern}` in the members of {shown} takes in {folder}, a folder the project writes"
            ),
            Held::Taken {
                pattern, folder, ..
            } => format!(
                "{folder} is a member of the workspace at {shown} (through `{pattern}`), and a project of its own in {base} takes it out"
            ),
            Held::Member(m) => format!(
                "{m} is a member of the workspace at {shown}, and a project of its own in {base} takes it out"
            ),
            Held::Package(p) => format!(
                "{p} is a package, and a project of its own in {base} takes it into its workspace"
            ),
            Held::Root => format!(
                "this is the root of the workspace at {shown}, and a project of its own here replaces it"
            ),
        }
    }
}

/// How deep below a project's folder [`holds_members`] looks for folders
/// there already: as deep as a `members` pattern reaches, at most this.
const DEEPEST: usize = 4;

/// The first thing [`Held`] names for a project at `dir` that writes the
/// folders `writes` (relative to `dir`, `src/bin`), if there is one.
fn holds_members(
    ws: &Enclosing,
    dir: &Path,
    writes: &[String],
) -> Result<Option<Held>, manifest::Unreadable> {
    let Some(lists) = Lists::of(ws)? else {
        return Ok(None);
    };
    let base = relative(&ws.root, dir);
    if base.is_empty() {
        return Ok(Some(Held::Root));
    }
    for w in writes {
        let folder = format!("{base}/{w}");
        if let Some(pattern) = lists.takes_in(&folder) {
            return Ok(Some(Held::Taken {
                pattern: pattern.clone(),
                folder,
                written: true,
            }));
        }
    }
    let member = lists.members.iter().find(|m| {
        let m = m.replace('\\', "/");
        !manifest::is_pattern(&m) && Path::new(m.trim_start_matches("./")).starts_with(&base)
    });
    if let Some(m) = member {
        return Ok(Some(Held::Member(m.clone())));
    }
    // The folders there already, as deep as a pattern reaches; build
    // output, dependencies and hidden folders are passed over. The packages
    // of a project there already (`--force` over it) are its own.
    let own = std::fs::read_to_string(dir.join("Cargo.toml"))
        .is_ok_and(|text| manifest::has_workspace(&text));
    let mut queue = vec![(dir.to_path_buf(), 0usize)];
    while let Some((at, depth)) = queue.pop() {
        if depth >= DEEPEST {
            continue;
        }
        let mut entries: Vec<PathBuf> = std::fs::read_dir(&at)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        entries.sort();
        for path in entries {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
            if name
                .as_deref()
                .is_none_or(|n| n.starts_with('.') || n == "target" || n == "node_modules")
            {
                continue;
            }
            let folder = relative(&ws.root, &path);
            if let Some(pattern) = lists.takes_in(&folder) {
                return Ok(Some(Held::Taken {
                    pattern: pattern.clone(),
                    folder,
                    written: false,
                }));
            }
            match std::fs::read_to_string(path.join("Cargo.toml")) {
                // A workspace of its own keeps its members: Cargo stops at
                // the nearest root.
                Ok(text) if own || manifest::has_workspace(&text) => continue,
                Ok(_) => return Ok(Some(Held::Package(folder))),
                Err(_) => queue.push((path, depth + 1)),
            }
        }
    }
    Ok(None)
}

/// The folder [`taken_in`] finds for a separate project at `dir`, for the
/// question that offers one. With the name still to be asked, `dir` is a
/// stand-in (`crates/my-app`): the patterns are matched against it, as a
/// typed name is likely to match as it does, and when the folder found is
/// the stand-in itself its last part is shown as `<name>`.
fn kept_out_hint(ws: &Enclosing, dir: &Path, name_known: bool) -> Option<String> {
    let (folder, _) = taken_in(ws, dir).ok().flatten()?;
    if name_known || relative(&ws.root, dir) != folder {
        return Some(folder);
    }
    Some(match folder.rsplit_once('/') {
        Some((parent, _)) => format!("{parent}/<name>"),
        None => "<name>".into(),
    })
}

/// Whether `path` (relative, `/`-separated) is one a `members` pattern
/// takes in, as Cargo's globs do: `*` and `?` within a folder's name,
/// `[a-z]` and `[!a-z]` one character of a set, `**` any number of folders.
fn glob_matches(pattern: &str, path: &str) -> bool {
    fn folders(pattern: &[&str], path: &[&str]) -> bool {
        match pattern.split_first() {
            None => path.is_empty(),
            Some((&"**", rest)) => (0..=path.len()).any(|i| folders(rest, &path[i..])),
            Some((first, rest)) => path
                .split_first()
                .is_some_and(|(name, more)| name_matches(first, name) && folders(rest, more)),
        }
    }
    let parts = |p: &str| -> Vec<String> {
        p.replace('\\', "/")
            .split('/')
            .filter(|s| !s.is_empty() && *s != ".")
            .map(str::to_owned)
            .collect()
    };
    let (pattern, path) = (parts(pattern), parts(path));
    let pattern: Vec<&str> = pattern.iter().map(String::as_str).collect();
    let path: Vec<&str> = path.iter().map(String::as_str).collect();
    folders(&pattern, &path)
}

/// Whether one folder's `name` matches one part of a glob.
fn name_matches(pattern: &str, name: &str) -> bool {
    fn chars(p: &[char], n: &[char]) -> bool {
        match p.split_first() {
            None => n.is_empty(),
            Some((&'*', rest)) => (0..=n.len()).any(|i| chars(rest, &n[i..])),
            Some((&'?', rest)) => n.split_first().is_some_and(|(_, more)| chars(rest, more)),
            Some((&'[', rest)) => {
                let negated = rest.first() == Some(&'!');
                let set = if negated { &rest[1..] } else { rest };
                // A `]` first in the set is one of its characters.
                let Some(close) = set.iter().skip(1).position(|c| *c == ']').map(|i| i + 1) else {
                    return n.first() == Some(&'[') && chars(rest, &n[1..]);
                };
                let Some((c, more)) = n.split_first() else {
                    return false;
                };
                let set_chars = &set[..close];
                let mut found = false;
                let mut i = 0;
                while i < set_chars.len() {
                    if i + 2 < set_chars.len() && set_chars[i + 1] == '-' {
                        found |= (set_chars[i]..=set_chars[i + 2]).contains(c);
                        i += 3;
                    } else {
                        found |= set_chars[i] == *c;
                        i += 1;
                    }
                }
                found != negated && chars(&set[close + 1..], more)
            }
            Some((c, rest)) => n.first() == Some(c) && chars(rest, &n[1..]),
        }
    }
    let p: Vec<char> = pattern.chars().collect();
    let n: Vec<char> = name.chars().collect();
    chars(&p, &n)
}

/// The edit of the workspace root around a separate project that keeps it
/// out of that workspace: its folder in `[workspace] exclude`.
struct Exclusion {
    manifest: PathBuf,
    /// The root's text as it was, to put back when the project cannot be
    /// written.
    before: String,
    after: String,
    /// The folder as `exclude` lists it.
    folder: String,
}

/// The topmost folder `hyve init` makes on the way to `dir` (`dir` itself
/// when only it is new), as the workspace at `ws` names it; none when
/// `dir` is there already.
fn made_on_the_way(ws: &Enclosing, dir: &Path) -> Option<String> {
    let path = relative(&ws.root, dir);
    let parts: Vec<&str> = path.split('/').collect();
    (1..=parts.len())
        .map(|n| parts[..n].join("/"))
        .find(|folder| !ws.root.join(folder).exists())
}

/// The [`Exclusion`] a separate project at `dir` needs, if it needs one;
/// `writes` are the folders it writes at its top (`src`), and `again` is
/// the command to run once the line was added by hand, where hyve cannot
/// add it. A project that would take something of the workspace in, or
/// whose workspace hyve cannot read, is refused.
fn exclusion(
    ws: &Enclosing,
    dir: &Path,
    writes: &[String],
    again: &str,
) -> Result<Option<Exclusion>, Fail> {
    let unreadable = |e: manifest::Unreadable| {
        Fail::Failed(
            format!(
                "hyve cannot read the members of {} ({}), so it cannot tell whether that workspace takes the project in",
                shown_path(&ws.root.join("Cargo.toml")),
                e.place()
            ),
            Some("nothing was written; make the project outside that workspace".into()),
        )
    };
    let (folder, pattern) = match taken_in(ws, dir).map_err(unreadable)? {
        Some(found) => found,
        None => match holds_members(ws, dir, writes).map_err(unreadable)? {
            None => return Ok(None),
            // In a folder `hyve init` makes, the topmost one made is left
            // out, and all it holds with it.
            Some(Held::Taken { pattern, .. }) if made_on_the_way(ws, dir).is_some() => {
                (made_on_the_way(ws, dir).unwrap_or_default(), pattern)
            }
            Some(held) => {
                return Err(Fail::Failed(
                    held.why(ws, &relative(&ws.root, dir)),
                    Some(
                        "nothing was written; make it in a new folder, which hyve leaves out of that workspace: `hyve new <name> --standalone`"
                            .into(),
                    ),
                ));
            }
        },
    };
    let manifest = ws.root.join("Cargo.toml");
    let shown = shown_path(&manifest);
    let by_hand = |why: String| {
        Fail::Failed(
            format!("`{pattern}` in the members of {shown} takes {folder} in, and {why}"),
            Some(format!(
                "nothing was written; add \"{folder}\" to [workspace] exclude there, then run `{again}` again"
            )),
        )
    };
    if let Ok(target) = std::fs::read_link(&manifest) {
        return Err(by_hand(format!(
            "it is a link to {}, which hyve does not edit",
            target.display()
        )));
    }
    let before = std::fs::read_to_string(&manifest)
        .map_err(|e| by_hand(format!("it cannot be read: {e}")))?;
    let after = manifest::add_exclude(&before, &folder)
        .map_err(|e| by_hand(format!("hyve cannot edit it ({})", e.place())))?;
    Ok(Some(Exclusion {
        manifest,
        before,
        after,
        folder,
    }))
}

/// Writes `text` over the file at `path` in one step: a temporary file
/// beside it, with its permissions, moved over it.
fn replace_file(path: &Path, text: &str) -> std::io::Result<()> {
    let folder = path.parent().unwrap_or(Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(folder)?;
    std::io::Write::write_all(&mut file, text.as_bytes())?;
    file.as_file().sync_all()?;
    if let Ok(meta) = std::fs::metadata(path) {
        file.as_file().set_permissions(meta.permissions())?;
    }
    file.persist(path).map_err(|e| e.error)?;
    Ok(())
}

/// `path` for a person: `~/…` under the home folder.
pub(crate) fn shown_path(path: &Path) -> String {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    match home.as_deref().and_then(|h| path.strip_prefix(h).ok()) {
        Some(rest) if !rest.as_os_str().is_empty() => format!("~/{}", rest.display()),
        _ => path.display().to_string(),
    }
}

/// `word` as a shell reads it back: as it is when it holds only characters
/// no shell treats specially, otherwise in single quotes. A leading `=` is
/// zsh's command lookup, so it is quoted too.
fn quoted(word: &str) -> String {
    let plain = !word.is_empty()
        && !word.starts_with('=')
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./=,:@+".contains(c));
    if plain {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', "'\\''"))
    }
}

/// `cd <path>` for the folder `path` names (`notes`, `../notes`,
/// `~/code/notes`), quoted so it works as typed; a leading `~/` stays
/// outside the quotes, where the shell still expands it.
fn cd_command(path: &str) -> String {
    match path.strip_prefix("~/") {
        Some(rest) => format!("cd ~/{}", quoted(rest)),
        None => format!("cd {}", quoted(path)),
    }
}

/// `hyve <command>` with `args` as they were given, and `extra` after them
/// unless it is there already: what to type to run it again.
fn command_line(command: &str, args: &[String], extra: &str) -> String {
    let mut words: Vec<String> = vec!["hyve".into(), command.into()];
    words.extend(args.iter().map(|arg| quoted(arg)));
    if !args.iter().any(|a| a == extra) {
        words.push(extra.to_owned());
    }
    words.join(" ")
}

/// What to do instead when nobody can be asked what a project inside the
/// workspace at `ws` should be: the `hyve add` that makes it a member, for
/// what the options asked for (only a monorepo has members to add to), and
/// the same command with `--standalone`.
fn inside_help(ws: &Enclosing, o: &Options, args: &[String], name: Option<&str>) -> String {
    // `hyve add` refuses a name a member has, so that one is left to it.
    let api = |n: &str| format!("{}-api", n.chars().take(60).collect::<String>());
    let n = name
        .filter(|n| {
            !member_there(ws, n, &["apps"])
                && (o.template != Some("fullstack") || !member_there(ws, &api(n), &["apps"]))
        })
        .unwrap_or("<name>");
    let separate = format!(
        "`{}` makes a separate project",
        command_line(o.command, args, "--standalone")
    );
    if !ws.virtual_root {
        return format!(
            "{separate}; {} is one package, which `hyve add` does not add to",
            package_name(&ws.root)
        );
    }
    let platforms = o
        .platforms
        .map(|p| format!(" --platforms {}", p.names().join(",")))
        .unwrap_or_default();
    let add = match o.template {
        Some("monorepo") => {
            return format!("{separate}; a monorepo is not a member of another");
        }
        Some("orbic-service") => format!("`hyve add api {n}` adds an API server to it"),
        Some("fullstack") => {
            // The server's own name, within the 64 a name may have.
            let api = api(n);
            format!(
                "`hyve add api {api}` and `hyve add ui {n}{platforms} --api {api}` add an API server and its UI to it"
            )
        }
        _ => format!("`hyve add ui {n}{platforms}` adds an app to it"),
    };
    format!("{add}; {separate}")
}

/// Whether `hyve add` would refuse `name` as taken in the workspace at
/// `ws`: the folder in `folders` it would put the member in (`apps/web`
/// for a UI app or a server, `crates/` for a library), a member's package
/// name (`site` in `apps/frontend`), or a crate the workspace depends on.
fn member_there(ws: &Enclosing, name: &str, folders: &[&str]) -> bool {
    if folders
        .iter()
        .any(|folder| ws.root.join(folder).join(name).exists())
        || crate::add::DEPENDENCY_NAMES.contains(&name)
    {
        return true;
    }
    let Ok(text) = std::fs::read_to_string(ws.root.join("Cargo.toml")) else {
        return false;
    };
    if manifest::dependency_names(&text)
        .unwrap_or_default()
        .iter()
        .any(|d| d == name)
    {
        return true;
    }
    let Ok(Some(lists)) = Lists::of(ws) else {
        return false;
    };
    let named = |dir: &Path| {
        std::fs::read_to_string(dir.join("Cargo.toml"))
            .ok()
            .and_then(|t| manifest::package_name(&t))
            .is_some_and(|n| n == name)
    };
    let mut queue = vec![(ws.root.clone(), 0usize)];
    for m in lists.members.iter().filter(|m| !manifest::is_pattern(m)) {
        if named(&ws.root.join(m)) {
            return true;
        }
    }
    // What the patterns take in, as deep as [`DEEPEST`].
    while let Some((at, depth)) = queue.pop() {
        if depth >= DEEPEST {
            continue;
        }
        for path in std::fs::read_dir(&at)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
        {
            let hidden = path.file_name().is_none_or(|n| {
                let n = n.to_string_lossy();
                n.starts_with('.') || n == "target" || n == "node_modules"
            });
            if hidden || !path.is_dir() {
                continue;
            }
            let folder = relative(&ws.root, &path);
            if lists.takes_in(&folder).is_some() && named(&path) {
                return true;
            }
            queue.push((path, depth + 1));
        }
    }
    false
}

/// What a project inside another workspace should be, when someone can say.
enum Inside {
    /// A member of that workspace: `hyve add <kind> [<name>]`.
    Member(&'static str),
    /// A project of its own (`--standalone`).
    Separate,
}

/// Asks what a project inside the workspace at `ws` should be. Only the
/// members `o` leaves room for are offered (`--template orbic-service` is an
/// API server, `--platforms` a UI), so that Enter never makes another kind
/// than the options said. `kept_out` is the folder that goes in the
/// workspace's `exclude` when the project is separate.
fn ask_inside(
    ws: &Enclosing,
    place: &str,
    name: Option<&str>,
    o: &Options,
    kept_out: Option<&str>,
) -> Result<Inside, Fail> {
    let g = brand::glyphs();
    let ws_name = package_name(&ws.root);
    let ink = Ink::stderr();
    theme::warn(&format!(
        "{place} would be inside the Cargo workspace {ws_name} {}",
        ink.dim(&format!("({})", shown_path(&ws.root.join("Cargo.toml"))))
    ));
    let folder = |dir: &str| match name {
        Some(n) => format!("{dir}/{n}"),
        None => format!("{dir}/<name>"),
    };
    let anything = o.platforms.is_none();
    let (ui, api, lib) = match o.template {
        None => (true, anything, anything),
        Some("fullstack") => (true, anything, false),
        Some("serge-app") => (true, false, false),
        Some("orbic-service") => (false, true, false),
        Some(_) => (false, false, false),
    };
    let mut rows: Vec<(u8, String, String)> = Vec::new();
    if ws.virtual_root && ui {
        rows.push((
            0,
            format!("A UI app in {ws_name}"),
            format!("hyve add ui {} {} listed in members", g.dot, folder("apps")),
        ));
    }
    if ws.virtual_root && api {
        rows.push((
            1,
            format!("An API server in {ws_name}"),
            format!(
                "hyve add api {} {} listed in members",
                g.dot,
                folder("apps")
            ),
        ));
    }
    if ws.virtual_root && lib {
        rows.push((
            2,
            format!("A library in {ws_name}"),
            format!("hyve add lib {} {}", g.dot, folder("crates")),
        ));
    }
    rows.push((
        3,
        "A separate project".into(),
        match kept_out {
            Some(folder) => format!("its own [workspace]; {folder} goes in {ws_name}'s exclude"),
            None => "its own [workspace], so Cargo keeps them apart".into(),
        },
    ));
    rows.push((4, "Cancel".into(), String::new()));
    let items: Vec<(u8, &str, String)> = rows
        .iter()
        .map(|(v, label, hint)| (*v, label.as_str(), hint.clone()))
        .collect();
    match theme::select("What should it be?", &items, None)? {
        0 => Ok(Inside::Member("ui")),
        1 => Ok(Inside::Member("api")),
        2 => Ok(Inside::Member("lib")),
        3 => Ok(Inside::Separate),
        _ => {
            eprintln!(
                "{}",
                ink.red(&format!("{}  Cancelled; nothing was written", g.rail_end))
            );
            Err(Fail::Cancelled)
        }
    }
}

/// How many of the tools the first `hyve dev` of this project needs are
/// neither in `hyve`'s own folder nor on `PATH` and are to be compiled. A
/// tool [`crate::prebuilt::archive`] names an archive of for this machine
/// (one whose SHA-256 `hyve` carries, or a signed release from 0.1.4 on) is
/// downloaded, so it does not count, even when that release's archives are
/// not attached yet. Only looks at folders; it runs nothing.
fn missing_tools(template: &str, platforms: Platforms) -> usize {
    let Some(kept) = crate::workspace::tools_dir() else {
        return 0;
    };
    let on_path = |exe: &str| {
        let exe = format!("{exe}{}", std::env::consts::EXE_SUFFIX);
        std::env::var_os("PATH")
            .is_some_and(|path| std::env::split_paths(&path).any(|d| d.join(&exe).is_file()))
    };
    let mut needed = Vec::new();
    if template != "serge-app" {
        needed.push(("orbic-cli", templates::ORBIC, "hyve-orbic"));
    }
    if template != "orbic-service" && platforms.runs_here() {
        needed.push(("serge-cli", templates::SERGE, "hyve-serge"));
        if platforms.web {
            needed.push(("wasm-bindgen-cli", templates::WASM_BINDGEN, "wasm-bindgen"));
        }
    }
    needed
        .iter()
        .filter(|(package, version, exe)| {
            crate::prebuilt::archive(package, version).is_none()
                && !kept.join(format!("{package}-{version}")).exists()
                && !on_path(exe)
        })
        .count()
}

/// `hyve new` (`command` "new") or `hyve init` ("init").
pub(crate) fn run(command: &'static str, args: &[String]) -> Result<(), Fail> {
    let o = parse(command, args)?;
    let cwd = lexical(
        &std::env::current_dir()
            .map_err(|e| Fail::Failed(format!("no working directory: {e}"), None))?,
    );
    // Someone can answer, and did not say not to ask.
    let asking = term::interactive() && !o.yes;
    // `new` makes a new folder: without a path its name is asked, and with
    // nobody there to answer, it must be given. `init` makes the project in
    // this folder.
    let asks_name = asking && o.path.is_none() && command == "new";
    if command == "new" && o.path.is_none() && !asking {
        return Err(Fail::Usage(
            "`hyve new` needs the name of the folder to make".into(),
            Some(
                "`hyve new my-app` makes ./my-app; `hyve init` makes the project in this folder"
                    .into(),
            ),
        ));
    }
    // Where it goes: the path given, `my-app` while the name is still to be
    // asked, or (`init`) this folder.
    let planned = Place::new(
        &cwd,
        o.path.as_deref().or(asks_name.then_some(DEFAULT_NAME)),
    );

    // Inside another Cargo workspace a package must be its member or its
    // own workspace; anything else breaks every cargo command there.
    let enclosing = enclosing_workspace(&planned.dir);
    let asks_inside = asking && enclosing.is_some() && !o.standalone;
    let asks_kind = asking && o.template.is_none();
    let asks_places =
        asking && o.platforms.is_none() && o.template.is_none_or(|t| t != "orbic-service");
    let asks_anything = asks_inside || asks_name || asks_kind || asks_places;
    if !asks_name {
        in_the_way(&planned, &cwd, &o, args, asks_anything)?;
    }
    if asks_anything {
        theme::intro("new project")?;
    }
    let made = make(Plan {
        o: &o,
        args,
        cwd: &cwd,
        planned,
        enclosing,
        asking,
        asks_name,
        asks_anything,
    });
    // A refusal under the questions closes their rail.
    let made = if asks_anything {
        close_rail(made)?
    } else {
        made?
    };
    let Some(created) = made else {
        // `hyve add` made it, and said so.
        return Ok(());
    };
    if asks_anything {
        report_on_rail(&created);
    } else {
        report(&created);
    }
    if !created.start {
        return Ok(());
    }
    std::env::set_current_dir(&created.dir)
        .map_err(|e| Fail::Failed(format!("{}: {e}", created.dir.display()), None))?;
    let ran = crate::dev(&[]);
    if let Some(p) = &created.cd {
        // The shell that ran `hyve new` is still in the folder it was in.
        let ink = Ink::stderr();
        eprintln!(
            " {} {}",
            ink.dim("next time:"),
            ink.cyan(&format!("{} && hyve dev", cd_command(p)))
        );
    }
    ran
}

/// What [`run`] worked out before asking anything.
struct Plan<'a> {
    o: &'a Options,
    args: &'a [String],
    cwd: &'a Path,
    planned: Place,
    enclosing: Option<Enclosing>,
    asking: bool,
    asks_name: bool,
    asks_anything: bool,
}

/// Asks what is left to ask and writes the project; `None` when the
/// answer was an app in the workspace around it, which `hyve add` made.
fn make(p: Plan) -> Result<Option<Created>, Fail> {
    let o = p.o;
    // A name given that only a monorepo takes, while what to build is
    // still to be asked: said before the first question, as every other
    // answer refuses it.
    if p.asking && !p.asks_name && o.template.is_none() {
        let name = package_name(&p.planned.dir);
        if let Some(why) = templates::name_problem(&name) {
            warn_on_rail(&format!(
                "`{name}` can name a monorepo, not a package: {why}"
            ));
        }
    }
    let mut standalone = o.standalone;
    if let Some(ws) = &p.enclosing {
        if !standalone {
            let name = p
                .planned
                .cd
                .as_ref()
                .filter(|_| !p.asks_name)
                .map(|_| package_name(&p.planned.dir));
            let place = match &name {
                Some(_) => p.planned.shown(),
                None => "A project here".into(),
            };
            if !p.asking {
                return Err(Fail::Failed(
                    format!(
                        "{place} would be inside the Cargo workspace at {}",
                        shown_path(&ws.root)
                    ),
                    Some(inside_help(ws, o, p.args, name.as_deref())),
                ));
            }
            let kept_out = kept_out_hint(ws, &p.planned.dir, !p.asks_name);
            // A name that cannot name a package, or that a member has, is
            // left for `hyve add` to ask.
            let member = name.as_deref().filter(|n| {
                ws.virtual_root && templates::valid_name(n) && !member_there(ws, n, &[])
            });
            match ask_inside(ws, &place, member, o, kept_out.as_deref())? {
                Inside::Member(kind) => {
                    std::env::set_current_dir(&ws.root)
                        .map_err(|e| Fail::Failed(format!("{}: {e}", ws.root.display()), None))?;
                    // `hyve add` goes on under the header drawn above, with
                    // what the options already said.
                    let mut add = vec![kind.to_owned()];
                    // The folder that kind goes in taken already: `hyve add`
                    // asks for another name.
                    let folder = if kind == "lib" { "crates" } else { "apps" };
                    add.extend(
                        member
                            .filter(|n| !member_there(ws, n, &[folder]))
                            .map(str::to_owned),
                    );
                    if let (Some(platforms), "ui") = (o.platforms, kind) {
                        add.push(format!("--platforms={}", platforms.names().join(",")));
                    }
                    return crate::add::add_after_init(&add).map(|()| None);
                }
                Inside::Separate => standalone = true,
            }
        }
    }

    let g = brand::glyphs();
    let dotted = |hint: &str| hint.replace('·', g.dot);
    // 1. Where, which is also the name: while what to build is still to be
    // asked, any name a monorepo takes.
    let place = if p.asks_name {
        let rule = o.template.or(Some("monorepo"));
        ask_name(p.cwd, rule, o.force, DEFAULT_NAME)?
    } else {
        p.planned
    };
    let name = package_name(&place.dir);

    // 2. What to build.
    let template = match o.template {
        Some(t) => t,
        None if p.asking => {
            let items: Vec<(&str, &str, String)> = TEMPLATES
                .iter()
                .zip(KINDS)
                .map(|(t, (label, hint))| (*t, label, dotted(hint)))
                .collect();
            theme::select("What are you building?", &items, None)?
        }
        None => TEMPLATES[0],
    };
    // Any other kind names its package after the folder, so a name kept for
    // a monorepo must name a package too: typed at the question, it is
    // asked again; given in the path, nothing is written.
    let (place, name) = match templates::name_problem(&name) {
        Some(why) if template != "monorepo" => {
            let refused = cannot_be(&name, Some(template), &why);
            if !p.asks_name {
                let instead = named_instead(o.command, &name, &place, Some(template));
                return Err(Fail::Failed(
                    refused,
                    Some(format!("nothing was written; {instead}")),
                ));
            }
            warn_on_rail(&refused);
            let offered =
                templates::lowercase_name(&name).unwrap_or_else(|| DEFAULT_NAME.to_owned());
            let place = ask_name(p.cwd, Some(template), o.force, &offered)?;
            let name = package_name(&place.dir);
            (place, name)
        }
        _ => (place, name),
    };
    let ui = template != "orbic-service";

    // 3. Where its UI runs.
    let platforms = match o.platforms {
        _ if !ui => Platforms::default(),
        Some(chosen) => chosen,
        None if p.asking => {
            let items: Vec<(usize, &str, String)> = PLACES
                .iter()
                .enumerate()
                .map(|(i, (label, hint))| (i, *label, (*hint).to_owned()))
                .collect();
            let chosen = theme::multiselect("Where does the UI run?", &items, &[0])?;
            let mut on = [false; 4];
            for i in chosen {
                on[i] = true;
            }
            Platforms::from_flags(on)
        }
        None => Platforms::DEFAULT,
    };

    // 4. Whether to start it. Asked only after another question (a command
    // line with every answer is a script's), and only when there is
    // something to run here. `--dev` for an app that runs only on a phone
    // is said in the result instead: there is nothing to start.
    let runs = starts(template, platforms).is_some();
    let start = match o.dev {
        Some(dev) => dev && runs,
        None if p.asks_anything && runs => {
            let missing = missing_tools(template, platforms);
            let note = match missing {
                0 => None,
                1 => Some("the first run builds 1 tool once (a few minutes)".to_owned()),
                n => Some(format!(
                    "the first run builds {n} tools once (a few minutes)"
                )),
            };
            theme::confirm("Start hyve dev now?", true, note.as_deref())?
        }
        None => false,
    };

    let written = Instant::now();
    let mut files = templates::render(template, &name, platforms);
    if standalone && template != "monorepo" {
        if let Some((_, manifest)) = files.iter_mut().find(|(p, _)| p == "Cargo.toml") {
            manifest.push_str(
                "\n# A workspace of its own, so that Cargo keeps it apart from the one\n# around it.\n[workspace]\n",
            );
        }
    }
    if let Some(fail) = wrong_kind(&place, &files) {
        return Err(fail);
    }
    let taken: Vec<&str> = files
        .iter()
        .filter(|(path, _)| place.dir.join(path).exists())
        .map(|(path, _)| path.as_str())
        .collect();
    if !taken.is_empty() && !o.force {
        return Err(already_there(&place, &taken));
    }
    // The folders writing makes on the way, deepest first, to take away
    // again when writing fails.
    let new_folders: Vec<PathBuf> = place
        .dir
        .ancestors()
        .take_while(|a| !a.exists())
        .map(Path::to_path_buf)
        .collect();
    // A separate project that the workspace around it would take in
    // through a pattern in its members is left out of them, first. The
    // workspace is the one around where the project goes, as the name
    // answered placed it.
    let enclosing = if standalone {
        enclosing_workspace(&place.dir)
    } else {
        None
    };
    // What hyve reads of a workspace is a reading; Cargo's is the rule, so
    // Cargo is asked whether it still reads every workspace around the
    // project (a nearer one may itself be inside a farther one) once the
    // project is written.
    let around: Vec<PathBuf> = match &enclosing {
        Some(ws) => ws
            .root
            .ancestors()
            .filter(|d| {
                *d == ws.root.as_path()
                    || enclosing_workspace(&d.join("x")).is_some_and(|w| w.root == *d)
            })
            .filter(|root| outer_loads(root).is_ok())
            .map(Path::to_path_buf)
            .collect(),
        None => Vec::new(),
    };
    let exclusion = match &enclosing {
        Some(ws) => {
            // Every folder the files go in, the top ones first: `src`,
            // `src/bin`.
            let mut writes: Vec<String> = Vec::new();
            for (path, _) in &files {
                for folder in Path::new(path.as_str()).ancestors().skip(1) {
                    let f = folder.to_string_lossy().replace('\\', "/");
                    if !f.is_empty() && !writes.contains(&f) {
                        writes.push(f);
                    }
                }
            }
            writes.sort_by_key(|w| (w.matches('/').count(), w.clone()));
            exclusion(
                ws,
                &place.dir,
                &writes,
                &command_line(o.command, p.args, "--standalone"),
            )?
        }
        None => None,
    };
    let kept = kept_entries(&place.dir, &files);
    if let Some(x) = &exclusion {
        replace_file(&x.manifest, &x.after).map_err(|e| {
            Fail::Failed(
                format!("could not write {}: {e}", shown_path(&x.manifest)),
                Some("nothing was written".into()),
            )
        })?;
    }
    if let Err(e) = templates::write(&place.dir, &files, o.force) {
        // Only empty ones go: nothing else was in them.
        for folder in &new_folders {
            let _ = std::fs::remove_dir(folder);
        }
        // The root is put back, unless the new Cargo.toml (a workspace of
        // its own) was written before the failure, or a folder made on the
        // way is still there: the workspace around it then needs the
        // exclude for Cargo to read it.
        if let Some(x) = &exclusion {
            let ours = files.iter().find(|(path, _)| path == "Cargo.toml");
            let there = std::fs::read_to_string(place.dir.join("Cargo.toml")).ok();
            let written = there.as_deref() == ours.map(|(_, text)| text.as_str());
            if !written && !new_folders.iter().any(|folder| folder.exists()) {
                let _ = replace_file(&x.manifest, &x.before);
            }
        }
        return Err(Fail::Failed(
            format!("could not write {}: {e}", place.shown()),
            None,
        ));
    }
    for root in &around {
        if let Err(stderr) = outer_loads(root) {
            let ws = Enclosing {
                root: root.clone(),
                virtual_root: false,
            };
            return Err(broke_outer(
                &ws,
                &place,
                &new_folders,
                exclusion.as_ref(),
                &stderr,
                &command_line(o.command, p.args, "--standalone"),
            ));
        }
    }
    let took = written.elapsed();

    Ok(Some(Created {
        name,
        cd: place.cd.clone(),
        shown: place.shown(),
        dir: place.dir,
        template,
        platforms,
        files: files.len(),
        kept,
        took,
        // Say so when the choice was the default and nobody was asked.
        command: o.command,
        defaulted: !p.asking && (o.template.is_none() || (ui && o.platforms.is_none())),
        start,
        dev_has_nothing: o.dev == Some(true) && !runs,
        excluded: exclusion.map(|x| {
            format!(
                "{}: {} added to [workspace] exclude",
                relative(p.cwd, &x.manifest),
                x.folder
            )
        }),
    }))
}

/// Whether Cargo reads the workspace at `root`: its error output when not.
fn outer_loads(root: &Path) -> Result<(), String> {
    let out = std::process::Command::new(crate::workspace::cargo())
        .args([
            "metadata",
            "--no-deps",
            "--format-version",
            "1",
            "--offline",
        ])
        .current_dir(root)
        .env("CARGO_TERM_COLOR", "never")
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("error: could not run cargo: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).into_owned())
    }
}

/// The failure for a separate project after which Cargo no longer reads
/// the workspace `ws` around it (Cargo said `stderr`): what writing made in
/// a new folder is taken away again, with the edit of the root, and the
/// line to add by hand is given.
fn broke_outer(
    ws: &Enclosing,
    place: &Place,
    new_folders: &[PathBuf],
    exclusion: Option<&Exclusion>,
    stderr: &str,
    again: &str,
) -> Fail {
    let manifest = ws.root.join("Cargo.toml");
    let top = new_folders
        .last()
        .cloned()
        .unwrap_or_else(|| place.dir.clone());
    let folder = relative(&ws.root, &top);
    let why = format!(
        "with the project in {}, Cargo cannot read the workspace at {}: {}",
        place.shown(),
        shown_path(&manifest),
        crate::workspace::cargo_error(stderr)
    );
    if new_folders.is_empty() {
        return Fail::Failed(
            why,
            Some(format!(
                "add \"{folder}\" to [workspace] exclude in {}, or move the project out of that workspace",
                shown_path(&manifest)
            )),
        );
    }
    let _ = std::fs::remove_dir_all(&top);
    if let Some(x) = exclusion {
        let _ = replace_file(&x.manifest, &x.before);
    }
    Fail::Failed(
        why,
        Some(format!(
            "nothing was kept; add \"{folder}\" to [workspace] exclude in {}, then run `{again}` again",
            shown_path(&manifest)
        )),
    )
}

/// The width text beside the rail on standard error may use.
fn rail_room() -> usize {
    (usize::from(console::Term::stderr().size().1).max(20) - 4).max(10)
}

/// A `▲` warning between the questions, wrapped to the window: what does
/// not fit beside the glyph goes on the rail under it.
fn warn_on_rail(text: &str) {
    let g = brand::glyphs();
    let ink = Ink::stderr();
    for (i, line) in wrap(text, rail_room()).iter().enumerate() {
        if i == 0 {
            theme::warn(line);
        } else {
            eprintln!("{}  {}", ink.dim(g.rail), ink.yellow(line));
        }
    }
}

/// A refusal under the questions' rail closes it in the words of an
/// error, `✗  error: why` and `└  help: what now`, as `hyve add`'s do; it
/// then exits 1 with nothing more to say. A cancelled question said so
/// already.
fn close_rail<T>(result: Result<T, Fail>) -> Result<T, Fail> {
    let Err(Fail::Failed(message, help)) = result else {
        return result;
    };
    let g = brand::glyphs();
    let ink = Ink::stderr();
    let room = rail_room();
    for (i, line) in wrap(&format!("error: {message}"), room).iter().enumerate() {
        match line.strip_prefix("error:").filter(|_| i == 0) {
            Some(rest) => eprintln!(
                "{}  {}{rest}",
                ink.red(g.failed),
                ink.red(&ink.bold("error:"))
            ),
            None => eprintln!("{}  {line}", ink.dim(g.rail)),
        }
    }
    let Some(help) = help.filter(|h| !h.is_empty()) else {
        eprintln!("{}", ink.dim(g.rail_end));
        return Err(Fail::Cancelled);
    };
    for (i, line) in wrap(&format!("help: {help}"), room).iter().enumerate() {
        match line.strip_prefix("help:").filter(|_| i == 0) {
            Some(rest) => eprintln!(
                "{}  {}{rest}",
                ink.dim(g.rail_end),
                ink.cyan(&ink.bold("help:"))
            ),
            None => eprintln!("   {line}"),
        }
    }
    Err(Fail::Cancelled)
}

/// What was already in `dir` and stays: (files, folders) at its top level
/// that the template does not write.
fn kept_entries(dir: &Path, files: &[(String, String)]) -> (usize, usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return (0, 0);
    };
    let ours: Vec<&str> = files
        .iter()
        .map(|(p, _)| p.split('/').next().unwrap_or(p))
        .collect();
    let mut kept = (0, 0);
    for entry in entries.flatten() {
        let name = entry.file_name();
        if ours.contains(&name.to_string_lossy().as_ref()) {
            continue;
        }
        if entry.path().is_dir() {
            kept.1 += 1;
        } else {
            kept.0 += 1;
        }
    }
    kept
}

struct Created {
    /// `new` or `init`.
    command: &'static str,
    name: String,
    /// The folder, and what `cd` takes there (`None`: this folder).
    dir: PathBuf,
    cd: Option<String>,
    /// The folder in a sentence ([`Place::shown`]).
    shown: String,
    template: &'static str,
    platforms: Platforms,
    files: usize,
    kept: (usize, usize),
    took: Duration,
    defaulted: bool,
    start: bool,
    /// `--dev` was given for an app `hyve dev` has nothing to start of.
    dev_has_nothing: bool,
    /// What was added to the `exclude` of the workspace around it.
    excluded: Option<String>,
}

/// What was made, in a few words: "full-stack app for web, desktop".
fn kind(template: &str, platforms: Platforms) -> String {
    let places = platforms.names().join(", ");
    match template {
        "orbic-service" => "API server".to_owned(),
        "serge-app" => format!("UI app for {places}"),
        // `web (web)` says nothing twice; another platform is worth naming.
        "monorepo" if places == "web" => "monorepo: web, api, shared".to_owned(),
        "monorepo" => format!("monorepo: web ({places}), api, shared"),
        _ => format!("full-stack app for {places}"),
    }
}

/// What `hyve dev` starts for this project, in a few words. `None` when it
/// has nothing to run on this machine (a phone app only).
fn starts(template: &str, platforms: Platforms) -> Option<String> {
    if template == "monorepo" {
        return Some(
            if platforms.runs_here() {
                "api and web"
            } else {
                "api"
            }
            .into(),
        );
    }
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
        if !platforms.runs_here() {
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

/// The command that builds a phone-only app.
pub(crate) fn phone_build(platforms: Platforms) -> String {
    let format = if platforms.ios { "ios-sim" } else { "apk" };
    format!("hyve build --format {format}")
}

/// "4 ms", "1.2 ms", "1.30 s".
pub(crate) fn duration(d: Duration) -> String {
    let ms = d.as_secs_f64() * 1000.0;
    if ms < 10.0 {
        format!("{ms:.1} ms")
    } else if ms < 1000.0 {
        format!("{ms:.0} ms")
    } else {
        format!("{:.2} s", ms / 1000.0)
    }
}

/// "kept 1 file and 2 folders that were here".
fn kept_words((files, folders): (usize, usize)) -> Option<String> {
    let count = |n: usize, one: &str, many: &str| match n {
        0 => None,
        1 => Some(format!("1 {one}")),
        n => Some(format!("{n} {many}")),
    };
    let parts: Vec<String> = [
        count(files, "file", "files"),
        count(folders, "folder", "folders"),
    ]
    .into_iter()
    .flatten()
    .collect();
    let verb = if files + folders == 1 { "was" } else { "were" };
    (!parts.is_empty()).then(|| format!("kept {} that {verb} here", parts.join(" and ")))
}

/// The width a result may use: one less than standard output's, so that a
/// full line never wraps.
fn out_width() -> usize {
    usize::from(console::Term::stdout().size().1).max(20) - 1
}

/// The result after questions: it continues their rail on standard output,
/// lists what was made and where `hyve dev` serves it, and says what to
/// type next (or that `hyve dev` starts now). A narrow window gets the same
/// words: what does not fit beside the rest goes on the rail under it.
fn report_on_rail(c: &Created) {
    let g = brand::glyphs();
    let ink = Ink::stdout();
    let width = out_width();
    let rail = ink.dim(g.rail);
    let on_rail = |text: &str, dimmed: bool| {
        for line in wrap(text, width.saturating_sub(3)) {
            let line = if dimmed { ink.dim(&line) } else { line };
            println!("{rail}  {line}");
        }
    };

    let files = format!("{} file{}", c.files, if c.files == 1 { "" } else { "s" });
    let mut summary = match &c.cd {
        Some(_) => format!("{files} in {}", duration(c.took)),
        None => format!("{files} in this folder {} {}", g.dot, duration(c.took)),
    };
    if let Some(kept) = kept_words(c.kept) {
        summary.push_str(&format!(" {} {kept}", g.dot));
    }
    let what = kind(c.template, c.platforms);
    let created = format!("{}  Created {}", ink.green(g.active), ink.bold(&c.name));
    let head = format!("{}  Created {} {} {what}", g.active, c.name, g.dot);
    if display_width(&head) + 3 + display_width(&summary) <= width {
        println!(
            "{created} {} {what} {}",
            ink.dim(g.dot),
            ink.dim(&format!("{} {summary}", g.dot))
        );
    } else if display_width(&head) <= width {
        println!("{created} {} {what}", ink.dim(g.dot));
        on_rail(&summary, true);
    } else {
        println!("{created}");
        on_rail(&what, false);
        on_rail(&summary, true);
    }
    if let Some(excluded) = &c.excluded {
        on_rail(excluded, true);
    }
    let rows = parts(c.template, c.platforms);
    if !rows.is_empty() {
        println!("{rail}");
        rows_on_rail(ink, &rows, width);
    }
    if c.start {
        let at = format!("{}  starting hyve\u{a0}dev in {}", g.rail_end, c.shown);
        for (i, line) in wrap(&at, width).iter().enumerate() {
            let lead = if i == 0 { "" } else { "   " };
            println!("{}", ink.dim(&format!("{lead}{line}")));
        }
        return;
    }
    println!("{}", ink.dim(g.rail_end));
    println!("   {}", ink.bold("Next:"));
    let mut next: Vec<(String, String)> = Vec::new();
    if let Some(p) = &c.cd {
        next.push((cd_command(p), String::new()));
    }
    match starts(c.template, c.platforms) {
        Some(what) => next.push((
            "hyve dev".into(),
            format!("starts {what}; reloads when you save"),
        )),
        None => next.push((
            phone_build(c.platforms),
            "builds the app; README.md says what it needs".into(),
        )),
    }
    if c.template == "monorepo" {
        next.push((
            "hyve add".into(),
            "adds an app or a library (hyve add --help)".into(),
        ));
    }
    let commands = width_of_commands(&next);
    for (cmd, why) in &next {
        if why.is_empty() || 5 + commands + 3 + display_width(why) > width {
            // A window too narrow for the lead takes some of it, so that
            // the command still fits whole where it can.
            let lead = " ".repeat(5.min(width.saturating_sub(display_width(cmd))));
            println!("{lead}{}", ink.cyan(cmd));
        } else {
            let pad = " ".repeat(commands - display_width(cmd));
            println!("     {}{pad}   {}", ink.cyan(cmd), ink.dim(why));
        }
    }
    // A no-break space keeps `hyve dev` whole where these are wrapped.
    let mut notes = Vec::new();
    if c.dev_has_nothing {
        notes.push(format!(
            "Not starting hyve\u{a0}dev: {} runs only on a phone, so it has nothing to start.",
            c.name
        ));
    }
    let missing = missing_tools(c.template, c.platforms);
    if missing > 0 && starts(c.template, c.platforms).is_some() {
        notes.push(format!(
            "The first hyve\u{a0}dev builds the {missing} tool{} it lacks, once (a few minutes).",
            if missing == 1 { "" } else { "s" }
        ));
        notes.push("hyve\u{a0}dev\u{a0}--no-install names them instead.".into());
    }
    for note in notes {
        for line in wrap(&note, width.saturating_sub(3)) {
            println!("   {}", ink.dim(&line));
        }
    }
}

/// What was made, one row each, in the widest of three layouts that fits:
/// name, words and address in columns; name and address (words only for a
/// row without an address, wrapped under their column); or the name with
/// what it is on the rail under it.
fn rows_on_rail(ink: Ink, rows: &[Part], width: usize) {
    let g = brand::glyphs();
    let rail = ink.dim(g.rail);
    let label_width = rows.iter().map(|r| r.0.len()).max().unwrap_or(0);
    // Addresses line up; a row without one does not push them right.
    let what_width = rows
        .iter()
        .filter(|r| !r.3.is_empty())
        .map(|r| display_width(r.2))
        .max()
        .unwrap_or(0);
    let column = 3 + label_width + 2;
    let fits = |extra: usize| {
        width.saturating_sub(column) >= 16
            && rows
                .iter()
                .filter(|r| !r.3.is_empty())
                .all(|r| column + extra + display_width(&r.3) <= width)
    };
    let (beside, words) = if fits(what_width + 2) {
        (true, true)
    } else {
        (fits(0), false)
    };
    for (label, hue, what, at) in rows {
        let what = what.replace('·', g.dot);
        let styled = match hue {
            Some(hue) => ink.hue(label, *hue),
            None => (*label).to_owned(),
        };
        // An address or a command stands out; a description does not.
        let shown_at = |at: &str| {
            if at.starts_with("http") || at.starts_with("hyve ") {
                ink.cyan(at)
            } else {
                ink.dim(at)
            }
        };
        if !beside {
            println!("{rail}  {styled}");
            if at.is_empty() {
                for line in wrap(&what, width.saturating_sub(5)) {
                    println!("{rail}    {}", ink.dim(&line));
                }
            } else {
                // An address or a command is not broken: in a window too
                // narrow for it under the label, it moves left.
                let lead = " ".repeat(4.min(width.saturating_sub(1 + display_width(at))));
                println!("{rail}{lead}{}", shown_at(at));
            }
            continue;
        }
        let pad = " ".repeat(label_width - label.len());
        if at.is_empty() {
            for (i, line) in wrap(&what, width - column).iter().enumerate() {
                if i == 0 {
                    println!("{rail}  {styled}{pad}  {}", ink.dim(line));
                } else {
                    let under = " ".repeat(label_width + 2);
                    println!("{rail}  {under}{}", ink.dim(line));
                }
            }
        } else if words {
            let pad_what = " ".repeat(what_width - display_width(&what));
            println!(
                "{rail}  {styled}{pad}  {}{pad_what}  {}",
                ink.dim(&what),
                shown_at(at)
            );
        } else {
            println!("{rail}  {styled}{pad}  {}", shown_at(at));
        }
    }
}

/// The width of the widest command that has words beside it.
fn width_of_commands(next: &[(String, String)]) -> usize {
    next.iter()
        .filter(|(_, why)| !why.is_empty())
        .map(|(cmd, _)| display_width(cmd))
        .max()
        .unwrap_or(0)
}

/// One row of what was made: (label, its framework's hue, what it is,
/// where `hyve dev` serves it or how it is built).
type Part = (&'static str, Option<Hue>, &'static str, String);

fn parts(template: &str, p: Platforms) -> Vec<Part> {
    let page = format!("http://127.0.0.1:{}/", templates::FIRST_DEV_PORT);
    let api = format!("http://127.0.0.1:{}/v1", templates::FIRST_SERVER_PORT);
    let mut rows: Vec<Part> = Vec::new();
    if template == "monorepo" {
        let (what, at) = if p.web && p.desktop {
            ("serge · the page and the window", page)
        } else if p.web {
            ("serge · the page", page)
        } else if p.desktop {
            ("serge · the window", "a native window".into())
        } else {
            ("serge · the phone app", phone_build(p))
        };
        rows.push(("apps/web", Some(Hue::Teal), what, at));
        rows.push(("apps/api", Some(Hue::Violet), "orbic · the API server", api));
        rows.push((
            "crates/shared",
            None,
            "the notes model and #[server] functions",
            String::new(),
        ));
        return rows;
    }
    if template != "orbic-service" {
        if p.web {
            rows.push(("page", Some(Hue::Teal), "serge", page));
        }
        if p.desktop {
            rows.push(("window", Some(Hue::Teal), "serge", "a native window".into()));
        }
        if p.ios {
            rows.push((
                "iOS",
                Some(Hue::Teal),
                "serge",
                "hyve build --format ios-sim".into(),
            ));
        }
        if p.android {
            rows.push((
                "Android",
                Some(Hue::Teal),
                "serge",
                "hyve build --format apk".into(),
            ));
        }
    }
    if template != "serge-app" {
        rows.push(("API", Some(Hue::Violet), "orbic", api));
    }
    rows
}

/// The result without questions (a script, CI, `--yes`): the plain block
/// scripts read.
fn report(c: &Created) {
    let s = term::symbols();
    let what = kind(c.template, c.platforms);
    println!();
    println!(
        "{} Created {} {} {what}",
        good(s.done),
        bold(&c.name),
        dim(s.dot),
    );
    let mut files = format!("{} files in {}", c.files, c.shown);
    if let Some(kept) = kept_words(c.kept) {
        files.push_str(&format!("; {kept}"));
    }
    if c.defaulted {
        println!(
            "  {}",
            dim(format!(
                "{files} (the defaults; `hyve {} --help` lists the choices)",
                c.command
            ))
        );
    } else {
        println!("  {}", dim(files));
    }
    if let Some(excluded) = &c.excluded {
        println!("  {}", dim(excluded));
    }
    println!();
    println!("{}", bold("Next:"));
    if let Some(p) = &c.cd {
        println!("  {}", accent(cd_command(p)));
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
            println!(
                "  {}   {}",
                accent(phone_build(c.platforms)),
                dim("builds the app; README.md says what it needs")
            );
        }
    }
    if c.template == "monorepo" {
        println!(
            "  {}   {}",
            accent("hyve add"),
            dim("adds an app or a library (hyve add --help)")
        );
    }
    let runs = starts(c.template, c.platforms).is_some();
    if c.dev_has_nothing || runs {
        println!();
    }
    if c.dev_has_nothing {
        println!(
            "{}",
            dim(format!(
                "Not starting `hyve dev`: {} runs only on a phone, so it has nothing to start.",
                c.name
            ))
        );
    }
    if runs {
        println!(
            "{}",
            dim("The first `hyve dev` installs the build tools it lacks (a few minutes, once).")
        );
        println!(
            "{}",
            dim("`hyve dev --no-install` only says what is missing. README.md has more.")
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn options_give_every_answer() {
        let o = parse(
            "init",
            &args(&[
                "notes",
                "--template",
                "serge-app",
                "--platforms",
                "web, ios",
                "--no-dev",
                "-y",
            ]),
        )
        .ok()
        .unwrap();
        assert_eq!(o.path.as_deref(), Some("notes"));
        assert_eq!(o.template, Some("serge-app"));
        assert_eq!(
            o.platforms,
            Some(Platforms::from_flags([true, false, true, false]))
        );
        assert_eq!(o.dev, Some(false));
        assert!(o.yes && !o.force && !o.standalone);
        // The `=` form.
        let o = parse(
            "init",
            &args(&["--template=monorepo", "--platforms=web,desktop", "--dev"]),
        )
        .ok()
        .unwrap();
        assert_eq!(o.template, Some("monorepo"));
        assert_eq!(
            o.platforms,
            Some(Platforms::from_flags([true, true, false, false]))
        );
        assert_eq!(o.dev, Some(true));
        assert!(parse("init", &args(&["--dev", "--no-dev"])).is_err());
        assert!(parse("init", &args(&["--yes=1"])).is_err());
    }

    #[test]
    fn a_platform_must_be_known_and_a_server_has_none() {
        assert!(parse("init", &args(&["--platforms", "web,tv"])).is_err());
        assert!(parse("init", &args(&["--platforms", ","])).is_err());
        assert!(parse("init", &args(&["--platforms"])).is_err());
        assert!(
            parse(
                "init",
                &args(&["--template", "orbic-service", "--platforms", "web"])
            )
            .is_err()
        );
        // Desktop alone is a choice: `hyve dev` opens the window.
        assert!(parse("init", &args(&["--platforms", "desktop"])).is_ok());
    }

    #[test]
    fn what_was_made_and_what_dev_starts() {
        let web = Platforms::DEFAULT;
        let all = Platforms::from_flags([true; 4]);
        let phone = Platforms::from_flags([false, false, true, false]);
        let window = Platforms::from_flags([false, true, false, false]);
        assert_eq!(kind("fullstack", web), "full-stack app for web");
        assert_eq!(
            kind("serge-app", all),
            "UI app for web, desktop, ios, android"
        );
        assert_eq!(kind("orbic-service", web), "API server");
        assert_eq!(kind("monorepo", web), "monorepo: web, api, shared");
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
            starts("serge-app", window).as_deref(),
            Some("the desktop window")
        );
        assert_eq!(
            starts("orbic-service", web).as_deref(),
            Some("the API server")
        );
        assert_eq!(starts("serge-app", phone), None);
        assert_eq!(
            starts("fullstack", phone).as_deref(),
            Some("the API server")
        );
        assert_eq!(starts("monorepo", web).as_deref(), Some("api and web"));
        assert_eq!(starts("monorepo", phone).as_deref(), Some("api"));
    }

    #[test]
    fn a_workspace_above_is_found_by_its_table() {
        let root = tempfile::tempdir().unwrap();
        let ws = root.path().join("ws");
        std::fs::create_dir_all(ws.join("apps")).unwrap();
        std::fs::write(
            ws.join("Cargo.toml"),
            "[[bin]]\nname = \"x\"\n\n[workspace] # here\nmembers = []\n",
        )
        .unwrap();
        let found = enclosing_workspace(&ws.join("apps/tools")).unwrap();
        assert_eq!(found.root, ws);
        assert!(found.virtual_root);
        // The folder's own manifest is not above it.
        assert!(enclosing_workspace(&ws).is_none());
        std::fs::write(
            ws.join("Cargo.toml"),
            "[package]\nname = \"x\"\n[workspace]\n",
        )
        .unwrap();
        assert!(!enclosing_workspace(&ws.join("t")).unwrap().virtual_root);
        assert_eq!(lexical(Path::new("/a/b/../c/./d")), PathBuf::from("/a/c/d"));
    }

    #[test]
    fn small_words() {
        assert_eq!(duration(Duration::from_micros(1400)), "1.4 ms");
        assert_eq!(duration(Duration::from_millis(12)), "12 ms");
        assert_eq!(duration(Duration::from_millis(1300)), "1.30 s");
        assert_eq!(kept_words((0, 0)), None);
        assert_eq!(
            kept_words((0, 1)).as_deref(),
            Some("kept 1 folder that was here")
        );
        assert_eq!(
            kept_words((1, 2)).as_deref(),
            Some("kept 1 file and 2 folders that were here")
        );
    }

    #[test]
    fn member_patterns_match_as_cargo_globs_do() {
        for (pattern, path) in [
            ("crates/*", "crates/tools"),
            ("./crates/*/", "crates/tools"),
            ("apps/*-v[0-9]", "apps/web-v2"),
            ("apps/[!x]*", "apps/web"),
            ("apps/w?b", "apps/web"),
            ("**/tools", "a/b/tools"),
            ("a/**", "a/b/c"),
            ("[]x]", "]"),
        ] {
            assert!(glob_matches(pattern, path), "{pattern} {path}");
        }
        for (pattern, path) in [
            ("crates/*", "crates/tools/inner"),
            ("crates/*", "apps/tools"),
            ("apps/*-v[0-9]", "apps/web-va"),
            ("apps/[!w]*", "apps/web"),
            ("apps/w?b", "apps/wb"),
            ("apps/[x", "apps/x"),
        ] {
            assert!(!glob_matches(pattern, path), "{pattern} {path}");
        }
    }

    #[test]
    fn a_cd_command_works_as_typed() {
        for (path, typed) in [
            ("notes", "cd notes"),
            ("../notes", "cd ../notes"),
            ("~/code/notes", "cd ~/code/notes"),
            ("my dir/notes", "cd 'my dir/notes'"),
            ("~/my dir/notes", "cd ~/'my dir/notes'"),
            ("it's", "cd 'it'\\''s'"),
            ("=x/notes", "cd '=x/notes'"),
            ("./-d/notes", "cd ./-d/notes"),
            ("./~/notes", "cd './~/notes'"),
        ] {
            assert_eq!(cd_command(path), typed);
        }
        // A folder named `~` or `-d` here is written as one from here.
        let cwd = Path::new("/w/p");
        assert_eq!(
            Place::new(cwd, Some("~/notes")).cd.as_deref(),
            Some("./~/notes")
        );
        assert_eq!(Place::new(cwd, Some("~/notes")).shown(), "./~/notes");
        assert_eq!(
            Place::new(cwd, Some("-d/notes")).cd.as_deref(),
            Some("./-d/notes")
        );
    }

    #[test]
    fn a_separate_project_is_kept_out_of_a_pattern_that_takes_it_in() {
        let root = tempfile::tempdir().unwrap();
        let ws = Enclosing {
            root: root.path().to_path_buf(),
            virtual_root: true,
        };
        let write = |text: &str| std::fs::write(root.path().join("Cargo.toml"), text).unwrap();
        let tools = root.path().join("crates/tools");
        write("[workspace]\nmembers = [\"crates/*\"]\n");
        assert_eq!(
            taken_in(&ws, &tools).unwrap(),
            Some(("crates/tools".into(), "crates/*".into()))
        );
        let x = exclusion(&ws, &tools, &[], "hyve init crates/tools --standalone")
            .ok()
            .flatten()
            .unwrap();
        assert_eq!(x.folder, "crates/tools");
        assert_eq!(
            x.after,
            "[workspace]\nexclude = [\n    \"crates/tools\",\n]\nmembers = [\"crates/*\"]\n"
        );
        // A pattern that takes in the stand-in takes in most typed names,
        // so the hint still names the exclude before the name is asked.
        write("[workspace]\nmembers = [\"crates/[a-z]*\"]\n");
        assert_eq!(
            kept_out_hint(&ws, &root.path().join("crates/my-app"), false).as_deref(),
            Some("crates/<name>")
        );
        write("[workspace]\nmembers = [\"crates/*\"]\n");
        // The question's hint, before the name is asked and after.
        let stand_in = root.path().join("crates/my-app");
        assert_eq!(
            kept_out_hint(&ws, &stand_in, false).as_deref(),
            Some("crates/<name>")
        );
        assert_eq!(
            kept_out_hint(&ws, &stand_in, true).as_deref(),
            Some("crates/my-app")
        );
        // Deeper down, the folder made on the way is the one taken in; a
        // folder that is there already may be a member, and stays one.
        let sub = root.path().join("crates/t/sub");
        assert_eq!(
            taken_in(&ws, &sub).unwrap(),
            Some(("crates/t".into(), "crates/*".into()))
        );
        std::fs::create_dir_all(root.path().join("crates/t")).unwrap();
        assert_eq!(taken_in(&ws, &sub).unwrap(), None);
        write("[workspace]\nmembers = [\"crates/*/*\"]\n");
        assert_eq!(
            taken_in(&ws, &sub).unwrap(),
            Some(("crates/t/sub".into(), "crates/*/*".into()))
        );
        write("[workspace]\nmembers = [\"crates/*\"]\n");
        // A list of folders, or a folder `exclude` covers, takes nothing in.
        write("[workspace]\nmembers = [\"crates/tools\"]\n");
        assert_eq!(taken_in(&ws, &tools).unwrap(), None);
        write("[workspace]\nmembers = [\"crates/*\"]\nexclude = [\"./crates/\"]\n");
        assert_eq!(taken_in(&ws, &tools).unwrap(), None);
        assert!(
            exclusion(&ws, &tools, &[], "again")
                .ok()
                .is_some_and(|x| x.is_none())
        );
        // A table hyve cannot read as a whole: its lists are read alone,
        // and the exclude it cannot write is asked for by hand.
        let odd = "metadata.note = \"\"\"\nhello\n\"\"\"\n";
        write(&format!("[workspace]\nmembers = [\"crates/*\"]\n{odd}"));
        let Err(Fail::Failed(why, Some(help))) = exclusion(&ws, &tools, &[], "again") else {
            panic!("an exclude hyve cannot write is refused");
        };
        assert!(why.contains("takes crates/tools in"), "{why}");
        assert!(
            help.contains("add \"crates/tools\" to [workspace] exclude"),
            "{help}"
        );
        write(&format!(
            "[workspace]\nmembers = [\"crates/*\"]\nexclude = [\"crates/tools\"]\n{odd}"
        ));
        assert!(matches!(exclusion(&ws, &tools, &[], "again"), Ok(None)));
        // Members hyve cannot read at all: refused, nothing guessed.
        write("[workspace]\nmembers = [\"crates/*\"\nmetadata.on = 2024-01-01\n");
        assert!(exclusion(&ws, &tools, &[], "again").is_err());
        // Into a folder that is there already: what a pattern would take
        // in, or a member in it, is refused rather than broken.
        let crates = root.path().join("crates");
        write("[workspace]\nmembers = [\"crates/*\"]\n");
        let writes = ["src".to_owned(), "tests".to_owned()];
        let Err(Fail::Failed(why, _)) = exclusion(&ws, &crates, &writes, "again") else {
            panic!("crates/src would be a member");
        };
        assert!(
            why.contains("takes in crates/src, a folder the project writes"),
            "{why}"
        );
        write("[workspace]\nmembers = [\"crates/t\"]\n");
        let Err(Fail::Failed(why, _)) = exclusion(&ws, &crates, &writes, "again") else {
            panic!("crates/t is a member");
        };
        assert!(why.starts_with("crates/t is a member"), "{why}");
        write("[workspace]\nmembers = [\"apps/*\"]\n");
        assert!(matches!(
            exclusion(&ws, &crates, &writes, "again"),
            Ok(None)
        ));
        // A pattern that reaches deeper: what the project writes further
        // down is refused in a folder there already, and in a new folder
        // that folder is left out.
        write("[workspace]\nmembers = [\"crates/*/*\"]\n");
        let deep = ["src".to_owned(), "src/bin".to_owned()];
        let Err(Fail::Failed(why, _)) = exclusion(&ws, &crates, &deep, "again") else {
            panic!("crates/src/bin would be a member");
        };
        assert!(why.contains("takes in crates/src/bin"), "{why}");
        let fresh = root.path().join("crates/fresh");
        let x = exclusion(&ws, &fresh, &deep, "again")
            .ok()
            .flatten()
            .unwrap();
        assert_eq!(x.folder, "crates/fresh");
        // A package under the folder, in no workspace of its own, would be
        // taken into the project's.
        std::fs::create_dir_all(root.path().join("crates/g/a")).unwrap();
        std::fs::write(
            root.path().join("crates/g/a/Cargo.toml"),
            "[package]\nname = \"a\"\n",
        )
        .unwrap();
        write("[workspace]\nmembers = [\"apps/*\"]\nexclude = [\"crates\"]\n");
        let Err(Fail::Failed(why, _)) = exclusion(&ws, &crates, &writes, "again") else {
            panic!("crates/g/a is a package under crates");
        };
        assert!(why.starts_with("crates/g/a is a package"), "{why}");
        // A workspace of its own there keeps its members.
        std::fs::write(
            root.path().join("crates/g/a/Cargo.toml"),
            "[package]\nname = \"a\"\n\n[workspace]\n",
        )
        .unwrap();
        assert!(matches!(
            exclusion(&ws, &crates, &writes, "again"),
            Ok(None)
        ));
        // Over the workspace's root itself.
        let Err(Fail::Failed(why, _)) = exclusion(&ws, root.path(), &writes, "again") else {
            panic!("the root is refused");
        };
        assert!(
            why.starts_with("this is the root of the workspace"),
            "{why}"
        );
    }

    #[test]
    fn a_place_is_named_from_where_it_is() {
        let cwd = Path::new("/w/p1/inner");
        let at = |path: Option<&str>| {
            let p = Place::new(cwd, path);
            (package_name(&p.dir), p.cd.clone(), p.shown())
        };
        let here = ("inner".to_owned(), None, "this folder".to_owned());
        assert_eq!(at(None), here);
        assert_eq!(at(Some(".")), here);
        assert_eq!(at(Some("./")), here);
        assert_eq!(at(Some("x/..")), here);
        assert_eq!(
            at(Some("..")),
            ("p1".into(), Some("..".into()), "..".into())
        );
        assert_eq!(
            at(Some("../sib/")),
            ("sib".into(), Some("../sib".into()), "../sib".into())
        );
        assert_eq!(
            at(Some("./notes/")),
            ("notes".into(), Some("notes".into()), "./notes".into())
        );
        assert_eq!(
            at(Some("/w/p1/inner/a/b")),
            ("b".into(), Some("a/b".into()), "./a/b".into())
        );
        assert_eq!(
            at(Some("/elsewhere/x")).2,
            "/elsewhere/x",
            "an absolute path elsewhere is shown as given"
        );
    }

    #[test]
    fn what_to_type_instead_fits_the_options() {
        let virtual_root = Enclosing {
            root: PathBuf::from("/w/mono"),
            virtual_root: true,
        };
        let one = Enclosing {
            root: PathBuf::from("/w/one"),
            virtual_root: false,
        };
        let help = |ws: &Enclosing, list: &[&str]| {
            let given = args(list);
            let o = parse("init", &given).ok().unwrap();
            let name = o.path.clone();
            inside_help(ws, &o, &given, name.as_deref())
        };
        assert_eq!(
            help(&virtual_root, &["tools"]),
            "`hyve add ui tools` adds an app to it; `hyve init tools --standalone` makes a separate project"
        );
        assert_eq!(
            help(&virtual_root, &["billing", "--template=orbic-service"]),
            "`hyve add api billing` adds an API server to it; `hyve init billing --template=orbic-service --standalone` makes a separate project"
        );
        assert!(
            help(&virtual_root, &["--template", "monorepo"])
                .starts_with("`hyve init --template monorepo --standalone` makes")
        );
        // A full-stack app is two members, each named as it can be typed.
        assert!(
            help(&virtual_root, &["notes", "--template", "fullstack"]).starts_with(
                "`hyve add api notes-api` and `hyve add ui notes --api notes-api` add an API server and its UI to it;"
            )
        );
        let long = "a".repeat(64);
        let api = help(&virtual_root, &[&long, "--template", "fullstack"])
            .split('`')
            .nth(1)
            .unwrap()
            .rsplit(' ')
            .next()
            .unwrap()
            .to_owned();
        assert!(templates::valid_name(&api), "{api}");
        let one_package = help(&one, &["x"]);
        assert!(
            one_package.starts_with("`hyve init x --standalone`")
                && !one_package.contains("hyve add ui"),
            "{one_package}"
        );
        assert_eq!(
            command_line("init", &args(&["my app", "-y"]), "--standalone"),
            "hyve init 'my app' -y --standalone"
        );
        // A name a member has is left for `hyve add` to ask, which would
        // refuse it as given.
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("apps/web")).unwrap();
        let mono = Enclosing {
            root: root.path().to_path_buf(),
            virtual_root: true,
        };
        assert!(help(&mono, &["web"]).starts_with("`hyve add ui <name>` adds an app"));
        assert!(
            help(&mono, &["notes"]).starts_with("`hyve add ui notes` adds an app"),
            "a free name is still offered"
        );
        // A folder of the other kind does not take the name.
        std::fs::create_dir_all(root.path().join("crates/notes")).unwrap();
        assert!(help(&mono, &["notes"]).starts_with("`hyve add ui notes` adds an app"));
        // A member's package name, and a crate the workspace uses.
        std::fs::create_dir_all(root.path().join("apps/frontend")).unwrap();
        std::fs::write(
            root.path().join("apps/frontend/Cargo.toml"),
            "[package]\nname = \"site\"\n",
        )
        .unwrap();
        std::fs::write(
            root.path().join("Cargo.toml"),
            "[workspace]\nmembers = [\"apps/*\"]\n\n[workspace.dependencies]\nserde = \"1\"\n",
        )
        .unwrap();
        assert!(help(&mono, &["site"]).starts_with("`hyve add ui <name>`"));
        assert!(help(&mono, &["serde"]).starts_with("`hyve add ui <name>`"));
        std::fs::create_dir_all(root.path().join("apps/notes-api")).unwrap();
        assert!(
            help(&mono, &["notes", "--template", "fullstack"])
                .starts_with("`hyve add api <name>-api` and `hyve add ui <name> --api <name>-api`")
        );
    }

    #[test]
    fn what_is_in_the_way_is_said_before_the_questions() {
        let root = tempfile::tempdir().unwrap();
        let cwd = root.path().canonicalize().unwrap();
        std::fs::write(cwd.join("afile"), "mine").unwrap();
        let place = |p: &str| Place::new(&cwd, Some(p));
        let given = |list: &[&str]| {
            let given = args(list);
            (parse("init", &given).ok().unwrap(), given)
        };
        let check = |list: &[&str], questions: bool| {
            let (o, given) = given(list);
            in_the_way(&place(list[0]), &cwd, &o, &given, questions)
        };
        let failed = |r: Result<(), Fail>| match r {
            Err(Fail::Failed(message, _)) => message,
            _ => panic!("not refused"),
        };
        let usage = |r: Result<(), Fail>| match r {
            Err(Fail::Usage(message, help)) => (message, help.unwrap_or_default()),
            _ => panic!("not a usage error"),
        };
        assert_eq!(
            failed(check(&["afile"], false)),
            "./afile is a file, not a folder"
        );
        assert_eq!(
            failed(check(&["afile/sub", "--force"], false)),
            "./afile is a file, not a folder"
        );
        std::fs::create_dir(cwd.join("old")).unwrap();
        std::fs::write(cwd.join("old/Cargo.toml"), "").unwrap();
        // Only when questions follow; then `--force` lets it on.
        assert!(check(&["old"], false).is_ok());
        assert_eq!(
            failed(check(&["old"], true)),
            "a file already exists in ./old: Cargo.toml"
        );
        assert!(check(&["old", "--force"], true).is_ok());
        // A name that cannot name a package: a monorepo, whose packages
        // have names of their own, takes it when it has the shape. With
        // nobody to ask, the template is the default one, and the help
        // says how to make the monorepo.
        let (message, help) = usage(check(&["Old", "-y"], false));
        assert_eq!(
            message,
            "`Old` cannot be a package name: package names are lowercase, like `old`"
        );
        assert_eq!(
            help,
            "the folder's name names the package: `hyve init old`; a monorepo takes it as it is: `hyve init Old -y --template monorepo`"
        );
        // With what to build still to be asked, the answer decides.
        assert!(check(&["MyCo"], true).is_ok());
        let (message, _) = usage(check(&["1co"], true));
        assert_eq!(
            message,
            format!("`1co` cannot name the project: {}", templates::PROJECT_RULE)
        );
        assert!(check(&["MyCo", "--template", "monorepo", "-y"], false).is_ok());
        assert!(check(&["serge", "--template=monorepo"], true).is_ok());
        let (message, help) = usage(check(&["Notes", "--template", "serge-app"], true));
        assert!(message.starts_with("`Notes` cannot be a package name"));
        assert_eq!(
            help,
            "the folder's name names the package: `hyve init notes`"
        );
        let (message, help) = usage(check(&["my.co", "--template", "monorepo"], false));
        assert_eq!(
            message,
            format!(
                "`my.co` cannot name the project: {}",
                templates::PROJECT_RULE
            )
        );
        assert!(help.starts_with("the folder's name names the project"));
        // `.` at the name question.
        let old = cwd.join("old");
        assert_eq!(
            name_problem(".", "old", &old, None, false),
            Err("this folder has a Cargo.toml already; type a name for a new folder".into())
        );
        assert!(name_problem(".", "old", &old, None, true).is_ok());
        assert_eq!(
            name_problem("MyApp", "old", &old, Some("fullstack"), false),
            Err(
                "`MyApp` cannot be a package name: package names are lowercase, like `my-app`"
                    .into()
            )
        );
        assert!(name_problem("MyCo", "old", &old, Some("monorepo"), false).is_ok());
        assert_eq!(
            name_problem("1co", "old", &old, Some("monorepo"), false),
            Err(format!(
                "`1co` cannot name the project: {}",
                templates::PROJECT_RULE
            ))
        );
    }

    #[test]
    fn a_file_where_a_folder_goes_stops_even_force() {
        let root = tempfile::tempdir().unwrap();
        let cwd = root.path().canonicalize().unwrap();
        std::fs::create_dir_all(cwd.join("y")).unwrap();
        std::fs::write(cwd.join("y/src"), "mine").unwrap();
        std::fs::create_dir_all(cwd.join("z/Cargo.toml")).unwrap();
        std::fs::create_dir_all(cwd.join("ok/src")).unwrap();
        std::fs::write(cwd.join("ok/src/lib.rs"), "mine").unwrap();
        let said = |at: &str| {
            let files = templates::render("serge-app", at, Platforms::DEFAULT);
            match wrong_kind(&Place::new(&cwd, Some(at)), &files) {
                Some(Fail::Failed(message, _)) => Some(message),
                _ => None,
            }
        };
        assert_eq!(
            said("y").as_deref(),
            Some("src in ./y is a file where the project needs a folder")
        );
        assert_eq!(
            said("z").as_deref(),
            Some("Cargo.toml in ./z is a folder where the project needs a file")
        );
        // A file where a file goes is for `--force` to say.
        assert_eq!(said("ok"), None);
        assert_eq!(said("new"), None);
    }

    /// No line runs past its room, and a no-break space keeps two words
    /// on one line.
    #[test]
    fn wrapped_lines_fit() {
        let text = "Start a monorepo with `hyve init <name> --template monorepo`.";
        let lines = wrap(text, 60);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines.iter().all(|l| display_width(l) <= 60), "{lines:?}");
        let lines = wrap("The first hyve\u{a0}dev builds the tools", 16);
        assert!(lines.contains(&"hyve dev builds".to_owned()), "{lines:?}");
        // A command in backticks is not broken where it fits on a line.
        let lines = wrap("help: nothing was written: `hyve init my-co-eighty`", 40);
        assert_eq!(
            lines,
            ["help: nothing was written:", "`hyve init my-co-eighty`"],
            "{lines:?}"
        );
        // One wider than the room breaks at its spaces, never inside the
        // name; only a name wider than the room runs over.
        let lines = wrap("help: `hyve init my-company-name-is-quite-long`", 36);
        assert_eq!(
            lines,
            ["help: `hyve init", "my-company-name-is-quite-long`"],
            "{lines:?}"
        );
        let lines = wrap("`hyve init a-name-that-is-wider-than-the-room`", 20);
        assert_eq!(
            lines,
            ["`hyve init", "a-name-that-is-wider-than-the-room`"],
            "{lines:?}"
        );
    }
}
