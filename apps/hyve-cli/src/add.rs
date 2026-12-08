//! `hyve add` and `hyve remove` (`docs/01-dx-and-dsl.md` §2, "모노레포와
//! `hyve add`/`hyve remove`"): apps and libraries in a monorepo.
//!
//! `hyve add ui|api|lib <name>` writes the member's folder (`apps/<name>`
//! or `crates/<name>`) from the templates and lists it in the root's
//! `[workspace] members`; a library also gets its line in
//! `[workspace.dependencies]`. `hyve remove <name|path>...` takes members
//! off that list and deletes their folders.
//!
//! Both edit only those tables of the root `Cargo.toml` ([`crate::manifest`];
//! `hyve remove --keep-files` puts the kept folder in `[workspace] exclude`)
//! and have `cargo metadata --no-deps` check the result before anything is
//! left changed: when Cargo does not accept it, the root is put back as it
//! was (and a new folder is removed). An API server added to a workspace
//! without a `hyve.toml` gets one with the database settings orbic's tools
//! read. The root is read once; when it has changed by the time it would be
//! written (someone edited it while hyve was asking), nothing is written.
//! `hyve remove` refuses while another member depends on one it would
//! remove, never removes the last member, and asks for the name to be typed
//! before it deletes work git does not have.
//!
//! On a terminal they ask for what the arguments leave out and draw on
//! hyve's rail; elsewhere they ask nothing and print a plain block.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use hyve_core::Value;
use hyve_diagnostics::suggest;
use hyve_serde::from_json;
use textwrap::core::display_width;

use crate::brand;
use crate::init::{self, PLACES};
use crate::manifest::{self, Unreadable};
use crate::templates::{self, MemberKind, MemberOptions, Platforms, WorkspaceHas};
use crate::term::{self, accent, bold, dim, good, wrap};
use crate::theme::{self, Ink};
use crate::workspace::{Member, NotFound, Workspace, cargo_error};
use crate::{Fail, unknown_option};

/// What `hyve add` adds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Ui,
    Api,
    Lib,
}

const KINDS: [&str; 3] = ["ui", "api", "lib"];

/// A new API server's first port: the monorepo's own server has 3000.
const FIRST_ADDED_SERVER_PORT: u16 = templates::FIRST_SERVER_PORT + 1;

/// Names a member cannot have beside the workspace's own packages: the
/// crates the apps use.
pub(crate) const DEPENDENCY_NAMES: [&str; 4] = ["orbic", "serge", "tokio", "wasm-bindgen"];

impl Kind {
    fn from_word(word: &str) -> Option<Kind> {
        match word {
            "ui" => Some(Kind::Ui),
            "api" => Some(Kind::Api),
            "lib" => Some(Kind::Lib),
            _ => None,
        }
    }

    fn word(self) -> &'static str {
        match self {
            Kind::Ui => "ui",
            Kind::Api => "api",
            Kind::Lib => "lib",
        }
    }

    /// The folder its members go in.
    fn folder(self) -> &'static str {
        match self {
            Kind::Ui | Kind::Api => "apps",
            Kind::Lib => "crates",
        }
    }

    /// The name offered when it is asked.
    fn first_name(self) -> &'static str {
        match self {
            Kind::Ui => "admin",
            Kind::Api => "billing",
            Kind::Lib => "common",
        }
    }

    fn template(self) -> MemberKind {
        match self {
            Kind::Ui => MemberKind::Ui,
            Kind::Api => MemberKind::Api,
            Kind::Lib => MemberKind::Lib,
        }
    }

    /// The question that asks its name.
    fn name_question(self) -> &'static str {
        match self {
            Kind::Ui => "App name",
            Kind::Api => "Server name",
            Kind::Lib => "Library name",
        }
    }
}

const ADD_OPTIONS: [&str; 5] = ["--platforms", "--port", "--api", "--yes", "-y"];

#[derive(Default)]
struct AddOptions {
    kind: Option<Kind>,
    name: Option<String>,
    platforms: Option<Platforms>,
    port: Option<u16>,
    api: Option<String>,
    yes: bool,
}

/// The value of `flag`: after `=`, or the next argument.
fn value(
    flag: &str,
    inline: Option<&str>,
    rest: &mut std::slice::Iter<String>,
    what: &str,
) -> Result<String, Fail> {
    inline
        .map(str::to_owned)
        .or_else(|| rest.next().cloned())
        .ok_or_else(|| Fail::Usage(format!("`{flag}` needs {what}"), None))
}

fn parse_add(args: &[String]) -> Result<AddOptions, Fail> {
    let mut o = AddOptions::default();
    let mut words = 0;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, v)) if matches!(flag, "--platforms" | "--port" | "--api") => {
                (flag, Some(v))
            }
            _ => (arg.as_str(), None),
        };
        match flag {
            "--platforms" => {
                let list = value(flag, inline, &mut it, "a list")?;
                o.platforms = Some(init::platforms(&list)?);
            }
            "--port" => {
                let port = value(flag, inline, &mut it, "a port number")?;
                o.port = Some(port.parse::<u16>().ok().filter(|p| *p > 0).ok_or_else(|| {
                    Fail::Usage(
                        format!("`{port}` is not a port"),
                        Some("a number from 1 to 65535".into()),
                    )
                })?);
            }
            "--api" => o.api = Some(value(flag, inline, &mut it, "an API server's name")?),
            "--yes" | "-y" => o.yes = true,
            word if !word.starts_with('-') && words < 2 => {
                if words == 0 {
                    o.kind = Some(kind(word)?);
                } else {
                    o.name = Some(word.to_owned());
                }
                words += 1;
            }
            _ => return Err(unknown_option("add", arg, &ADD_OPTIONS)),
        }
    }
    let only = |flag: &str, kinds: &str| {
        Err(Fail::Usage(
            format!("`{flag}` is for `{kinds}`"),
            Some("`hyve add --help` lists what each kind takes".into()),
        ))
    };
    match o.kind {
        Some(Kind::Api | Kind::Lib) if o.platforms.is_some() => only("--platforms", "hyve add ui"),
        Some(Kind::Api | Kind::Lib) if o.api.is_some() => only("--api", "hyve add ui"),
        Some(Kind::Lib) if o.port.is_some() => only("--port", "hyve add ui` and `hyve add api"),
        _ => Ok(o),
    }
}

/// The kind a word names.
fn kind(word: &str) -> Result<Kind, Fail> {
    Kind::from_word(word).ok_or_else(|| {
        let help = match suggest(word, KINDS) {
            Some(k) => format!("did you mean `hyve add {k}`?"),
            None if templates::valid_name(word) => format!(
                "say what `{word}` is: `hyve add ui {word}`, `hyve add api {word}` or `hyve add lib {word}`"
            ),
            None => "kinds: ui (a serge UI app), api (an orbic API server), lib (a library)".into(),
        };
        Fail::Usage(format!("unknown kind `{word}`"), Some(help))
    })
}

/// The monorepo `hyve add` and `hyve remove` work on.
struct Monorepo {
    ws: Workspace,
    /// The root `Cargo.toml`, and its text as it was read.
    manifest: PathBuf,
    text: String,
    /// The root folder's name: the project's.
    name: String,
}

impl Monorepo {
    /// The workspace around the working directory; it must be a monorepo
    /// (a root without a package of its own).
    fn find(command: &str) -> Result<Monorepo, Fail> {
        let ws = Workspace::find_or_refusal().map_err(|e| match e {
            NotFound::Refused(stderr) => not_a_workspace(command, &stderr),
            NotFound::Failed(fail) => fail,
        })?;
        let root = ws.root().to_path_buf();
        let name = init::package_name(&root);
        if !ws.virtual_root {
            let package = ws
                .members
                .iter()
                .find(|m| m.dir == root)
                .map_or(name.clone(), |m| m.name.clone());
            return Err(match command {
                "add" => Fail::Failed(
                    format!("{package} is one package; `hyve add` adds apps to a monorepo"),
                    Some(
                        "start one with `hyve new <name> --template monorepo`; turning a package into a monorepo in place is not in this release"
                            .into(),
                    ),
                ),
                _ => Fail::Failed(
                    format!("nothing to remove: {package} is one package"),
                    Some("`hyve remove` removes the apps and libraries of a monorepo".into()),
                ),
            });
        }
        let manifest = root.join("Cargo.toml");
        // hyve writes the root by moving a new file over it: over a link,
        // that would leave a file where the link was and the file it points
        // to as it was.
        if let Ok(target) = std::fs::read_link(&manifest) {
            return Err(Fail::Failed(
                format!(
                    "Cargo.toml is a link to {}; hyve {command} edits only a regular file",
                    target.display()
                ),
                Some(format!(
                    "{}; make the edit in {} by hand",
                    nothing(command),
                    target.display()
                )),
            ));
        }
        let text = std::fs::read_to_string(&manifest).map_err(|e| {
            Fail::Failed(format!("could not read {}: {e}", manifest.display()), None)
        })?;
        Ok(Monorepo {
            ws,
            manifest,
            text,
            name,
        })
    }

    fn root(&self) -> &Path {
        self.ws.root()
    }

    /// Fails when the root `Cargo.toml` is no longer the text that was read:
    /// someone edited it while hyve was asking, and an edit made from the
    /// old text would undo theirs. `again` is the command that does the
    /// same once more (`hyve remove web`).
    fn unchanged(&self, command: &str, again: &str) -> Result<(), Fail> {
        match std::fs::read_to_string(&self.manifest) {
            Ok(now) if now == self.text => Ok(()),
            _ => Err(Fail::Failed(
                "Cargo.toml changed while hyve was working on it".into(),
                Some(format!("{}; run `{again}` again", nothing(command))),
            )),
        }
    }

    /// Puts the root back as it was read, when it still holds `wrote`;
    /// otherwise someone wrote it since, and it is left alone. Says why it
    /// was not put back.
    fn put_back(&self, wrote: &str) -> Result<(), String> {
        match std::fs::read_to_string(&self.manifest) {
            Ok(now) if now == wrote => write_root(&self.manifest, &self.text)
                .map_err(|e| format!("Cargo.toml could not be put back ({e})")),
            _ => Err("Cargo.toml changed after hyve wrote it, so hyve left it as it is".into()),
        }
    }

    /// A member's folder, relative to the root and `/`-separated.
    fn folder(&self, m: &Member) -> String {
        relative(self.root(), &m.dir)
    }

    /// `add · notes (3 members)`, for the header.
    fn title(&self, verb: &str) -> String {
        let g = brand::glyphs();
        format!(
            "{verb} {} {} ({})",
            g.dot,
            self.name,
            count(self.ws.members.len(), "member", "members")
        )
    }

    /// Every port a member declares for `hyve dev`.
    fn declared_ports(&self) -> Vec<(u16, &str, &'static str)> {
        let mut ports = Vec::new();
        for m in &self.ws.members {
            if let Some(p) = m.dev_port {
                ports.push((p, m.name.as_str(), "dev-port"));
            }
            if let Some(p) = m.server_port {
                ports.push((p, m.name.as_str(), "server-port"));
            }
        }
        ports
    }

    /// The members that declare an orbic server.
    fn servers(&self) -> Vec<&Member> {
        let mut servers: Vec<&Member> = self
            .ws
            .members
            .iter()
            .filter(|m| m.server.is_some())
            .collect();
        servers.sort_by_key(|m| self.folder(m));
        servers
    }

    /// The members whose path dependencies reach into `target`'s folder.
    fn users_of(&self, target: &Member) -> Vec<&Member> {
        let mut users: Vec<&Member> = self
            .ws
            .members
            .iter()
            .filter(|m| {
                m.name != target.name && m.path_deps.iter().any(|d| d.starts_with(&target.dir))
            })
            .collect();
        users.sort_by_key(|m| self.folder(m));
        users
    }
}

/// "1 member", "3 members".
fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

/// "web", "web and api", "web, api and shared".
fn and_list(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// What a member is, in a few words.
fn what_member(m: &Member) -> &'static str {
    match (m.is_ui(), m.server.is_some()) {
        (true, true) => "UI app and API server",
        (true, false) => "UI app",
        (false, true) => "API server",
        (false, false) => "library",
    }
}

/// The first port from `from` that no member declares and `free` says
/// nothing listens on. Declared ports are skipped before any is tried.
fn next_port(from: u16, declared: &[u16], free: impl Fn(u16) -> bool) -> u16 {
    (from..=u16::MAX)
        .find(|p| !declared.contains(p) && free(*p))
        .unwrap_or(from)
}

/// Whether nothing listens on `port` on this machine now.
fn free(port: u16) -> bool {
    std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).is_ok()
}

/// What a new member's name must not clash with.
#[derive(Clone)]
struct Taken {
    root: PathBuf,
    /// Packages of the workspace: (name, folder).
    packages: Vec<(String, String)>,
    /// Keys of `[workspace.dependencies]`.
    dependencies: Vec<String>,
}

impl Taken {
    /// Why `name` cannot be a new member of `kind`, if it cannot.
    fn problem(&self, name: &str, kind: Kind) -> Option<String> {
        if !templates::valid_name(name) {
            return Some(format!(
                "`{name}` cannot be a package name: {}",
                templates::NAME_RULE
            ));
        }
        if let Some((_, folder)) = self.packages.iter().find(|(n, _)| n == name) {
            return Some(format!("`{name}` is a package here already ({folder})"));
        }
        let folder = format!("{}/{name}", kind.folder());
        if self.root.join(&folder).exists() {
            return Some(format!("{folder} is already there"));
        }
        if self.dependencies.iter().any(|d| d == name) || DEPENDENCY_NAMES.contains(&name) {
            return Some(format!("`{name}` names a crate the workspace uses already"));
        }
        None
    }

    /// The name to offer: `admin`, else `admin-2`, `admin-3`, …
    fn first_free(&self, kind: Kind) -> String {
        let base = kind.first_name();
        std::iter::once(base.to_owned())
            .chain((2..).map(|n| format!("{base}-{n}")))
            .find(|n| self.problem(n, kind).is_none())
            .unwrap_or_else(|| base.to_owned())
    }
}

/// An edit `hyve add` or `hyve remove` cannot make to the root.
fn unreadable(command: &str, e: &Unreadable, table: &str, by_hand: &str) -> Fail {
    let message = if e.line == 0 {
        format!("hyve {command} edits {table}, and Cargo.toml has {}", e.why)
    } else {
        format!(
            "hyve {command} edits {table}, and that table in Cargo.toml uses syntax hyve does not read ({})",
            e.place()
        )
    };
    Fail::Failed(message, Some(format!("{}; {by_hand}", nothing(command))))
}

/// Whether a new member of `kind` can be written in the root `text`: a
/// library's line goes in [workspace.dependencies], which is known before
/// its name is asked.
fn dependency_table(text: &str, kind: Kind) -> Result<(), Fail> {
    if kind != Kind::Lib {
        return Ok(());
    }
    manifest::can_add_dependency(text).map_err(|e| {
        Fail::Failed(
            format!(
                "a library's line goes in [workspace.dependencies], and Cargo.toml writes the workspace's dependencies in a way hyve does not edit ({})",
                e.place()
            ),
            Some(
                "nothing was written; add the library by hand, or give [workspace.dependencies] a header of its own"
                    .into(),
            ),
        )
    })
}

/// What a refusal of `hyve <command>` left as it was.
fn nothing(command: &str) -> &'static str {
    if command == "add" {
        "nothing was written"
    } else {
        "nothing was removed"
    }
}

/// Why `hyve add` or `hyve remove` has no workspace to work on, when Cargo
/// refuses to read it (`stderr`). Where hyve can tell why from the files, it
/// says which line to change: a listed member without its `Cargo.toml`, or a
/// working directory in a folder the root does not list.
fn not_a_workspace(command: &str, stderr: &str) -> Fail {
    let cargo_says = cargo_error(stderr);
    let cwd = std::env::current_dir().unwrap_or_default();
    // The root Cargo would use: the nearest Cargo.toml up with [workspace].
    let found = cwd.ancestors().find_map(|dir| {
        let text = std::fs::read_to_string(dir.join("Cargo.toml")).ok()?;
        manifest::has_workspace(&text).then(|| (dir.to_path_buf(), text))
    });
    let Some((root, text)) = found else {
        // A Cargo.toml here or above that Cargo cannot read (a package's
        // own, half edited) is not the absence of one.
        if !stderr.contains("could not find `Cargo.toml`") {
            return Fail::Failed(
                format!("Cargo could not read the workspace: {cargo_says}"),
                Some("fix what it names, then run the command again".into()),
            );
        }
        return Fail::Failed(
            format!("no Cargo workspace here: {cargo_says}"),
            Some(format!(
                "`hyve {command}` works in a monorepo; `hyve new <name> --template monorepo` makes one"
            )),
        );
    };
    let file = if root == cwd {
        "Cargo.toml".to_owned()
    } else {
        init::shown_path(&root.join("Cargo.toml"))
    };
    let listed = manifest::members(&text).unwrap_or_default();
    let missing: Vec<&str> = listed
        .iter()
        .map(String::as_str)
        .filter(|p| !manifest::is_pattern(p) && !root.join(p).join("Cargo.toml").is_file())
        .collect();
    if !missing.is_empty() {
        let (are, have) = if missing.len() == 1 {
            ("is", "has")
        } else {
            ("are", "have")
        };
        let lines: Vec<String> = missing.iter().map(|p| format!("\"{p}\"")).collect();
        return Fail::Failed(
            format!(
                "{} {are} in [workspace] members but {have} no Cargo.toml",
                and_list(&missing)
            ),
            Some(format!(
                "{}; take {} out of [workspace] members in {file}, or put the folder back",
                nothing(command),
                and_list(&lines.iter().map(String::as_str).collect::<Vec<_>>())
            )),
        );
    }
    // The package the working directory is in, when the root leaves it out
    // (a folder `hyve remove --keep-files` kept).
    let package = cwd
        .ancestors()
        .take_while(|d| d.starts_with(&root) && *d != root)
        .find(|d| d.join("Cargo.toml").is_file());
    if let Some(dir) = package {
        let rel = relative(&root, dir);
        let excluded = manifest::excluded(&text).unwrap_or_default();
        let left_out = excluded.iter().any(|p| manifest::same_path(p, &rel))
            || !listed
                .iter()
                .any(|p| manifest::is_pattern(p) || manifest::same_path(p, &rel));
        if left_out {
            return Fail::Failed(
                format!(
                    "{rel} is inside the workspace at {} but not one of its members",
                    init::shown_path(&root)
                ),
                Some(format!(
                    "run `hyve {command}` there; to make {rel} a member again, put \"{rel}\" back in [workspace] members in {file}"
                )),
            );
        }
    }
    Fail::Failed(
        format!(
            "Cargo does not read the workspace at {}: {cargo_says}",
            init::shown_path(&root)
        ),
        Some(format!(
            "{}; `cargo metadata --no-deps` there shows all Cargo says",
            nothing(command)
        )),
    )
}

/// `dir` relative to `root`, `/`-separated.
fn relative(root: &Path, dir: &Path) -> String {
    match dir.strip_prefix(root) {
        Ok(rel) => rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/"),
        Err(_) => dir.display().to_string(),
    }
}

/// `hyve add [ui|api|lib] [<name>] [options]`.
pub(crate) fn add(args: &[String]) -> Result<(), Fail> {
    run_add(args, true)
}

/// `hyve new` or `hyve init` inside a monorepo, answered "an app in it":
/// the same as [`add`], under the header that command drew already.
pub(crate) fn add_after_init(args: &[String]) -> Result<(), Fail> {
    run_add(args, false)
}

fn run_add(args: &[String], intro: bool) -> Result<(), Fail> {
    // Under `hyve new` or `hyve init`, its header is drawn already.
    let mut rail = !intro && term::interactive();
    let result = add_steps(args, intro, &mut rail);
    if rail { close_rail(result) } else { result }
}

/// Once the rail is open on a terminal, a failure closes it in the words
/// of an error, `✗  error: why` and `└  help: what now`, rather than leaving
/// plain `error:` lines under it. The failed glyph and red tell it from a
/// warning (`▲`, yellow) that lets the command go on, and the words tell it
/// without colour. The exit code stays 1; [`Fail::Cancelled`] prints
/// nothing more.
fn close_rail(result: Result<(), Fail>) -> Result<(), Fail> {
    let Err(Fail::Failed(message, help)) = result else {
        return result;
    };
    let g = brand::glyphs();
    let ink = Ink::stderr();
    let room = (usize::from(console::Term::stderr().size().1).max(20) - 4).max(10);
    let error = format!("error: {message}");
    for (i, line) in wrap(&error, room).iter().enumerate() {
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
    let help = format!("help: {help}");
    for (i, line) in wrap(&help, room).iter().enumerate() {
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

fn add_steps(args: &[String], intro: bool, rail: &mut bool) -> Result<(), Fail> {
    let o = parse_add(args)?;
    let interactive = term::interactive();
    let asking = interactive && !o.yes;
    if !asking && (o.kind.is_none() || o.name.is_none()) {
        return Err(Fail::Usage(
            "`hyve add` needs a kind and a name: `hyve add ui|api|lib <name>`".into(),
            Some(match o.kind {
                Some(k) => format!("for example `hyve add {} {}`", k.word(), k.first_name()),
                None => "for example `hyve add ui admin`, `hyve add api billing` or `hyve add lib common`".into(),
            }),
        ));
    }
    if let (Some(name), Some(k)) = (&o.name, o.kind) {
        if !templates::valid_name(name) {
            return Err(Fail::Usage(
                format!("`{name}` cannot be a package name"),
                Some(format!(
                    "use {}: `hyve add {} {}`",
                    templates::NAME_RULE,
                    k.word(),
                    k.first_name()
                )),
            ));
        }
    }
    let m = Monorepo::find("add")?;
    // The tables `hyve add` edits are read before anything is asked, so
    // that nobody answers questions for an edit that cannot be made.
    let planned = match (o.kind, &o.name) {
        (Some(k), Some(n)) => format!("{}/{n}", k.folder()),
        (Some(k), None) => format!("{}/<name>", k.folder()),
        _ => "apps/<name>".into(),
    };
    let by_hand = |folder: &str| format!("add \"{folder}\" to [workspace] members by hand");
    let listed = manifest::members(&m.text)
        .map_err(|e| unreadable("add", &e, "[workspace] members", &by_hand(&planned)))?;
    let dependencies = manifest::dependency_names(&m.text).map_err(|e| {
        unreadable(
            "add",
            &e,
            "[workspace.dependencies]",
            "the members' dependencies are read from it",
        )
    })?;
    let package = manifest::keys(&m.text, "workspace.package").map_err(|e| {
        unreadable(
            "add",
            &e,
            "[workspace.package]",
            "the members inherit their version from it",
        )
    })?;
    let taken = Taken {
        root: m.root().to_path_buf(),
        packages: m
            .ws
            .members
            .iter()
            .map(|x| (x.name.clone(), m.folder(x)))
            .collect(),
        dependencies: dependencies.clone(),
    };
    let refused =
        |why: String| Fail::Failed(why, Some("nothing was written; choose another name".into()));
    if let (Some(k), Some(name)) = (o.kind, &o.name) {
        if let Some(why) = taken.problem(name, k) {
            return Err(refused(why));
        }
    }
    if let Some(k) = o.kind {
        dependency_table(&m.text, k)?;
    }
    let servers = m.servers();
    if let Some(api) = &o.api {
        if !servers.iter().any(|s| &s.name == api) {
            let names: Vec<&str> = servers.iter().map(|s| s.name.as_str()).collect();
            let help = match suggest(api, names.iter().copied()) {
                Some(s) => format!("did you mean `{s}`?"),
                None if names.is_empty() => {
                    "this workspace has no API server yet: `hyve add api <name>`".into()
                }
                None => format!("its API servers: {}", names.join(", ")),
            };
            return Err(Fail::Usage(
                format!("`{api}` is not an API server of this workspace"),
                Some(help),
            ));
        }
    }
    let declared = m.declared_ports();
    if let Some(port) = o.port {
        if let Some((_, who, key)) = declared.iter().find(|(p, _, _)| *p == port) {
            return Err(Fail::Failed(
                format!("port {port} is {who}'s {key}"),
                Some("nothing was written; leave `--port` out to take the next free one".into()),
            ));
        }
    }
    let declared: Vec<u16> = declared.iter().map(|(p, _, _)| *p).collect();
    let next_ui = || next_port(templates::FIRST_DEV_PORT, &declared, free);
    let next_api = || next_port(FIRST_ADDED_SERVER_PORT, &declared, free);

    if interactive && intro {
        theme::intro(&m.title("add"))?;
        *rail = true;
    }
    let g = brand::glyphs();
    let kind = match o.kind {
        Some(k) => k,
        None => {
            let items = [
                (
                    Kind::Ui,
                    "UI app",
                    format!("serge · apps/<name> · next page port {}", next_ui()),
                ),
                (
                    Kind::Api,
                    "API server",
                    format!(
                        "orbic · apps/<name> · next port {}, the workspace's database",
                        next_api()
                    ),
                ),
                (
                    Kind::Lib,
                    "Library",
                    "crates/<name> · code the apps share".to_owned(),
                ),
            ];
            let items: Vec<(Kind, &str, String)> = items
                .into_iter()
                .map(|(k, l, h)| (k, l, h.replace('·', g.dot)))
                .collect();
            let k = theme::select("What are you adding?", &items, None)?;
            dependency_table(&m.text, k)?;
            k
        }
    };
    let name = match o.name {
        Some(name) => name,
        None => {
            let default = taken.first_free(kind);
            let taken = taken.clone();
            theme::input(kind.name_question(), &default, None, move |answer| {
                taken.problem(answer, kind).map_or(Ok(()), Err)
            })?
        }
    };
    let platforms = match (kind, o.platforms) {
        (Kind::Ui, Some(p)) => p,
        (Kind::Ui, None) if asking => {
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
        (Kind::Ui, None) => Platforms::DEFAULT,
        _ => Platforms::default(),
    };
    let port = match kind {
        Kind::Ui => o.port.unwrap_or_else(next_ui),
        Kind::Api => o.port.unwrap_or_else(next_api),
        Kind::Lib => 0,
    };
    let api_server = match (kind, o.api) {
        (Kind::Ui, Some(api)) => Some(api),
        (Kind::Ui, None) if asking && servers.len() >= 2 => {
            let mut items: Vec<(Option<String>, &str, String)> = servers
                .iter()
                .map(|s| {
                    let at = s
                        .server_port
                        .map_or(String::new(), |p| format!(" {} :{p}", g.dot));
                    (
                        Some(s.name.clone()),
                        s.name.as_str(),
                        format!("{}{at}", m.folder(s)),
                    )
                })
                .collect();
            let proxy =
                api_proxy_port(m.root()).map_or(String::new(), |p| format!(" {} :{p}", g.dot));
            items.push((
                None,
                "The default",
                format!("hyve.toml [serge] api_proxy{proxy}"),
            ));
            // Enter keeps what `hyve dev` would do anyway.
            theme::select(
                &format!("Which API server does {name} call?"),
                &items,
                Some(None),
            )?
        }
        _ => None,
    };

    // The plan, all in memory: the files, the root's new text with the
    // folder listed, and without it for a pattern that takes it in.
    let folder = format!("{}/{name}", kind.folder());
    let dir = m.root().join(&folder);
    let dependencies: Vec<&str> = dependencies.iter().map(String::as_str).collect();
    let package: Vec<&str> = package.iter().map(String::as_str).collect();
    let files = templates::render_member(
        kind.template(),
        &name,
        &MemberOptions {
            project: &m.name,
            folder: &folder,
            workspace: WorkspaceHas {
                dependencies: &dependencies,
                package: &package,
            },
            platforms,
            dev_port: port,
            api_server: api_server.as_deref(),
            server_port: port,
        },
    );
    let dependency = (kind == Kind::Lib).then(|| templates::workspace_dependency(&name, &folder));
    let with_dependency = |text: String| {
        let Some(line) = &dependency else {
            return Ok(text);
        };
        let instead = format!(
            "add `{line}` to [workspace.dependencies] and \"{folder}\" to [workspace] members by hand"
        );
        manifest::add_dependency(&text, line)
            .map_err(|e| unreadable("add", &e, "[workspace.dependencies]", &instead))
    };
    let listing = with_dependency(
        manifest::add_member(&m.text, &folder)
            .map_err(|e| unreadable("add", &e, "[workspace] members", &by_hand(&folder)))?,
    )?;
    let unlisted = with_dependency(m.text.clone())?;
    let patterns: Vec<&str> = listed
        .iter()
        .map(String::as_str)
        .filter(|p| manifest::is_pattern(p))
        .collect();
    // orbic's tools need a hyve.toml at or above the root: they read the
    // database settings from it, and find the workspace by it.
    let settings = (kind == Kind::Api
        && !m.root().ancestors().any(|d| d.join("hyve.toml").is_file()))
    .then(|| m.root().join("hyve.toml"));
    // A server compiles in the `.sql` files of the `migrations/` beside the
    // root's hyve.toml (its build.rs). Cargo runs a build script again on
    // every build while the folder it watches is missing, rebuilding the
    // server each time, so the folder is made, with a `.gitkeep` for git.
    let migrations = (kind == Kind::Api
        && (settings.is_some() || m.root().join("hyve.toml").is_file())
        && !m.root().join("migrations").exists())
    .then(|| m.root().join("migrations"));

    // Nothing may have changed while the questions were open: the root,
    // and the folder's name.
    let again = format!("hyve add {} {name}", kind.word());
    m.unchanged("add", &again)?;
    if let Some(why) = taken.problem(&name, kind) {
        return Err(refused(why));
    }

    // The folder (and the settings a server needs), then the root, then
    // Cargo's word on both.
    let started = Instant::now();
    let made_parent = dir.parent().filter(|p| !p.exists()).map(Path::to_path_buf);
    templates::write(&dir, &files, false).map_err(|e| {
        Fail::Failed(
            format!("could not write {folder}: {e}"),
            Some("nothing was added".into()),
        )
    })?;
    let undo_folder = || {
        let _ = std::fs::remove_dir_all(&dir);
        if let Some(parent) = &made_parent {
            let _ = std::fs::remove_dir(parent);
        }
    };
    let wrote_settings = match &settings {
        Some(path) => match write_new(path, &orbic_settings(&m.name)) {
            Ok(()) => true,
            // Made since it was looked for: it is someone else's.
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => false,
            Err(e) => {
                undo_folder();
                return Err(Fail::Failed(
                    format!("could not write hyve.toml: {e}"),
                    Some("nothing was added".into()),
                ));
            }
        },
        None => false,
    };
    let undo_settings = || {
        if let (true, Some(path)) = (wrote_settings, &settings) {
            let _ = std::fs::remove_file(path);
        }
    };
    let made_migrations = match migrations.as_deref().map(make_migrations) {
        Some(Ok(made)) => made,
        Some(Err(e)) => {
            undo_folder();
            undo_settings();
            return Err(Fail::Failed(
                format!("could not make migrations/: {e}"),
                Some("nothing was added".into()),
            ));
        }
        None => false,
    };
    let undo_files = || {
        undo_folder();
        undo_settings();
        if let (true, Some(dir)) = (made_migrations, &migrations) {
            let _ = std::fs::remove_file(dir.join(".gitkeep"));
            let _ = std::fs::remove_dir(dir);
        }
    };
    let rejected = |why: String, help: String| {
        undo_files();
        Fail::Failed(
            format!("Cargo does not take {folder} as a member: {why}"),
            Some(help),
        )
    };
    // A pattern in members (`apps/*`) may take the folder in already; then
    // its line would be one more to keep, and `hyve remove` could not take
    // it out.
    let covered = if patterns.is_empty() {
        false
    } else {
        match cargo_members(&m.ws) {
            Ok(dirs) => dirs.contains(&dir),
            Err(why) => {
                return Err(rejected(
                    why,
                    "nothing was added; Cargo.toml is as it was".into(),
                ));
            }
        }
    };
    let text = if covered { unlisted } else { listing };
    if text != m.text {
        if let Err(fail) = m.unchanged("add", &again) {
            undo_files();
            return Err(fail);
        }
        if let Err(e) = write_root(&m.manifest, &text) {
            undo_files();
            return Err(Fail::Failed(
                format!("could not write Cargo.toml: {e}"),
                Some("nothing was added".into()),
            ));
        }
        match cargo_members(&m.ws) {
            Ok(listed) if listed.contains(&dir) => {}
            result => {
                let why = match result {
                    Err(why) => why,
                    Ok(_) => "it is not among the members Cargo lists (an `exclude`?)".into(),
                };
                let help = match m.put_back(&text) {
                    Ok(()) => "nothing was added; Cargo.toml is as it was".into(),
                    Err(why) => {
                        format!("{why}; take \"{folder}\" out of [workspace] members by hand")
                    }
                };
                return Err(rejected(why, help));
            }
        }
    }
    let calls = api_server.map(|api| {
        let port = servers
            .iter()
            .find(|s| s.name == api)
            .and_then(|s| s.server_port);
        (api, port)
    });
    let pattern = covered.then(|| {
        patterns
            .iter()
            .find(|p| folder.starts_with(&p[..p.find(['*', '?', '[']).unwrap_or(0)]))
            .map_or("a pattern".to_owned(), |p| format!("\"{p}\""))
    });
    let added = Added {
        kind,
        name,
        folder,
        files: files.len(),
        platforms,
        port,
        dependency,
        calls,
        pattern,
        settings: wrote_settings,
        migrations: made_migrations,
        took: started.elapsed(),
    };
    if interactive {
        added.on_rail();
    } else {
        added.plain();
    }
    Ok(())
}

/// The root `hyve.toml` written for a server added to a workspace that has
/// none: the database settings of the monorepo template's.
fn orbic_settings(project: &str) -> String {
    format!(
        "# {project}: what hyve's tools read. `hyve add` wrote this for the API servers.\n\n[orbic]\n# The database engine `sql!` queries are checked against.\ndialect = \"sqlite\"\n# Where the API servers keep their data under `cargo run`. `hyve dev` gives the\n# workspace one local database instead (HYPERISH_ORBIC_DATABASE_URL wins).\ndatabase_url = \"sqlite:{project}.sqlite?mode=rwc\"\n"
    )
}

/// Makes the root's `migrations/` with an empty `.gitkeep`, so git keeps
/// the folder. False when it was made since it was looked for: it is
/// someone else's.
fn make_migrations(dir: &Path) -> std::io::Result<bool> {
    match std::fs::create_dir(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Ok(false),
        Err(e) => return Err(e),
    }
    write_new(&dir.join(".gitkeep"), "").inspect_err(|_| {
        let _ = std::fs::remove_dir(dir);
    })?;
    Ok(true)
}

/// Writes a file that must not be there yet.
fn write_new(path: &Path, text: &str) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    std::io::Write::write_all(&mut file, text.as_bytes())
}

/// Writes the root `Cargo.toml` in one step: a temporary file beside it,
/// moved over it, with its permissions.
fn write_root(path: &Path, text: &str) -> std::io::Result<()> {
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

/// The member folders Cargo lists for the root as it is now (`cargo
/// metadata --no-deps`), or why it does not take the root.
fn cargo_members(ws: &Workspace) -> Result<Vec<PathBuf>, String> {
    let out = ws
        .cargo("metadata")
        .args(["--no-deps", "--format-version", "1"])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("could not run cargo: {e}"))?;
    if !out.status.success() {
        return Err(cargo_error(&String::from_utf8_lossy(&out.stderr)));
    }
    let meta = from_json::<Value>(&String::from_utf8_lossy(&out.stdout))
        .map_err(|e| format!("unexpected `cargo metadata` output: {e}"))?;
    let mut dirs = Vec::new();
    if let Some(Value::List(packages)) = meta.get("packages") {
        for p in packages {
            if let Some(Value::String(manifest)) = p.get("manifest_path") {
                if let Some(dir) = Path::new(manifest).parent() {
                    dirs.push(dir.to_path_buf());
                }
            }
        }
    }
    Ok(dirs)
}

/// What `hyve add` added.
struct Added {
    kind: Kind,
    name: String,
    folder: String,
    files: usize,
    platforms: Platforms,
    port: u16,
    /// A library's `[workspace.dependencies]` line.
    dependency: Option<String>,
    /// A UI app's `api-server`, and that server's port.
    calls: Option<(String, Option<u16>)>,
    /// The pattern in `[workspace] members` that takes the folder in, when
    /// one does and no line was added: `"apps/*"`.
    pattern: Option<String>,
    /// Whether the root `hyve.toml` was written for the server.
    settings: bool,
    /// Whether the root's `migrations/` was made for the server.
    migrations: bool,
    took: Duration,
}

impl Added {
    /// "UI app for web, desktop", "API server", "library".
    fn what(&self) -> String {
        match self.kind {
            Kind::Ui => format!("UI app for {}", self.platforms.names().join(", ")),
            Kind::Api => "API server".into(),
            Kind::Lib => "library".into(),
        }
    }

    /// Where `hyve dev` serves it, when it runs here.
    fn url(&self) -> Option<String> {
        match self.kind {
            Kind::Ui if self.platforms.web => Some(format!("http://127.0.0.1:{}/", self.port)),
            Kind::Api => Some(format!("http://127.0.0.1:{}/v1", self.port)),
            _ => None,
        }
    }

    fn on_rail(&self) {
        let g = brand::glyphs();
        let ink = Ink::stdout();
        let files = count(self.files, "file", "files");
        head(
            ink,
            "Added",
            &self.name,
            &self.what(),
            &format!(
                "{files} in {} {} {}",
                self.folder,
                g.dot,
                init::duration(self.took)
            ),
        );
        println!("{}", ink.dim(g.rail));
        let mut rows = vec![match &self.pattern {
            Some(pattern) => Row::new("members", format!("{pattern} takes it in"), Look::Plain),
            None => Row::new("members", format!("+ \"{}\"", self.folder), Look::Added),
        }];
        if self.settings {
            rows.push(
                Row::new("hyve.toml", "+ [orbic] dialect = \"sqlite\"", Look::Added)
                    .note("the workspace's database, for its servers"),
            );
        }
        if self.migrations {
            rows.push(
                Row::new("migrations", "+ migrations/", Look::Added)
                    .note("its .sql files are compiled into the servers"),
            );
        }
        let mut runs = true;
        match (self.kind, self.url()) {
            (Kind::Lib, _) => {
                runs = false;
                rows.push(Row::new(
                    "dependencies",
                    format!("+ {}", self.dependency.as_deref().unwrap_or_default()),
                    Look::Added,
                ));
                rows.push(
                    Row::new(
                        "use it",
                        format!("{}.workspace = true", self.name),
                        Look::Command,
                    )
                    .note("under [dependencies] in an app's Cargo.toml"),
                );
            }
            (Kind::Api, Some(url)) => {
                rows.push(Row::new("dev", url, Look::Command).note(&format!(
                    "{} {} next time hyve dev starts",
                    templates::addr_env(&self.name),
                    g.dot
                )));
                rows.push(
                    Row::new("test", "hyve test", Look::Command).note("runs its health check"),
                );
            }
            (Kind::Ui, Some(url)) => {
                let note = if self.platforms.desktop {
                    "and its window, next time hyve dev starts"
                } else {
                    "next time hyve dev starts"
                };
                rows.push(Row::new("dev", url, Look::Command).note(note));
            }
            (Kind::Ui, None) if self.platforms.desktop => {
                rows.push(
                    Row::new("dev", "a native window", Look::Plain)
                        .note("next time hyve dev starts"),
                );
            }
            _ => {
                runs = false;
                rows.push(
                    Row::new("build", init::phone_build(self.platforms), Look::Command)
                        .note("a phone app is built, not run"),
                );
            }
        }
        if let Some((api, port)) = &self.calls {
            let at = port.map_or(String::new(), |p| format!(" at http://127.0.0.1:{p}/v1"));
            rows.push(
                Row::new("api", api.clone(), Look::Plain)
                    .note(&format!("its /v1 goes to {api}{at}")),
            );
        }
        rows_on_rail(ink, &rows);
        closing(ink, runs.then_some(RUNNING));
    }

    fn plain(&self) {
        let s = term::symbols();
        println!();
        println!(
            "{} Added {} {} {}",
            good(s.done),
            bold(&self.name),
            dim(s.dot),
            self.what()
        );
        let mut detail = match &self.pattern {
            Some(pattern) => format!(
                "{} in {}; {pattern} in [workspace] members takes it in",
                count(self.files, "file", "files"),
                self.folder
            ),
            None => format!(
                "{} in {}; \"{}\" is in [workspace] members",
                count(self.files, "file", "files"),
                self.folder,
                self.folder
            ),
        };
        if let Some(line) = &self.dependency {
            detail.push_str(&format!(" and `{line}` in [workspace.dependencies]"));
        }
        if self.settings {
            detail.push_str("; hyve.toml written with [orbic] dialect = \"sqlite\"");
        }
        if self.migrations {
            detail.push_str("; migrations/ made for the database's .sql files");
        }
        println!("  {}", dim(detail));
        println!();
        println!("{}", bold("Next:"));
        let (command, why) = match (self.kind, self.url()) {
            (Kind::Lib, _) => (
                format!("{}.workspace = true", self.name),
                "under [dependencies] in an app's Cargo.toml uses it".to_owned(),
            ),
            (Kind::Api, Some(url)) => (
                "hyve dev".to_owned(),
                format!(
                    "starts it too, at {url} ({})",
                    templates::addr_env(&self.name)
                ),
            ),
            (Kind::Ui, Some(url)) => ("hyve dev".to_owned(), format!("starts it too, at {url}")),
            (Kind::Ui, None) if self.platforms.desktop => {
                ("hyve dev".to_owned(), "opens its window too".to_owned())
            }
            _ => (init::phone_build(self.platforms), "builds it".to_owned()),
        };
        println!("  {}   {}", accent(command), dim(why));
    }
}

/// How a row's value is drawn.
#[derive(Clone, Copy)]
enum Look {
    Added,
    Removed,
    Command,
    Warning,
    Plain,
}

/// A row under a result on the rail: a dim label, a value, a dim note.
struct Row {
    label: &'static str,
    value: String,
    look: Look,
    note: String,
}

impl Row {
    fn new(label: &'static str, value: impl Into<String>, look: Look) -> Row {
        Row {
            label,
            value: value.into(),
            look,
            note: String::new(),
        }
    }

    fn note(mut self, note: &str) -> Row {
        note.clone_into(&mut self.note);
        self
    }
}

/// What a result closes with when `hyve dev` may be running already.
const RUNNING: &str = "hyve dev already running? press r there to pick it up";

/// `└  text`, dim, wrapped to the window; `└` alone without text.
fn closing(ink: Ink, text: Option<&str>) {
    let g = brand::glyphs();
    let Some(text) = text else {
        println!("{}", ink.dim(g.rail_end));
        return;
    };
    let room = out_width().saturating_sub(3).max(10);
    for (i, line) in wrap(text, room).iter().enumerate() {
        let lead = if i == 0 { g.rail_end } else { " " };
        println!("{}", ink.dim(&format!("{lead}  {line}")));
    }
}

/// The width a result may use: one less than standard output's.
fn out_width() -> usize {
    usize::from(console::Term::stdout().size().1).max(20) - 1
}

/// `◆  Added admin · UI app for web · 3 files in apps/admin · 2 ms`; the
/// summary goes on a line of its own when the window is too narrow.
fn head(ink: Ink, verb: &str, name: &str, what: &str, summary: &str) {
    let g = brand::glyphs();
    let plain = format!(
        "{}  {verb} {name} {} {what} {} {summary}",
        g.active, g.dot, g.dot
    );
    let lead = format!(
        "{}  {verb} {} {} {what}",
        ink.green(g.active),
        ink.bold(name),
        ink.dim(g.dot)
    );
    if display_width(&plain) <= out_width() {
        println!("{lead} {}", ink.dim(&format!("{} {summary}", g.dot)));
    } else {
        println!("{lead}");
        println!("{}  {}", ink.dim(g.rail), ink.dim(summary));
    }
}

/// The rows, their labels and values lined up; a note that does not fit is
/// left out.
fn rows_on_rail(ink: Ink, rows: &[Row]) {
    let g = brand::glyphs();
    let width = out_width();
    let labels = rows.iter().map(|r| r.label.len()).max().unwrap_or(0);
    let values = rows
        .iter()
        .filter(|r| !r.note.is_empty())
        .map(|r| display_width(&r.value))
        .max()
        .unwrap_or(0);
    for r in rows {
        let pad = " ".repeat(labels - r.label.len());
        let paint = |text: &str| match r.look {
            Look::Added => ink.green(text),
            Look::Removed => ink.red(text),
            Look::Command => ink.cyan(text),
            Look::Warning => ink.yellow(text),
            Look::Plain => text.to_owned(),
        };
        // A warning's sign, and the room after the label and it: a value
        // longer than that goes on under itself, along the rail.
        let sign = match r.look {
            Look::Warning => format!("{} ", g.problem),
            _ => String::new(),
        };
        let lead = 3 + labels + 2 + display_width(&sign);
        let lines = term::wrap(&r.value, width.saturating_sub(lead + 1));
        if lines.len() > 1 {
            for (i, line) in lines.iter().enumerate() {
                let head = if i == 0 {
                    format!("{}{pad}  {}", ink.dim(r.label), paint(&sign))
                } else {
                    " ".repeat(lead - 3)
                };
                println!("{}  {head}{}", ink.dim(g.rail), paint(line));
            }
            continue;
        }
        let value = paint(&format!("{sign}{}", r.value));
        let used = 3 + labels + 2 + values + 3 + display_width(&r.note);
        if r.note.is_empty() || used > width {
            println!("{}  {}{pad}  {value}", ink.dim(g.rail), ink.dim(r.label));
        } else {
            let fill = " ".repeat(values - display_width(&r.value));
            println!(
                "{}  {}{pad}  {value}{fill}   {}",
                ink.dim(g.rail),
                ink.dim(r.label),
                ink.dim(&r.note)
            );
        }
    }
}

const REMOVE_OPTIONS: [&str; 4] = ["--yes", "-y", "--force", "--keep-files"];

#[derive(Default)]
struct RemoveOptions {
    targets: Vec<String>,
    yes: bool,
    force: bool,
    keep_files: bool,
}

fn parse_remove(args: &[String]) -> Result<RemoveOptions, Fail> {
    let mut o = RemoveOptions::default();
    for arg in args {
        match arg.as_str() {
            "--yes" | "-y" => o.yes = true,
            "--force" => o.force = true,
            "--keep-files" => o.keep_files = true,
            a if !a.starts_with('-') => {
                if !o.targets.iter().any(|t| t == a) {
                    o.targets.push(a.to_owned());
                }
            }
            _ => return Err(unknown_option("remove", arg, &REMOVE_OPTIONS)),
        }
    }
    Ok(o)
}

/// Whether git has everything in a folder.
#[derive(Debug, PartialEq, Eq)]
enum Saved {
    /// Every file there is committed.
    Committed,
    /// What git does not have: `src/new.rs (new)`, relative to the folder.
    Unsaved(Vec<String>),
    /// Not in a git repository (or no git): nothing to get it back from.
    NoGit,
}

/// What git has of `dir`: `git status` on it, ignored files included
/// (a build's `target/` and desktop litter aside), since deleting the
/// folder deletes them.
fn saved(dir: &Path) -> Saved {
    // A repository of its own inside: the outer one does not have its
    // history, and deleting the folder deletes it.
    if dir.join(".git").exists() {
        return Saved::Unsaved(vec![".git (a repository of its own)".into()]);
    }
    let git = |args: &[&str]| {
        Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
    };
    // `-z`: paths as they are, never quoted or escaped (`é` is not
    // `\303\251`), so that they read right and the prefix comes off.
    let Some(status) = git(&[
        "status",
        "--porcelain",
        "-z",
        "--untracked-files=all",
        "--ignored=matching",
        "--",
        ".",
    ]) else {
        return Saved::NoGit;
    };
    let prefix = git(&["rev-parse", "--show-prefix"]).unwrap_or_default();
    let unsaved = unsaved(&status, prefix.trim_end_matches(['\r', '\n']));
    if unsaved.is_empty() {
        Saved::Committed
    } else {
        Saved::Unsaved(unsaved)
    }
}

/// What `git status --porcelain -z` lists, as `src/new.rs (new)`: relative
/// to the folder, whose path from the repository's top is `prefix`.
fn unsaved(status: &str, prefix: &str) -> Vec<String> {
    let mut unsaved = Vec::new();
    let mut entries = status.split('\0');
    while let Some(entry) = entries.next() {
        let (Some(code), Some(path)) = (entry.get(..2), entry.get(3..)) else {
            continue;
        };
        // A rename or a copy: the path it came from follows.
        if code.contains(['R', 'C']) {
            entries.next();
        }
        let path = path.strip_prefix(prefix).unwrap_or(path);
        let what = match code {
            "??" => "new",
            "!!" => "ignored",
            c if c.contains('D') => "deleted",
            _ => "modified",
        };
        // Build output and what the desktop leaves behind are not work.
        let junk =
            |part: &str| matches!(part, "target" | ".DS_Store" | "Thumbs.db" | "desktop.ini");
        if what == "ignored" && path.trim_end_matches('/').split('/').any(junk) {
            continue;
        }
        unsaved.push(format!("{} ({what})", path.trim_end_matches('/')));
    }
    unsaved
}

/// How many files are in `dir`, all the way down.
fn files_in(dir: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => files_in(&e.path()),
            _ => 1,
        })
        .sum()
}

/// "src/lib.rs (modified), src/new.rs (new) and 3 more".
fn some_of(items: &[String]) -> String {
    const SHOWN: usize = 3;
    if items.len() <= SHOWN + 1 {
        return items.join(", ");
    }
    format!(
        "{} and {} more",
        items[..SHOWN].join(", "),
        items.len() - SHOWN
    )
}

/// The key of `folder`'s line in `[workspace.dependencies]`, for help that
/// says to take it out by hand (left there, Cargo warns that it is unused);
/// `None` when there is none, or it is not on a line of its own.
fn dependency_key(text: &str, folder: &str) -> Option<String> {
    manifest::remove_path_dependency(text, folder)
        .ok()
        .and_then(|(_, key)| key)
}

/// `hyve remove [<name|path>...] [options]`.
pub(crate) fn remove(args: &[String]) -> Result<(), Fail> {
    let mut rail = false;
    let result = remove_steps(args, &mut rail);
    if rail { close_rail(result) } else { result }
}

fn remove_steps(args: &[String], rail: &mut bool) -> Result<(), Fail> {
    let o = parse_remove(args)?;
    theme::cancelled_says("Cancelled; nothing was removed");
    let interactive = term::interactive();
    let asking = interactive && !o.yes;
    let m = Monorepo::find("remove")?;
    let listed = manifest::members(&m.text).map_err(|e| {
        unreadable(
            "remove",
            &e,
            "[workspace] members",
            "take the member's line out of [workspace] members by hand, then delete its folder",
        )
    })?;
    let mut names: Vec<&str> = m.ws.members.iter().map(|x| x.name.as_str()).collect();
    names.sort_unstable();
    if o.targets.is_empty() && !asking {
        return Err(Fail::Usage(
            "`hyve remove` needs the members to remove: `hyve remove <name|path>...`".into(),
            Some(format!("its members: {}", names.join(", "))),
        ));
    }
    let cwd = std::env::current_dir()
        .map_err(|e| Fail::Failed(format!("no working directory: {e}"), None))?;
    let mut targets: Vec<&Member> = Vec::new();
    for arg in &o.targets {
        let found = resolve(&m, &cwd, arg).ok_or_else(|| {
            Fail::Usage(
                format!("`{arg}` is not a member of this workspace"),
                Some(match suggest(arg, names.iter().copied()) {
                    Some(s) => format!("did you mean `{s}`?"),
                    None => format!("its members: {}", names.join(", ")),
                }),
            )
        })?;
        if !targets.iter().any(|t| t.name == found.name) {
            targets.push(found);
        }
    }
    if interactive {
        theme::intro(&m.title("remove"))?;
        *rail = true;
    }
    if targets.is_empty() {
        targets.push(pick(&m)?);
    }
    let folders: Vec<String> = targets.iter().map(|t| m.folder(t)).collect();
    let target_names: Vec<&str> = targets.iter().map(|t| t.name.as_str()).collect();
    let is_target = |x: &Member| targets.iter().any(|t| t.name == x.name);

    // 1. What can be taken off the list: not the last member, not a folder
    //    that holds another member.
    if targets.len() >= m.ws.members.len() {
        return Err(Fail::Failed(
            "a workspace needs one member; `hyve remove` keeps the last".into(),
            Some("nothing was removed; to drop the whole workspace, delete its folder".into()),
        ));
    }
    for (t, folder) in targets.iter().zip(&folders) {
        if !t.dir.starts_with(m.root()) || t.dir == m.root() {
            return Err(Fail::Failed(
                format!(
                    "{} is not in a folder of its own inside the workspace",
                    t.name
                ),
                Some("nothing was removed".into()),
            ));
        }
        if let Some(inner) =
            m.ws.members
                .iter()
                .find(|x| !is_target(x) && x.dir.starts_with(&t.dir))
        {
            return Err(Fail::Failed(
                format!("{folder} holds the member {} too", inner.name),
                Some(format!(
                    "nothing was removed; remove them together: `hyve remove {} {}`",
                    inner.name, t.name
                )),
            ));
        }
    }

    // 2. What depends on them. `--force` does not change this: what is left
    //    would not build.
    let blocked: Vec<(&Member, Vec<&Member>)> = targets
        .iter()
        .map(|t| {
            let users: Vec<&Member> = m
                .users_of(t)
                .into_iter()
                .filter(|u| !is_target(u))
                .collect();
            (*t, users)
        })
        .filter(|(_, users)| !users.is_empty())
        .collect();
    if let Some((first, users)) = blocked.first() {
        let user_names: Vec<&str> = users.iter().map(|u| u.name.as_str()).collect();
        let manifests: Vec<String> = users
            .iter()
            .map(|u| format!("{}/Cargo.toml", m.folder(u)))
            .collect();
        let mut message = format!(
            "{} is used by {} (path dependencies in {})",
            first.name,
            and_list(&user_names),
            manifests.join(", ")
        );
        for (t, users) in &blocked[1..] {
            let user_names: Vec<&str> = users.iter().map(|u| u.name.as_str()).collect();
            message.push_str(&format!(
                "; {} is used by {}",
                t.name,
                and_list(&user_names)
            ));
        }
        // Everything that would have to go with them.
        let mut set: Vec<&Member> = targets.clone();
        loop {
            let more: Vec<&Member> =
                m.ws.members
                    .iter()
                    .filter(|x| !set.iter().any(|s| s.name == x.name))
                    .filter(|x| {
                        set.iter()
                            .any(|s| x.path_deps.iter().any(|d| d.starts_with(&s.dir)))
                    })
                    .collect();
            if more.is_empty() {
                break;
            }
            set.extend(more);
        }
        let help = if set.len() < m.ws.members.len() {
            let mut order: Vec<&str> = set[targets.len()..]
                .iter()
                .map(|x| x.name.as_str())
                .collect();
            order.extend(&target_names);
            format!(
                "remove those lines first, or remove them together: `hyve remove {}`",
                order.join(" ")
            )
        } else {
            "remove those lines first".into()
        };
        return Err(Fail::Failed(message, Some(help)));
    }
    // Then one that is a member through a pattern only. hyve edits listed
    // paths, so the help says what to do by hand; with nothing else using
    // it, its folder and its dependency line can go.
    for folder in &folders {
        if !listed.iter().any(|l| manifest::same_path(l, folder)) {
            let by_hand = match dependency_key(&m.text, folder) {
                Some(key) => format!(
                    "by hand, take `{key}` out of [workspace.dependencies], then delete the folder (and the pattern, if it then matches nothing) or put it in [workspace] exclude"
                ),
                None => "delete the folder by hand (and the pattern, if it then matches nothing), or put it in [workspace] exclude".into(),
            };
            return Err(Fail::Failed(
                format!(
                    "{folder} is a member through a pattern in [workspace] members, not a line of its own"
                ),
                Some(format!(
                    "nothing was removed; hyve edits listed paths only: {by_hand}"
                )),
            ));
        }
    }

    // 3. The root's new text, made now: an edit hyve cannot make stops it
    //    before anything is asked. A kept folder goes in `exclude`, so that
    //    Cargo leaves it alone (and a pattern in members does not take it
    //    back in).
    let edit = |e: Unreadable| {
        unreadable(
            "remove",
            &e,
            "[workspace]",
            "take the member's line out of [workspace] members by hand, then delete its folder",
        )
    };
    for folder in &folders {
        // On the text as read, so that the line it names is the file's.
        let unedited = manifest::unedited_dependency(&m.text, folder).map_err(|e| {
            unreadable(
                "remove",
                &e,
                "[workspace.dependencies]",
                "take the member's line out of [workspace] members and its dependency out of [workspace.dependencies] by hand, then delete its folder",
            )
        })?;
        if let Some(e) = unedited {
            return Err(Fail::Failed(
                format!(
                    "hyve remove takes {folder} out of [workspace.dependencies] too, and Cargo.toml writes it in a way hyve does not edit ({})",
                    e.place()
                ),
                Some(format!(
                    "nothing was removed; delete the entry at line {} and \"{folder}\" in [workspace] members by hand, then the folder",
                    e.line
                )),
            ));
        }
    }
    // A folder deleted for good leaves `exclude` too, where an earlier
    // `--keep-files` put it; not while a pattern in members is there, which
    // would take the folder back in until it is gone.
    let pattern = listed.iter().any(|l| manifest::is_pattern(l));
    let mut text = m.text.clone();
    let mut dropped = Vec::new();
    let mut unexcluded = Vec::new();
    for folder in &folders {
        text = manifest::remove_member(&text, folder).map_err(edit)?.0;
        let (next, key) = manifest::remove_path_dependency(&text, folder).map_err(edit)?;
        text = next;
        dropped.extend(key);
        if o.keep_files {
            text = manifest::add_exclude(&text, folder).map_err(edit)?;
        } else if !pattern {
            let (next, was) = manifest::remove_exclude(&text, folder).map_err(edit)?;
            text = next;
            if was {
                unexcluded.push(folder.clone());
            }
        }
    }

    // 4. Work git does not have. Without a terminal, `--force` says to
    //    delete it anyway; on one, the name is typed.
    let files: usize = targets.iter().map(|t| files_in(&t.dir)).sum();
    let states: Vec<Saved> = if o.keep_files {
        Vec::new()
    } else {
        targets.iter().map(|t| saved(&t.dir)).collect()
    };
    let mut unsaved: Vec<String> = Vec::new();
    for (state, folder) in states.iter().zip(&folders) {
        match state {
            Saved::Committed => {}
            Saved::Unsaved(list) => unsaved.push(format!(
                "{folder} has work git does not have: {}",
                some_of(list)
            )),
            Saved::NoGit => unsaved.push(format!(
                "{folder} is not in git, so deleting it cannot be undone"
            )),
        }
    }
    let all = folders.join(" ");
    let mut asked = false;
    if !unsaved.is_empty() && !o.force {
        if !asking {
            let mut message = unsaved[0].clone();
            for more in &unsaved[1..] {
                message.push_str(&format!("; {more}"));
            }
            return Err(Fail::Failed(
                message,
                Some(format!(
                    "nothing was removed; commit it first, or `hyve remove {} --yes --force` deletes it anyway (`--keep-files` keeps the folder)",
                    target_names.join(" ")
                )),
            ));
        }
        for line in &unsaved {
            theme::warn(line);
        }
        let (word, it) = match target_names.as_slice() {
            [one] => (*one, "it"),
            _ => ("delete", "them"),
        };
        theme::typed(&format!("Type {word} to delete {it} anyway"), word)?;
        asked = true;
    }

    // 5. Yes, asked or said.
    if !asked {
        if asking {
            let them = if targets.len() == 1 { "it" } else { "them" };
            let state = if unsaved.is_empty() {
                "all committed".to_owned()
            } else {
                "git does not have all of them".to_owned()
            };
            let aside = if o.keep_files {
                format!(
                    "moves {them} from members to exclude; {} stays",
                    folders.join(", ")
                )
            } else {
                format!(
                    "deletes {} ({}, {state}) and drops {them} from members",
                    folders.join(", "),
                    count(files, "file", "files")
                )
            };
            let yes = theme::confirm_aside(
                &format!("Remove {}?", and_list(&target_names)),
                Some(&aside),
                false,
                None,
            )?;
            if !yes {
                theme::outro(&Ink::stderr().dim("Nothing was removed"))?;
                return Err(Fail::Cancelled);
            }
            asked = true;
        } else if !o.yes {
            return Err(Fail::Usage(
                format!("`hyve remove` deletes {all} and asks first"),
                Some(format!(
                    "outside a terminal, say yes: `hyve remove {} --yes`",
                    target_names.join(" ")
                )),
            ));
        }
    }

    // 6. What the answers were given on still holds: what git has of each
    //    folder, and, last before the write, the root as it was read.
    let again = format!(
        "hyve remove {}{}",
        target_names.join(" "),
        if o.keep_files { " --keep-files" } else { "" }
    );
    if asked {
        for ((t, folder), before) in targets.iter().zip(&folders).zip(&states) {
            let now = saved(&t.dir);
            if now != *before {
                let what = match &now {
                    Saved::Unsaved(list) => format!(": git does not have {}", some_of(list)),
                    Saved::Committed | Saved::NoGit => String::new(),
                };
                return Err(Fail::Failed(
                    format!("{folder} changed while hyve was asking{what}"),
                    Some(format!("nothing was removed; run `{again}` again")),
                ));
            }
        }
    }
    m.unchanged("remove", &again)?;

    // 7. The root, Cargo's word on it, then the folders.
    let started = Instant::now();
    write_root(&m.manifest, &text).map_err(|e| {
        Fail::Failed(
            format!("could not write Cargo.toml: {e}"),
            Some("nothing was removed".into()),
        )
    })?;
    match cargo_members(&m.ws) {
        Ok(left) if !targets.iter().any(|t| left.contains(&t.dir)) => {}
        result => {
            let all_folders: Vec<&str> = folders.iter().map(String::as_str).collect();
            // The folders Cargo still takes in.
            let still: Vec<&str> = match &result {
                Ok(left) => targets
                    .iter()
                    .zip(&all_folders)
                    .filter(|(t, _)| left.contains(&t.dir))
                    .map(|(_, f)| *f)
                    .collect(),
                Err(_) => Vec::new(),
            };
            let one = still.len() == 1;
            let why = match result {
                Err(why) => format!(
                    "Cargo does not take the workspace without {}: {why}",
                    and_list(&all_folders)
                ),
                Ok(_) if pattern => format!(
                    "{} would still be {} through a pattern in [workspace] members",
                    and_list(&still),
                    if one { "a member" } else { "members" }
                ),
                Ok(_) => format!(
                    "Cargo still lists {} without {} (another member's path dependency?)",
                    and_list(&still),
                    if one { "its line" } else { "their lines" }
                ),
            };
            let help = match m.put_back(&text) {
                // Its line went, and the pattern takes the folder in while
                // it is there; deleted, it is gone from both.
                Ok(()) if pattern && !still.is_empty() => {
                    let lines: Vec<String> = still.iter().map(|f| format!("\"{f}\"")).collect();
                    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
                    let (folder, it) = if one {
                        ("the folder", "it")
                    } else {
                        ("the folders", "them")
                    };
                    let keys: Vec<String> = still
                        .iter()
                        .filter_map(|f| dependency_key(&m.text, f))
                        .map(|key| format!("`{key}`"))
                        .collect();
                    let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
                    let dependencies = if keys.is_empty() {
                        String::new()
                    } else {
                        format!(", {} out of [workspace.dependencies],", and_list(&keys))
                    };
                    let keep = if o.keep_files {
                        String::new()
                    } else {
                        format!(", or `--keep-files` puts {it} in [workspace] exclude")
                    };
                    format!(
                        "nothing was removed; Cargo.toml is as it was; by hand, take {} out of [workspace] members{dependencies} and delete {folder} (and a pattern left matching nothing){keep}",
                        and_list(&lines)
                    )
                }
                Ok(()) => "nothing was removed; Cargo.toml is as it was".into(),
                Err(why) => format!(
                    "{why}; no folder was deleted: put {} back in [workspace] members by hand",
                    and_list(&all_folders)
                ),
            };
            return Err(Fail::Failed(why, Some(help)));
        }
    }
    // Counted again, so that the result says what is deleted now.
    let files: usize = targets.iter().map(|t| files_in(&t.dir)).sum();
    let mut failed: Vec<(&str, std::io::Error)> = Vec::new();
    if !o.keep_files {
        // Every folder is tried, so that what is left is only what failed.
        for (t, folder) in targets.iter().zip(&folders) {
            match std::fs::remove_dir_all(&t.dir) {
                // A folder inside another target went with it.
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    failed.push((folder.as_str(), e));
                }
                _ => {}
            }
        }
    }

    // 8. What still points at them: warnings, nothing more.
    let mut warnings = Vec::new();
    for x in m.ws.members.iter().filter(|x| !is_target(x)) {
        if let Some(api) = &x.api_server {
            if target_names.contains(&api.as_str()) {
                warnings.push(format!(
                    "{} calls {api} (api-server in {}/Cargo.toml); hyve dev gives it the root api_proxy now",
                    x.name,
                    m.folder(x)
                ));
            }
        }
    }
    if let Some(port) = api_proxy_port(m.root()) {
        for t in &targets {
            if t.server_port == Some(port) {
                warnings.push(format!(
                    "hyve.toml [serge] api_proxy is {}'s port {port}; point it at a server that stays",
                    t.name
                ));
            }
        }
    }
    if !failed.is_empty() {
        for w in &warnings {
            if interactive {
                theme::warn(w);
            } else {
                warning(w);
            }
        }
        let left: Vec<&str> = failed.iter().map(|(f, _)| *f).collect();
        let why: Vec<String> = match failed.as_slice() {
            [(_, e)] => vec![e.to_string()],
            _ => failed.iter().map(|(f, e)| format!("{f}: {e}")).collect(),
        };
        let (are, it) = if left.len() == 1 {
            ("is", "it")
        } else {
            ("are", "them")
        };
        return Err(Fail::Failed(
            format!(
                "{} {are} out of [workspace] members, but deleting {it} failed: {}",
                and_list(&left),
                why.join("; ")
            ),
            Some(format!("delete {it} by hand: {}", left.join(" "))),
        ));
    }
    let migrations =
        targets.iter().any(|t| t.server.is_some()) && m.root().join("migrations").is_dir();
    let removed = Removed {
        names: target_names.iter().map(|n| (*n).to_owned()).collect(),
        folders,
        files,
        dropped,
        unexcluded,
        keep_files: o.keep_files,
        left: m.ws.members.len() - targets.len(),
        took: started.elapsed(),
        warnings,
        migrations,
    };
    if interactive {
        removed.on_rail();
    } else {
        removed.plain();
    }
    Ok(())
}

/// `warning: text` on standard error, without a terminal.
fn warning(text: &str) {
    eprintln!(
        "{} {text}",
        console::style("warning:").yellow().bold().for_stderr()
    );
}

/// The member `arg` names: a package name, or its folder (from here, or
/// from the root).
fn resolve<'a>(m: &'a Monorepo, cwd: &Path, arg: &str) -> Option<&'a Member> {
    if let Some(x) = m.ws.members.iter().find(|x| x.name == arg) {
        return Some(x);
    }
    let canonical = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    [cwd, m.root()].iter().find_map(|base| {
        let wanted = canonical(&base.join(arg));
        m.ws.members.iter().find(|x| canonical(&x.dir) == wanted)
    })
}

/// Asks which member goes.
fn pick(m: &Monorepo) -> Result<&Member, Fail> {
    let g = brand::glyphs();
    let mut members: Vec<&Member> = m.ws.members.iter().collect();
    members.sort_by_key(|x| m.folder(x));
    let items: Vec<(usize, &str, String)> = members
        .iter()
        .enumerate()
        .map(|(i, x)| {
            let users: Vec<&str> = m.users_of(x).iter().map(|u| u.name.as_str()).collect();
            let used = if users.is_empty() {
                "nothing depends on it".to_owned()
            } else {
                format!("used by {}", and_list(&users))
            };
            (
                i,
                x.name.as_str(),
                format!(
                    "{} {} {} {} {used}",
                    m.folder(x),
                    g.dot,
                    what_member(x),
                    g.dot
                ),
            )
        })
        .collect();
    let i = theme::select("What are you removing?", &items, None)?;
    Ok(members[i])
}

/// The port of the root `hyve.toml`'s `[serge] api_proxy`, when it has one.
fn api_proxy_port(root: &Path) -> Option<u16> {
    let text = std::fs::read_to_string(root.join("hyve.toml")).ok()?;
    let table = hyve_parser::parse_toml(&text).ok()?;
    let serge = match table.get("serge")?.value {
        hyve_parser::TomlValue::Table(ref t) => t.clone(),
        _ => return None,
    };
    let hyve_parser::TomlValue::String(url) = &serge.get("api_proxy")?.value else {
        return None;
    };
    let host = url.split("://").nth(1)?.split('/').next()?;
    host.rsplit_once(':')?.1.parse().ok()
}

/// `− "apps/web", − "apps/api"`: the folders, quoted, each after `sign`.
fn signed(folders: &[String], sign: &str) -> String {
    folders
        .iter()
        .map(|f| format!("{sign} \"{f}\""))
        .collect::<Vec<_>>()
        .join(", ")
}

/// What `hyve remove` removed.
struct Removed {
    names: Vec<String>,
    folders: Vec<String>,
    files: usize,
    /// Keys taken out of `[workspace.dependencies]`.
    dropped: Vec<String>,
    /// Folders taken out of `[workspace] exclude`, where an earlier
    /// `--keep-files` put them.
    unexcluded: Vec<String>,
    keep_files: bool,
    left: usize,
    took: Duration,
    warnings: Vec<String>,
    /// A server went and the workspace keeps its migrations.
    migrations: bool,
}

impl Removed {
    fn names(&self) -> String {
        let names: Vec<&str> = self.names.iter().map(String::as_str).collect();
        and_list(&names)
    }

    /// How a kept folder becomes a member again.
    fn builds_again(&self) -> &'static str {
        if self.folders.len() == 1 {
            "it builds once back in members"
        } else {
            "they build once back in members"
        }
    }

    fn on_rail(&self) {
        let g = brand::glyphs();
        let ink = Ink::stdout();
        head(
            ink,
            "Removed",
            &self.names(),
            &format!("{} left", count(self.left, "member", "members")),
            &init::duration(self.took),
        );
        println!("{}", ink.dim(g.rail));
        let minus = |items: Vec<String>| items.join(", ");
        let mut rows = vec![Row::new(
            "members",
            signed(&self.folders, g.minus),
            Look::Removed,
        )];
        if !self.dropped.is_empty() {
            rows.push(Row::new(
                "dependencies",
                minus(
                    self.dropped
                        .iter()
                        .map(|d| format!("{} {d}", g.minus))
                        .collect(),
                ),
                Look::Removed,
            ));
        }
        if self.keep_files {
            // A kept member inherits from the root, so it builds only as a
            // member: say how it becomes one again.
            rows.push(Row::new("exclude", signed(&self.folders, "+"), Look::Added));
            rows.push(
                Row::new("kept", self.folders.join(", "), Look::Plain).note(self.builds_again()),
            );
        } else {
            if !self.unexcluded.is_empty() {
                rows.push(Row::new(
                    "exclude",
                    signed(&self.unexcluded, g.minus),
                    Look::Removed,
                ));
            }
            rows.push(
                Row::new("deleted", self.folders.join(", "), Look::Plain)
                    .note(&count(self.files, "file", "files")),
            );
        }
        if self.migrations {
            rows.push(
                Row::new("database", "migrations/ stays", Look::Plain)
                    .note("one database for the workspace; a new migration drops its tables"),
            );
        }
        for w in &self.warnings {
            rows.push(Row::new("warning", w.clone(), Look::Warning));
        }
        rows_on_rail(ink, &rows);
        closing(ink, Some(RUNNING));
    }

    fn plain(&self) {
        let s = term::symbols();
        println!();
        println!(
            "{} Removed {} {} {} left",
            good(s.done),
            bold(self.names()),
            dim(s.dot),
            count(self.left, "member", "members")
        );
        let listed: Vec<String> = self.folders.iter().map(|f| format!("\"{f}\"")).collect();
        let mut detail = format!("{} taken out of [workspace] members", listed.join(", "));
        if !self.dropped.is_empty() {
            detail.push_str(&format!(
                ", {} out of [workspace.dependencies]",
                self.dropped.join(", ")
            ));
        }
        if !self.unexcluded.is_empty() {
            let listed: Vec<String> = self.unexcluded.iter().map(|f| format!("\"{f}\"")).collect();
            detail.push_str(&format!(
                ", {} out of [workspace] exclude",
                listed.join(", ")
            ));
        }
        if self.keep_files {
            let folders: Vec<&str> = self.folders.iter().map(String::as_str).collect();
            detail.push_str(&format!(
                "; {} kept and put in [workspace] exclude ({})",
                and_list(&folders),
                self.builds_again()
            ));
        } else {
            detail.push_str(&format!(
                "; {} deleted ({})",
                self.folders.join(", "),
                count(self.files, "file", "files")
            ));
        }
        println!("  {}", dim(detail));
        if self.migrations {
            println!(
                "  {}",
                dim(
                    "migrations/ stays: one database for the workspace; a new migration drops its tables"
                )
            );
        }
        for w in &self.warnings {
            warning(w);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn ports_skip_what_is_declared_before_trying_any() {
        let tried = std::cell::RefCell::new(Vec::new());
        let port = next_port(8080, &[8080, 8081], |p| {
            tried.borrow_mut().push(p);
            p != 8082
        });
        assert_eq!(port, 8083);
        assert_eq!(
            *tried.borrow(),
            [8082, 8083],
            "declared ports are never tried"
        );
        assert_eq!(next_port(3001, &[3000], |_| true), 3001);
    }

    #[test]
    fn the_options_follow_the_kind() {
        let o = parse_add(&args(&[
            "ui",
            "admin",
            "--platforms=web,desktop",
            "--port",
            "9000",
            "--api",
            "billing",
            "-y",
        ]))
        .ok()
        .unwrap();
        assert_eq!(o.kind, Some(Kind::Ui));
        assert_eq!(o.name.as_deref(), Some("admin"));
        assert_eq!(
            o.platforms,
            Some(Platforms::from_flags([true, true, false, false]))
        );
        assert_eq!(
            (o.port, o.api.as_deref(), o.yes),
            (Some(9000), Some("billing"), true)
        );
        for bad in [
            &["uii", "x"][..],
            &["api", "x", "--platforms", "web"],
            &["lib", "x", "--port", "1"],
            &["api", "x", "--api", "y"],
            &["ui", "x", "--port", "0"],
            &["ui", "x", "y"],
            &["ui", "--bogus"],
        ] {
            assert!(
                matches!(parse_add(&args(bad)), Err(Fail::Usage(..))),
                "{bad:?}"
            );
        }
        let Err(Fail::Usage(_, Some(help))) = parse_add(&args(&["admin"])) else {
            panic!("a name without a kind")
        };
        assert!(help.contains("hyve add ui admin"), "{help}");
        let o = parse_remove(&args(&[
            "web",
            "api",
            "web",
            "--yes",
            "--force",
            "--keep-files",
        ]))
        .ok()
        .unwrap();
        assert_eq!(o.targets, ["web", "api"]);
        assert!(o.yes && o.force && o.keep_files);
        assert!(parse_remove(&args(&["--all"])).is_err());
    }

    #[test]
    fn names_avoid_what_is_there() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("apps/admin")).unwrap();
        let taken = Taken {
            root: root.path().to_path_buf(),
            packages: vec![("web".into(), "apps/web".into())],
            dependencies: vec!["shared".into()],
        };
        assert_eq!(taken.first_free(Kind::Ui), "admin-2");
        assert_eq!(taken.first_free(Kind::Lib), "common");
        assert!(
            taken
                .problem("web", Kind::Lib)
                .unwrap()
                .contains("apps/web")
        );
        assert!(
            taken
                .problem("admin", Kind::Api)
                .unwrap()
                .contains("already there")
        );
        assert!(
            taken.problem("admin", Kind::Lib).is_none(),
            "crates/admin is free"
        );
        assert!(taken.problem("shared", Kind::Lib).is_some());
        assert!(taken.problem("serge", Kind::Ui).is_some());
        assert!(
            taken
                .problem("1bad", Kind::Ui)
                .unwrap()
                .contains("package name")
        );
    }

    #[test]
    fn small_words() {
        assert_eq!(and_list(&["web"]), "web");
        assert_eq!(and_list(&["web", "api"]), "web and api");
        assert_eq!(and_list(&["web", "api", "shared"]), "web, api and shared");
        assert_eq!(count(1, "member", "members"), "1 member");
        let five: Vec<String> = (1..=5).map(|i| format!("f{i}")).collect();
        assert_eq!(some_of(&five), "f1, f2, f3 and 2 more");
        assert_eq!(some_of(&five[..4]), "f1, f2, f3, f4");
        assert_eq!(
            cargo_error(
                "warning: x\nerror: failed to load manifest for workspace member `/w/apps/b`\n\nCaused by:\n  No such file or directory (os error 2)\n"
            ),
            "failed to load manifest for workspace member `/w/apps/b`: No such file or directory (os error 2)"
        );
    }

    #[test]
    fn cargo_errors_read_as_one_line() {
        // A cause that starts with the word `error` is still the cause.
        assert_eq!(
            cargo_error(
                "error: failed to load manifest for workspace member `/w/apps/api`\nreferenced by workspace at `/w/Cargo.toml`\n\nCaused by:\n  failed to parse manifest at `/w/apps/api/Cargo.toml`\n\nCaused by:\n  error inheriting `rust-version` from workspace root manifest's `workspace.package.rust-version`\n\nCaused by:\n  `workspace.package.rust-version` was not defined\n"
            ),
            "failed to load manifest for workspace member `/w/apps/api`: error inheriting `rust-version` from workspace root manifest's `workspace.package.rust-version`: `workspace.package.rust-version` was not defined"
        );
        // Cargo 1.100 quotes the line of a TOML error, and its line number
        // counts a text hyve may have put back since.
        assert_eq!(
            cargo_error(
                "error: duplicate key\n  --> Cargo.toml:31:25\n   |\n31 | [workspace.dependencies.shared]\n   |                         ^^^^^^\n"
            ),
            "duplicate key in Cargo.toml: `[workspace.dependencies.shared]`"
        );
        // A member's manifest: its error comes first, then the workspace's.
        assert_eq!(
            cargo_error(
                "error: key with no value, expected `=`\n  --> apps/api/Cargo.toml:39:9\n   |\n39 | garbage line here\n   |         ^\nerror: failed to load manifest for workspace member `/w/apps/api`\nreferenced by workspace at `/w/Cargo.toml`\n"
            ),
            "key with no value, expected `=` in apps/api/Cargo.toml: `garbage line here`"
        );
        // Every cause: the last one says it.
        assert_eq!(
            cargo_error(
                "error: failed to load manifest for workspace member `/w/apps/web`\nreferenced by workspace at `/w/Cargo.toml`\n\nCaused by:\n  failed to read `/w/apps/web/Cargo.toml`\n\nCaused by:\n  No such file or directory (os error 2)\n"
            ),
            "failed to load manifest for workspace member `/w/apps/web`: failed to read `/w/apps/web/Cargo.toml`: No such file or directory (os error 2)"
        );
        // A cause that quotes a line: the words, not the frame.
        assert_eq!(
            cargo_error(
                "error: failed to parse manifest at `/w/a/Cargo.toml`\n\nCaused by:\n  TOML parse error at line 5, column 1\n    |\n  5 | x\n    | ^\n  expected `=`\n"
            ),
            "failed to parse manifest at `/w/a/Cargo.toml`: expected `=`"
        );
        assert_eq!(
            cargo_error(
                "error: current package believes it's in a workspace when it's not:\ncurrent:   /w/a/Cargo.toml\n"
            ),
            "current package believes it's in a workspace when it's not"
        );
        assert_eq!(cargo_error(""), "`cargo metadata` failed");
        // `CARGO_TERM_COLOR=always` colours the word.
        assert_eq!(
            cargo_error(
                "\u{1b}[1m\u{1b}[91merror\u{1b}[0m\u{1b}[1m: failed to parse manifest at `/w/a/Cargo.toml`\u{1b}[0m\n\nCaused by:\n  expected `=`\n"
            ),
            "failed to parse manifest at `/w/a/Cargo.toml`: expected `=`"
        );
    }

    #[test]
    fn unsaved_files_are_named_as_git_has_them() {
        // `-z`: no quotes, no escapes; a rename's old path follows it.
        let status = "?? proj/apps/web/src/my file é.rs\0?? proj/apps/web/src/한글.rs\0R  proj/apps/web/src/new.rs\0proj/apps/web/src/old.rs\0 M proj/apps/web/src/lib.rs\0 D proj/apps/web/src/gone.rs\0!! proj/apps/web/target/\0!! proj/apps/web/.env\0";
        assert_eq!(
            unsaved(status, "proj/apps/web/"),
            [
                "src/my file é.rs (new)",
                "src/한글.rs (new)",
                "src/new.rs (modified)",
                "src/lib.rs (modified)",
                "src/gone.rs (deleted)",
                ".env (ignored)",
            ]
        );
        // A prefix that is not ASCII comes off too.
        assert_eq!(
            unsaved("?? 작업/proj/a/src/x.rs\0", "작업/proj/a/"),
            ["src/x.rs (new)"]
        );
        assert!(unsaved("", "a/").is_empty());
    }
}
