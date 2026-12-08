//! `hyve init` and `hyve add` templates (`docs/01-dx-and-dsl.md` §2). The
//! files live in `templates/<name>/` with a `.tmpl` suffix (so cargo does not
//! take a template's `Cargo.toml` for a package of its own) and placeholders:
//! `{{name}}` the package name, `{{crate}}` its Rust name, `{{project}}` the
//! project's name (the same as `{{name}}` for a single package), and the
//! versions the template was verified with.
//!
//! Three things for `hyve add`:
//! - [`render_member`] gives the files of one workspace member (a UI app, an
//!   API server or a library), relative to the member's own folder;
//! - [`write`] writes rendered files without leaving half a folder behind;
//! - [`workspace_dependency`] is the root `[workspace.dependencies]` line of
//!   a library member.

use std::io;
use std::path::{Path, PathBuf};

/// The template names, the default first.
pub(crate) const TEMPLATES: [&str; 4] = ["fullstack", "serge-app", "orbic-service", "monorepo"];

/// The `hyve` library every template depends on, exactly. It is what the
/// pinned frameworks require (`orbic` 0.1.4 and `serge` 0.1.4 depend on
/// `hyve = "=0.1.4"`; registry `orbic-0.1.4/Cargo.toml`), not this CLI's own
/// version: a `hyve` command released without them must still write
/// projects that resolve. Bump it only together with [`ORBIC`] and [`SERGE`].
pub(crate) const HYVE_LIB: &str = "0.1.4";
/// This command's own version, for the header it draws. Templates never
/// write it.
pub(crate) const HYVE: &str = env!("CARGO_PKG_VERSION");
/// The frameworks the templates pin, verified with [`HYVE_LIB`]
/// (`docs/01-dx-and-dsl.md` §2: the versions a template writes are the ones
/// tested with that CLI release).
pub(crate) const ORBIC: &str = "0.1.4";
pub(crate) const SERGE: &str = "0.1.4";
/// serge's `wasm-bindgen`: the CLI that builds the page must match it.
pub(crate) const WASM_BINDGEN: &str = "0.2.130";

/// Where `hyve dev` serves a monorepo's first page and first API server
/// (`[package.metadata.hyve]` `dev-port` and `server-port`).
pub(crate) const FIRST_DEV_PORT: u16 = 8080;
pub(crate) const FIRST_SERVER_PORT: u16 = 3000;

macro_rules! files {
    ($dir:literal: $($path:literal),* $(,)?) => {
        &[$(($path, include_str!(concat!("../templates/", $dir, "/", $path, ".tmpl")))),*]
    };
}

type Files = &'static [(&'static str, &'static str)];

const FULLSTACK: Files = files!("fullstack":
    "Cargo.toml", "hyve.toml", "README.md", "gitignore", "migrations/0001_notes.sql", "build.rs",
    "src/lib.rs", "src/notes.rs", "src/main.rs", "src/bin/server.rs", "tests/notes.rs",
);
const SERGE_APP: Files = files!("serge-app":
    "Cargo.toml", "README.md", "gitignore", "src/lib.rs", "src/main.rs",
);
const ORBIC_SERVICE: Files = files!("orbic-service":
    "Cargo.toml", "hyve.toml", "README.md", "gitignore", "migrations/0001_notes.sql", "build.rs",
    "src/lib.rs", "src/main.rs",
);
/// The monorepo's root: the workspace, its one `hyve.toml` and its one
/// database's migrations.
const MONOREPO: Files = files!("monorepo":
    "Cargo.toml", "hyve.toml", "README.md", "gitignore", "migrations/0001_notes.sql",
);
const MONOREPO_WEB: Files = files!("monorepo":
    "apps/web/Cargo.toml", "apps/web/src/lib.rs", "apps/web/src/notes.rs", "apps/web/src/main.rs",
);
const MONOREPO_API: Files = files!("monorepo":
    "apps/api/Cargo.toml", "apps/api/build.rs", "apps/api/src/main.rs", "apps/api/tests/notes.rs",
);
const MONOREPO_SHARED: Files = files!("monorepo":
    "crates/shared/Cargo.toml", "crates/shared/src/lib.rs",
);
/// `hyve add ui`: serge-app's counter, as a workspace member.
const MEMBER_UI: Files = &[
    (
        "Cargo.toml",
        include_str!("../templates/member-ui/Cargo.toml.tmpl"),
    ),
    (
        "src/lib.rs",
        include_str!("../templates/serge-app/src/lib.rs.tmpl"),
    ),
    (
        "src/main.rs",
        include_str!("../templates/member-ui/src/main.rs.tmpl"),
    ),
];
/// `hyve add api`: one `GET /v1/health` route and its test, all in the server
/// binary (a library would be empty without `server`, and Cargo warns about
/// its unused dependencies then).
const MEMBER_API: Files = files!("member-api": "Cargo.toml", "build.rs", "src/main.rs");
/// `hyve add lib`: one function and its doctest.
const MEMBER_LIB: Files = files!("member-lib": "Cargo.toml", "src/lib.rs");
/// The Xcode project of an app that runs on iOS, inside the app's folder.
const IOS: Files = files!("mobile":
    "ios/App.xcodeproj/project.pbxproj", "ios/App.xcodeproj/xcshareddata/xcschemes/App.xcscheme",
    "ios/build-rust.sh", "ios/ExportOptions.plist",
);

/// Where a UI runs. `hyve init` writes only what the chosen ones need.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Platforms {
    pub(crate) web: bool,
    pub(crate) desktop: bool,
    pub(crate) ios: bool,
    pub(crate) android: bool,
}

/// The platform names, in the order they are asked and listed.
pub(crate) const PLATFORMS: [&str; 4] = ["web", "desktop", "ios", "android"];

impl Platforms {
    /// What `hyve init` chooses when nobody says: the page in the browser.
    pub(crate) const DEFAULT: Platforms = Platforms {
        web: true,
        desktop: false,
        ios: false,
        android: false,
    };

    /// From which of [`PLATFORMS`] are chosen, in that order.
    pub(crate) fn from_flags(on: [bool; 4]) -> Platforms {
        Platforms {
            web: on[0],
            desktop: on[1],
            ios: on[2],
            android: on[3],
        }
    }

    pub(crate) fn flags(self) -> [bool; 4] {
        [self.web, self.desktop, self.ios, self.android]
    }

    pub(crate) fn any(self) -> bool {
        self.flags().contains(&true)
    }

    /// Whether `hyve dev` has something of it to run here: a page or a
    /// window (a phone app is built, not run).
    pub(crate) fn runs_here(self) -> bool {
        self.web || self.desktop
    }

    /// The chosen names, as `--platforms` takes them.
    pub(crate) fn names(self) -> Vec<&'static str> {
        PLATFORMS
            .iter()
            .zip(self.flags())
            .filter(|&(_, on)| on)
            .map(|(name, _)| *name)
            .collect()
    }

    /// What a template's `{{#name}}` blocks can ask. Beside the platforms:
    /// `bin`, the app's own executable (the desktop window and the iOS app
    /// are that executable), `cdylib`, the library the browser and Android
    /// load, and `runs`, whether `hyve dev` has a page or a window to start.
    fn conditions(self) -> [(&'static str, bool); 7] {
        [
            ("web", self.web),
            ("desktop", self.desktop),
            ("ios", self.ios),
            ("android", self.android),
            ("bin", self.desktop || self.ios),
            ("cdylib", self.web || self.android),
            ("runs", self.runs_here()),
        ]
    }
}

/// Keeps or drops a template's conditional blocks. A line that is only
/// `{{#name}}` opens a block kept when `name` holds, `{{^name}}` one kept
/// when it does not, and `{{/name}}` closes it. Blocks nest.
fn conditional(text: &str, conditions: &[(&str, bool)]) -> String {
    let holds = |name: &str| {
        conditions
            .iter()
            .find(|(known, _)| *known == name)
            .unwrap_or_else(|| unreachable!("unknown template condition `{name}`"))
            .1
    };
    let mut open: Vec<(&str, bool)> = Vec::new();
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let directive = line
            .trim()
            .strip_prefix("{{")
            .and_then(|rest| rest.strip_suffix("}}"))
            .filter(|d| d.starts_with(['#', '^', '/']));
        match directive.map(|d| d.split_at(1)) {
            Some(("#", name)) => open.push((name, holds(name))),
            Some(("^", name)) => open.push((name, !holds(name))),
            Some(("/", name)) => {
                let closed = open.pop();
                assert_eq!(closed.map(|(n, _)| n), Some(name), "unbalanced `{line}`");
            }
            _ => {
                if open.iter().all(|&(_, keep)| keep) {
                    out.push_str(line);
                }
            }
        }
    }
    assert!(open.is_empty(), "unclosed template block {open:?}");
    out
}

/// Everything a template's placeholders and blocks are filled from.
struct Fill<'a> {
    /// The package.
    name: &'a str,
    /// The project: the folder `hyve init` made, or the workspace's.
    project: &'a str,
    /// `{{dir}}`: the package's folder from the project's root, ending in
    /// `/` (`apps/web/`), or empty for the root package. The screens name
    /// their file with it.
    dir: &'a str,
    /// What bundle and application identifiers are made from.
    bundle: &'a str,
    platforms: Platforms,
    dev_port: u16,
    server_port: u16,
    api_server: Option<&'a str>,
    /// What the workspace root declares, for members (`{{dep …}}` and
    /// `{{package_fields}}` lines).
    workspace: &'a WorkspaceHas<'a>,
}

impl Fill<'_> {
    fn apply(&self, text: &str) -> String {
        let mut conditions = self.platforms.conditions().to_vec();
        conditions.push(("api_server", self.api_server.is_some()));
        let text = conditional(text, &conditions);
        let mut out = String::with_capacity(text.len());
        for line in text.split_inclusive('\n') {
            let directive = line
                .trim()
                .strip_prefix("{{")
                .and_then(|rest| rest.strip_suffix("}}"));
            match directive {
                Some("package_fields") => out.push_str(&self.workspace.package_fields()),
                Some(d) if d.starts_with("dep ") => {
                    let mut words = d.split_whitespace().skip(1);
                    let dep = words.next().unwrap_or_default();
                    let flags: Vec<&str> = words.collect();
                    out.push_str(&self.workspace.dependency(dep, &flags));
                    out.push('\n');
                }
                _ => out.push_str(line),
            }
        }
        let bool_text = |on: bool| if on { "true" } else { "false" };
        let web_url = if self.platforms.web {
            format!("http://127.0.0.1:{}/", self.dev_port)
        } else if self.platforms.desktop {
            "a desktop window".to_owned()
        } else {
            "built, not run (a phone app)".to_owned()
        };
        out.replace("{{name}}", self.name)
            .replace("{{crate}}", &self.name.replace('-', "_"))
            .replace("{{project}}", self.project)
            .replace("{{dir}}", self.dir)
            .replace(
                "{{bundle_name}}",
                &self.bundle.replace('_', "-").to_ascii_lowercase(),
            )
            .replace("{{bundle_crate}}", &self.bundle.replace('-', "_"))
            .replace("{{web}}", bool_text(self.platforms.web))
            .replace("{{desktop}}", bool_text(self.platforms.desktop))
            .replace("{{platforms}}", &self.platforms.names().join(", "))
            .replace("{{web_url}}", &web_url)
            .replace("{{dev_port}}", &self.dev_port.to_string())
            .replace("{{server_port}}", &self.server_port.to_string())
            .replace("{{addr_env}}", &addr_env(self.name))
            .replace("{{api_server}}", self.api_server.unwrap_or_default())
            .replace("{{hyve_lib}}", HYVE_LIB)
            .replace("{{orbic}}", ORBIC)
            .replace("{{serge}}", SERGE)
            .replace("{{wasm_bindgen}}", WASM_BINDGEN)
    }

    /// `files` filled in, under `prefix`, keeping `src/main.rs` only when
    /// `main` holds and adding the iOS project when it runs on iOS.
    fn render(&self, prefix: &str, files: Files, main: bool, ios: bool) -> Vec<(String, String)> {
        let ios: Files = if ios { IOS } else { &[] };
        files
            .iter()
            .chain(ios)
            .filter(|(path, _)| main || !path.ends_with("src/main.rs"))
            .map(|(path, text)| {
                let path = match path.strip_suffix("gitignore") {
                    Some(dir) if dir.is_empty() || dir.ends_with('/') => format!("{dir}.gitignore"),
                    _ => (*path).to_owned(),
                };
                (format!("{prefix}{path}"), self.apply(text))
            })
            .collect()
    }
}

/// The environment variable `hyve dev` gives a server package its address
/// in: `billing-v2` listens on `BILLING_V2_ADDR`.
pub(crate) fn addr_env(package: &str) -> String {
    format!("{}_ADDR", package.replace('-', "_").to_ascii_uppercase())
}

/// What a workspace root already declares, so that a member can use it
/// (`hyve.workspace = true`) instead of pinning its own. `hyve add` builds it
/// from the root it edits: the keys of `[workspace.dependencies]` and of
/// `[workspace.package]`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct WorkspaceHas<'a> {
    /// Names in `[workspace.dependencies]`.
    pub(crate) dependencies: &'a [&'a str],
    /// Keys in `[workspace.package]` (`version`, `edition`, `publish`).
    pub(crate) package: &'a [&'a str],
}

impl WorkspaceHas<'_> {
    /// What `hyve init --template monorepo` writes at the root when its UI
    /// has a page (without one there is no `wasm-bindgen`).
    pub(crate) const MONOREPO: WorkspaceHas<'static> = WorkspaceHas {
        dependencies: &["hyve", "orbic", "serge", "wasm-bindgen", "tokio", "shared"],
        package: &["version", "edition", "publish"],
    };

    /// The `[package]` lines after `name`: each inherited when the root has
    /// it, otherwise written out.
    fn package_fields(&self) -> String {
        [
            ("version", "\"0.1.0\""),
            ("edition", "\"2024\""),
            ("publish", "false"),
        ]
        .iter()
        .map(|(key, value)| {
            if self.package.contains(key) {
                format!("{key}.workspace = true\n")
            } else {
                format!("{key} = {value}\n")
            }
        })
        .collect()
    }

    /// A dependency line: `{{dep hyve}}`, `{{dep tokio optional}}` or
    /// `{{dep hyve test}}`. From the root when it has `dep`, otherwise the
    /// exact version the templates were verified with.
    fn dependency(&self, dep: &str, flags: &[&str]) -> String {
        let mut extra = Vec::new();
        if flags.contains(&"optional") {
            extra.push("optional = true".to_owned());
        }
        if flags.contains(&"test") {
            extra.push("features = [\"test\"]".to_owned());
        }
        if self.dependencies.contains(&dep) {
            return if extra.is_empty() {
                format!("{dep}.workspace = true")
            } else {
                format!("{dep} = {{ workspace = true, {} }}", extra.join(", "))
            };
        }
        let mut fields: Vec<String> = match dep {
            "hyve" => vec![
                format!("version = \"={HYVE_LIB}\""),
                "default-features = false".into(),
            ],
            "orbic" => vec![
                format!("version = \"={ORBIC}\""),
                "default-features = false".into(),
            ],
            "serge" => vec![format!("version = \"={SERGE}\"")],
            "wasm-bindgen" => vec![format!("version = \"={WASM_BINDGEN}\"")],
            "tokio" => vec![
                "version = \"1\"".into(),
                "features = [\"macros\", \"net\", \"rt-multi-thread\", \"signal\"]".into(),
            ],
            other => unreachable!("no pinned version for `{other}`"),
        };
        if fields.len() == 1 && extra.is_empty() {
            let version = fields[0].trim_start_matches("version = ");
            return format!("{dep} = {version}");
        }
        fields.extend(extra);
        format!("{dep} = {{ {} }}", fields.join(", "))
    }
}

/// The files of `template` for package `name`: (path, contents). `platforms`
/// is where its UI runs; `orbic-service` has none. For `monorepo` the
/// platforms are those of `apps/web`, and `name` names the project.
pub(crate) fn render(template: &str, name: &str, platforms: Platforms) -> Vec<(String, String)> {
    let ui = matches!(template, "fullstack" | "serge-app" | "monorepo");
    let platforms = if ui { platforms } else { Platforms::default() };
    let bin = platforms.desktop || platforms.ios;
    let fill = Fill {
        name,
        project: name,
        dir: "",
        bundle: name,
        platforms,
        dev_port: FIRST_DEV_PORT,
        server_port: FIRST_SERVER_PORT,
        api_server: None,
        workspace: &WorkspaceHas::MONOREPO,
    };
    match template {
        "fullstack" => fill.render("", FULLSTACK, bin, platforms.ios),
        "serge-app" => fill.render("", SERGE_APP, bin, platforms.ios),
        "orbic-service" => fill.render("", ORBIC_SERVICE, true, false),
        "monorepo" => {
            let mut files = fill.render("", MONOREPO, false, false);
            let web = Fill {
                name: "web",
                dir: "apps/web/",
                ..fill
            };
            files.extend(web.render("", MONOREPO_WEB, bin, false));
            // The Xcode project sits in the app's own folder.
            files.extend(web.render("apps/web/", &[], false, platforms.ios));
            files.extend(
                Fill {
                    name: "api",
                    dir: "apps/api/",
                    ..fill
                }
                .render("", MONOREPO_API, true, false),
            );
            files.extend(
                Fill {
                    name: "shared",
                    dir: "crates/shared/",
                    ..fill
                }
                .render("", MONOREPO_SHARED, false, false),
            );
            files
        }
        other => unreachable!("unknown template `{other}`"),
    }
}

/// What a monorepo's member written by `hyve add` is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MemberKind {
    /// A serge UI app: `apps/<name>`, the counter, with `[package.metadata.serge]`
    /// and `[package.metadata.hyve] dev-port`.
    Ui,
    /// An orbic API server: `apps/<name>`, `GET /v1/health`, with
    /// `[package.metadata.orbic.server]` and `[package.metadata.hyve]
    /// server-port`. It reads its address from `<NAME>_ADDR`, then `APP_ADDR`,
    /// then `127.0.0.1:<server-port>`.
    Api,
    /// A library: `crates/<name>`, one function and its doctest.
    Lib,
}

/// How [`render_member`] fills a member's files.
#[derive(Debug, Clone, Copy)]
pub(crate) struct MemberOptions<'a> {
    /// The workspace's name, for titles and comments.
    pub(crate) project: &'a str,
    /// The member's folder from the workspace root (`apps/admin`), which
    /// the screen names its file by.
    pub(crate) folder: &'a str,
    /// What the workspace root declares; [`WorkspaceHas::MONOREPO`] for a
    /// monorepo `hyve init` made.
    pub(crate) workspace: WorkspaceHas<'a>,
    /// [`MemberKind::Ui`]: where it runs.
    pub(crate) platforms: Platforms,
    /// [`MemberKind::Ui`]: `dev-port`.
    pub(crate) dev_port: u16,
    /// [`MemberKind::Ui`]: `api-server`, the server package its `/v1` reaches
    /// (written only when given).
    pub(crate) api_server: Option<&'a str>,
    /// [`MemberKind::Api`]: `server-port`.
    pub(crate) server_port: u16,
}

/// The files of one workspace member named `name` (a valid package name):
/// (path relative to the member's folder, contents). The caller chooses the
/// folder, `apps/<name>` or `crates/<name>`, and lists it in `members`.
pub(crate) fn render_member(
    kind: MemberKind,
    name: &str,
    o: &MemberOptions,
) -> Vec<(String, String)> {
    let platforms = match kind {
        MemberKind::Ui => o.platforms,
        MemberKind::Api | MemberKind::Lib => Platforms::default(),
    };
    let dir = format!("{}/", o.folder);
    let fill = Fill {
        name,
        project: o.project,
        dir: &dir,
        bundle: name,
        platforms,
        dev_port: o.dev_port,
        server_port: o.server_port,
        api_server: o.api_server.filter(|_| kind == MemberKind::Ui),
        workspace: &o.workspace,
    };
    let bin = platforms.desktop || platforms.ios;
    match kind {
        MemberKind::Ui => fill.render("", MEMBER_UI, bin, platforms.ios),
        MemberKind::Api => fill.render("", MEMBER_API, true, false),
        MemberKind::Lib => fill.render("", MEMBER_LIB, false, false),
    }
}

/// The root `[workspace.dependencies]` line for a library member at
/// `folder` (relative to the root, `/`-separated): `common = { path =
/// "crates/common" }`.
pub(crate) fn workspace_dependency(name: &str, folder: &str) -> String {
    format!("{name} = {{ path = \"{folder}\" }}")
}

/// Writes `files` (paths relative to `dir`, `/`-separated) so that a failure
/// leaves as little as it can:
///
/// - When `dir` does not exist, everything is written into the sibling
///   folder `.<dir name>.hyve-tmp` (a stale one is removed first) and that
///   folder is renamed to `dir` in one step. On any error it is removed, and
///   nothing is left at `dir`. Missing parents of `dir` are created.
/// - When `dir` exists (even empty), each file is written to a temporary
///   file beside its target and moved into place; an existing file is
///   replaced only with `overwrite`, otherwise that file fails with
///   `AlreadyExists`. On any error what was written is taken back: new
///   files and the folders made for them are removed, and replaced files
///   get their bytes back.
///
/// Files ending in `.sh` are made executable on Unix.
pub(crate) fn write(dir: &Path, files: &[(String, String)], overwrite: bool) -> io::Result<()> {
    if dir.exists() {
        // What to put back on a failure: each file written, with the bytes
        // it had (none when it is new), and each folder made.
        let mut done: Vec<(PathBuf, Option<Vec<u8>>)> = Vec::new();
        let mut made: Vec<PathBuf> = Vec::new();
        let result = files.iter().try_for_each(|(path, text)| {
            let target = dir.join(path);
            let mut folder = target.parent().map(Path::to_path_buf);
            let mut missing = Vec::new();
            while let Some(f) = folder.filter(|f| !f.exists()) {
                folder = f.parent().map(Path::to_path_buf);
                missing.push(f);
            }
            made.extend(missing.into_iter().rev());
            let before = std::fs::read(&target).ok();
            write_one(&target, text, overwrite)?;
            done.push((target, before));
            Ok(())
        });
        if result.is_err() {
            for (target, before) in done.iter().rev() {
                let _ = match before {
                    Some(bytes) => std::fs::write(target, bytes),
                    None => std::fs::remove_file(target),
                };
            }
            for folder in made.iter().rev() {
                let _ = std::fs::remove_dir(folder);
            }
        }
        return result;
    }
    let parent = match dir.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let Some(leaf) = dir.file_name() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} names no folder", dir.display()),
        ));
    };
    std::fs::create_dir_all(parent)?;
    let staging = parent.join(format!(".{}.hyve-tmp", leaf.to_string_lossy()));
    if staging.exists() {
        std::fs::remove_dir_all(&staging)?;
    }
    let staged = (|| {
        std::fs::create_dir(&staging)?;
        for (path, text) in files {
            let target = staging.join(path);
            if let Some(folder) = target.parent() {
                std::fs::create_dir_all(folder)?;
            }
            std::fs::write(&target, text)?;
            if path.ends_with(".sh") {
                executable(&target)?;
            }
        }
        std::fs::rename(&staging, dir)
    })();
    if staged.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    staged
}

/// One file into an existing folder, through a temporary file beside it.
fn write_one(target: &Path, text: &str, overwrite: bool) -> io::Result<()> {
    let folder = target.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(folder)?;
    let mut file = tempfile::NamedTempFile::new_in(folder)?;
    io::Write::write_all(&mut file, text.as_bytes())?;
    file.as_file().sync_all()?;
    // A temporary file is private (0600); a project file is not.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if target.extension().is_some_and(|e| e == "sh") {
            0o755
        } else {
            0o644
        };
        file.as_file()
            .set_permissions(std::fs::Permissions::from_mode(mode))?;
    }
    if overwrite {
        file.persist(target).map_err(|e| e.error)?;
    } else {
        file.persist_noclobber(target).map_err(|e| e.error)?;
    }
    Ok(())
}

#[cfg(unix)]
fn executable(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
}

#[cfg(not(unix))]
fn executable(_: &Path) -> io::Result<()> {
    Ok(())
}

/// What a name may be, for messages: the rule [`valid_name`] checks.
pub(crate) const NAME_RULE: &str = "lowercase letters, digits, `-` and `_`, starting with a letter, at most 64 long, and not a Rust keyword or a crate the project uses";

/// The words Rust keeps for itself, strict and reserved (the 2024 edition's
/// `gen` too): `use match::app;` does not parse. The weak ones (`union`,
/// `raw`, `safe`) are names like any other.
const KEYWORDS: [&str; 51] = [
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern",
    "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub",
    "ref", "return", "self", "static", "struct", "super", "trait", "true", "type", "unsafe", "use",
    "where", "while", "abstract", "become", "box", "do", "final", "gen", "macro", "override",
    "priv", "try", "typeof", "unsized", "virtual", "yield",
];

/// Why `name` cannot name a package `hyve init` or `hyve add` writes, if it
/// cannot. The templates put it where Rust and Cargo need it as written:
/// the package, its crate (`-` as `_`, in `use my_app::app;`) and its
/// executables. So it is ASCII letters, digits, `-` and `_`, starting with a
/// letter, at most 64 long (crates.io's limit; the templates are laid out
/// for it), and lowercase (Rust warns about any other crate name, and `hyve
/// lint` fails on the warning). It is not a Rust keyword, one of Rust's own
/// crates, a crate the templates depend on, or a folder Cargo builds into
/// (it refuses an executable of that name).
pub(crate) fn name_problem(name: &str) -> Option<String> {
    if !shaped(name) {
        return Some(NAME_RULE.to_owned());
    }
    if name.chars().any(|c| c.is_ascii_uppercase()) {
        return Some(match lowercase_name(name) {
            Some(lower) => format!("package names are lowercase, like `{lower}`"),
            None => "package names are lowercase".to_owned(),
        });
    }
    let krate = name.replace('-', "_");
    let krate = krate.as_str();
    if KEYWORDS.contains(&krate) {
        Some(format!("`{name}` is a Rust keyword"))
    } else if ["std", "core", "alloc", "proc_macro", "test"].contains(&krate) {
        Some(format!("`{name}` is one of Rust's own crates"))
    } else if ["hyve", "orbic", "serge", "tokio", "wasm_bindgen"].contains(&krate) {
        Some(format!("`{name}` is a crate the project depends on"))
    } else if ["build", "deps", "examples", "incremental"].contains(&name) {
        Some(format!("Cargo builds into a folder called `{name}`"))
    } else {
        None
    }
}

/// What a project's name may be when it names no package, for messages:
/// the rule [`project_name_problem`] checks for a monorepo.
pub(crate) const PROJECT_RULE: &str =
    "letters, digits, `-` and `_`, starting with a letter, at most 64 long";

/// Whether `name` has the shape of every name hyve writes: ASCII letters,
/// digits, `-` and `_`, starting with a letter, at most 64 long.
fn shaped(name: &str) -> bool {
    let mut chars = name.chars();
    name.len() <= 64
        && chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Why `name` cannot name a project of `template` (`None` while it is
/// still to be chosen), if it cannot. Every template but `monorepo` names
/// its package after the project, which [`name_problem`] rules on. A
/// monorepo's packages have names of their own (web, api, shared); its
/// name is only the title of its README and pages, the name of its database
/// file and the last part of the identifiers an Android or iOS build is
/// made with, which need the shape and nothing more.
pub(crate) fn project_name_problem(template: Option<&str>, name: &str) -> Option<String> {
    if template != Some("monorepo") {
        return name_problem(name);
    }
    (!shaped(name)).then(|| PROJECT_RULE.to_owned())
}

/// `name` in lowercase, with a `-` where a capital followed a small letter
/// or a digit: `MyApp` is `my-app`.
fn lowercase(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 2);
    let mut after_small = false;
    for c in name.chars() {
        if c.is_ascii_uppercase() && after_small {
            out.push('-');
        }
        after_small = c.is_ascii_lowercase() || c.is_ascii_digit();
        out.push(c.to_ascii_lowercase());
    }
    out
}

/// The package name to offer for `name`, which has capitals: its
/// [`lowercase`] form, when that can be one (`MyApp` gives `my-app`;
/// `Match` gives none, as `match` is a keyword).
pub(crate) fn lowercase_name(name: &str) -> Option<String> {
    let lower = lowercase(name);
    (lower != name && name_problem(&lower).is_none()).then_some(lower)
}

/// Whether `name` can be a package name: [`name_problem`] has nothing to
/// say about it.
pub(crate) fn valid_name(name: &str) -> bool {
    name_problem(name).is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every choice of platforms, all sixteen.
    fn every_choice() -> Vec<Platforms> {
        (0..16u8)
            .map(|bits| Platforms::from_flags([0, 1, 2, 3].map(|i| bits & (1 << i) != 0)))
            .collect()
    }

    fn file<'a>(files: &'a [(String, String)], path: &str) -> Option<&'a str> {
        files
            .iter()
            .find(|(p, _)| p == path)
            .map(|(_, text)| text.as_str())
    }

    fn member_options(
        workspace: WorkspaceHas<'static>,
        platforms: Platforms,
    ) -> MemberOptions<'static> {
        MemberOptions {
            project: "notes",
            folder: "apps/admin",
            workspace,
            platforms,
            dev_port: 8081,
            api_server: Some("billing"),
            server_port: 3001,
        }
    }

    const BARE: WorkspaceHas<'static> = WorkspaceHas {
        dependencies: &[],
        package: &[],
    };

    /// Each screen ends with the file to edit, named from the project's
    /// root. The line is chosen per build: only the page and the desktop
    /// window reload on save.
    #[test]
    fn the_screens_name_their_file() {
        let admin = member_options(BARE, Platforms::DEFAULT);
        let cases = [
            (
                render("fullstack", "notes", Platforms::DEFAULT),
                "src/notes.rs",
                "src/notes.rs",
            ),
            (
                render("serge-app", "notes", Platforms::DEFAULT),
                "src/lib.rs",
                "src/lib.rs",
            ),
            (
                render("monorepo", "notes", Platforms::DEFAULT),
                "apps/web/src/notes.rs",
                "apps/web/src/notes.rs",
            ),
            (
                render_member(MemberKind::Ui, "admin", &admin),
                "src/lib.rs",
                "apps/admin/src/lib.rs",
            ),
        ];
        for (files, path, named) in cases {
            let text = file(&files, path).unwrap_or_else(|| panic!("no {path}"));
            for line in [
                format!("\"Edit {named} to change this screen.\""),
                format!("\"Edit {named} and save to reload.\""),
                "Text { font_size: 14px, \"{HINT}\" }".to_owned(),
            ] {
                assert!(text.contains(&line), "{path} has no {line}");
            }
        }
    }

    #[test]
    fn every_placeholder_is_filled() {
        let check = |what: &str, files: Vec<(String, String)>| {
            for (path, text) in files {
                assert!(!text.contains("{{"), "{what}/{path}: {text}");
                assert!(!path.ends_with(".tmpl"), "{what}/{path}");
            }
        };
        for platforms in every_choice() {
            for t in TEMPLATES {
                check(
                    &format!("{t} {platforms:?}"),
                    render(t, "my-app", platforms),
                );
            }
            for kind in [MemberKind::Ui, MemberKind::Api, MemberKind::Lib] {
                for ws in [WorkspaceHas::MONOREPO, BARE] {
                    check(
                        &format!("{kind:?} {platforms:?}"),
                        render_member(kind, "admin-2", &member_options(ws, platforms)),
                    );
                }
            }
        }
    }

    #[test]
    fn blocks_are_kept_or_dropped_and_nest() {
        let text =
            "a\n{{#web}}\nb\n{{^ios}}\nc\n{{/ios}}\n{{/web}}\n  {{#ios}}\nd\n  {{/ios}}\ne\n";
        let on = |web, ios| conditional(text, &[("web", web), ("ios", ios)]);
        assert_eq!(on(true, false), "a\nb\nc\ne\n");
        assert_eq!(on(true, true), "a\nb\nd\ne\n");
        assert_eq!(on(false, false), "a\ne\n");
    }

    /// Nothing of a platform that was not chosen is written: no file, no
    /// setting, no dependency.
    #[test]
    fn only_what_was_chosen_is_written() {
        for (t, dir) in [
            ("fullstack", ""),
            ("serge-app", ""),
            ("monorepo", "apps/web/"),
        ] {
            for platforms in every_choice() {
                let files = render(t, "my-app", platforms);
                let manifest = file(&files, &format!("{dir}Cargo.toml")).unwrap();
                let lib = file(&files, &format!("{dir}src/lib.rs")).unwrap();
                let why = format!("{t} for {platforms:?}:\n{manifest}");
                assert_eq!(
                    files
                        .iter()
                        .any(|(p, _)| p.starts_with(&format!("{dir}ios/"))),
                    platforms.ios,
                    "{why}"
                );
                assert!(
                    !files
                        .iter()
                        .any(|(p, _)| p.contains("ios/") && !p.starts_with(&format!("{dir}ios/"))),
                    "{why}"
                );
                assert_eq!(
                    manifest.contains("[package.metadata.ios]"),
                    platforms.ios,
                    "{why}"
                );
                assert_eq!(
                    manifest.contains("[package.metadata.android]"),
                    platforms.android,
                    "{why}"
                );
                assert_eq!(lib.contains("android_main"), platforms.android, "{why}");
                assert_eq!(
                    manifest.contains("[package.metadata.packager]"),
                    platforms.desktop,
                    "{why}"
                );
                assert_eq!(manifest.contains("wasm-bindgen"), platforms.web, "{why}");
                assert_eq!(lib.contains("wasm_bindgen"), platforms.web, "{why}");
                assert_eq!(
                    file(&files, &format!("{dir}src/main.rs")).is_some(),
                    platforms.desktop || platforms.ios,
                    "{why}"
                );
                // serge's `export` names the executable that runs the app
                // (serge `docs/03-adapters-and-pipeline.md`); `hyve build`
                // fails when it names one that is not there.
                assert_eq!(
                    manifest.contains("\nexport = \"my-app\"\n"),
                    platforms.web && file(&files, "src/main.rs").is_some(),
                    "{why}"
                );
                assert_eq!(
                    manifest.contains("cdylib"),
                    platforms.web || platforms.android,
                    "{why}"
                );
                // What bare `hyve dev` starts is written down either way.
                assert!(
                    manifest.contains(&format!("web = {}", platforms.web)),
                    "{why}"
                );
                assert!(
                    manifest.contains(&format!("desktop = {}", platforms.desktop)),
                    "{why}"
                );
            }
        }
        // A server has no UI, whatever is passed.
        let files = render("orbic-service", "my-app", Platforms::from_flags([true; 4]));
        assert!(!files.iter().any(|(p, _)| p.starts_with("ios/")));
        assert!(
            !file(&files, "Cargo.toml")
                .unwrap()
                .contains("metadata.serge")
        );
    }

    /// The fullstack server leaves serge out: serge is behind the default
    /// `ui` feature, the server is declared without the default features,
    /// and everything that uses serge (and the UI's executable) needs `ui`.
    #[test]
    fn the_fullstack_server_does_not_compile_serge() {
        for platforms in every_choice() {
            let files = render("fullstack", "my-app", platforms);
            let manifest = file(&files, "Cargo.toml").unwrap();
            let why = format!("{platforms:?}:\n{manifest}");
            for line in [
                "default = [\"ui\"]\n",
                "ui = [\"dep:serge\"]\n",
                &format!("serge = {{ version = \"={SERGE}\", optional = true }}\n"),
            ] {
                assert!(manifest.contains(line), "{line}: {why}");
            }
            let server = manifest
                .split("[package.metadata.orbic.server]\n")
                .nth(1)
                .and_then(|rest| rest.split("\n[").next())
                .unwrap();
            assert!(
                server.lines().any(|l| l == "default-features = false"),
                "{why}"
            );
            assert_eq!(
                manifest.contains(
                    "[[bin]]\nname = \"my-app\"\npath = \"src/main.rs\"\nrequired-features = [\"ui\"]\n"
                ),
                file(&files, "src/main.rs").is_some(),
                "{why}"
            );
            // `hyve build` still reads the release profile (`page_size`).
            assert!(
                crate::manifest::keys_under(manifest, "profile.release").is_ok(),
                "{why}"
            );
            // Every item that names serge is behind `ui`.
            for path in ["src/lib.rs", "src/notes.rs"] {
                let lines: Vec<&str> = file(&files, path).unwrap().lines().collect();
                for (i, line) in lines.iter().enumerate() {
                    let item = [
                        "use serge::",
                        "use std::sync::Arc",
                        "use hyve::api::",
                        "pub fn app(",
                        "pub fn start(",
                        "fn android_main(",
                        "pub fn Notes(",
                    ]
                    .iter()
                    .any(|start| line.starts_with(start));
                    if !item {
                        continue;
                    }
                    let gated = lines[..i]
                        .iter()
                        .rev()
                        .take_while(|l| l.starts_with("#["))
                        .any(|l| l.starts_with("#[cfg(") && l.contains("feature = \"ui\""));
                    assert!(gated, "{path}: `{line}` needs `ui` ({platforms:?})");
                }
            }
        }
    }

    /// A UI app that runs only on a phone has nothing for `hyve dev` to
    /// start, and its README does not send anyone there.
    #[test]
    fn a_phone_app_readme_does_not_say_hyve_dev() {
        for platforms in every_choice().into_iter().filter(|p| p.any()) {
            let files = render("serge-app", "my-app", platforms);
            let readme = file(&files, "README.md").unwrap();
            let why = format!("{platforms:?}:\n{readme}");
            assert_eq!(
                readme.contains("`hyve dev` starts:"),
                platforms.runs_here(),
                "{why}"
            );
            assert_eq!(
                readme.contains("hyve dev      #"),
                platforms.runs_here(),
                "{why}"
            );
            assert_eq!(
                readme.contains("The first `hyve dev` installs"),
                platforms.runs_here(),
                "{why}"
            );
            assert!(readme.contains("cargo install serge-cli"), "{why}");
            assert!(!readme.contains("\n\n\n"), "{why}");
        }
    }

    #[test]
    fn the_package_and_crate_names_are_filled_in() {
        let files = render("orbic-service", "my-app", Platforms::default());
        let manifest = file(&files, "Cargo.toml").unwrap();
        assert!(manifest.contains("name = \"my-app\""), "{manifest}");
        assert!(
            manifest.contains(&format!(
                "hyve = {{ version = \"={HYVE_LIB}\", default-features = false }}"
            )),
            "{manifest}"
        );
        let main = file(&files, "src/main.rs").unwrap();
        assert!(main.contains("use my_app::app;"), "{main}");
        assert!(files.iter().any(|(p, _)| p == ".gitignore"));
    }

    /// The pinned frameworks require exactly this `hyve`; a CLI release
    /// that wrote its own version instead would write projects that cannot
    /// resolve.
    #[test]
    fn hyve_lib_matches_the_pinned_frameworks() {
        assert_eq!(HYVE_LIB, "0.1.4");
        assert_eq!(ORBIC, HYVE_LIB);
        assert_eq!(SERGE, HYVE_LIB);
        for t in TEMPLATES {
            for (path, text) in render(t, "my-app", Platforms::from_flags([true; 4])) {
                for line in text
                    .lines()
                    .filter(|l| l.starts_with("hyve = ") && !l.contains("workspace = true"))
                {
                    assert!(
                        line.contains(&format!("version = \"={HYVE_LIB}\"")),
                        "{t}/{path}: {line}"
                    );
                }
            }
        }
    }

    /// The `hyve` package turns its command on by default so that `cargo
    /// install hyve` works. An app that left the default on would compile
    /// what the command depends on.
    #[test]
    fn no_template_builds_the_command_into_the_app() {
        for t in TEMPLATES {
            let files = render(t, "my-app", Platforms::from_flags([true; 4]));
            let lines: Vec<&str> = files
                .iter()
                .filter(|(p, _)| p.ends_with("Cargo.toml"))
                .flat_map(|(_, text)| text.lines())
                .filter(|line| line.starts_with("hyve = "))
                .collect();
            assert!(!lines.is_empty(), "{t}");
            for line in lines {
                assert!(
                    line.contains("default-features = false") || line.contains("workspace = true"),
                    "{t}: {line}"
                );
            }
        }
        for kind in [MemberKind::Ui, MemberKind::Api] {
            for (_, text) in render_member(kind, "admin", &member_options(BARE, Platforms::DEFAULT))
            {
                for line in text.lines().filter(|l| l.starts_with("hyve = ")) {
                    assert!(
                        line.contains("default-features = false"),
                        "{kind:?}: {line}"
                    );
                }
            }
        }
    }

    /// Cargo reads profiles only at the workspace root and warns about each
    /// member's.
    #[test]
    fn only_the_root_has_a_profile() {
        let files = render("monorepo", "notes", Platforms::from_flags([true; 4]));
        let with: Vec<&str> = files
            .iter()
            .filter(|(_, text)| text.contains("[profile"))
            .map(|(p, _)| p.as_str())
            .collect();
        assert_eq!(with, ["Cargo.toml"]);
        let root = file(&files, "Cargo.toml").unwrap();
        assert_eq!(root.matches("[profile").count(), 1, "{root}");
        for kind in [MemberKind::Ui, MemberKind::Api, MemberKind::Lib] {
            for (path, text) in
                render_member(kind, "admin", &member_options(BARE, Platforms::DEFAULT))
            {
                assert!(!text.contains("[profile"), "{kind:?}/{path}");
            }
        }
    }

    /// The root lists exactly the members written, as a list (a glob fails
    /// on an empty or leftover folder).
    #[test]
    fn members_are_listed() {
        for platforms in every_choice() {
            let files = render("monorepo", "notes", platforms);
            let root = file(&files, "Cargo.toml").unwrap();
            let mut manifests: Vec<&str> = files
                .iter()
                .filter_map(|(p, _)| p.strip_suffix("/Cargo.toml"))
                .collect();
            manifests.sort_unstable();
            let listed: Vec<&str> = root
                .lines()
                .skip_while(|l| !l.starts_with("members = ["))
                .skip(1)
                .take_while(|l| l.trim() != "]")
                .map(|l| l.trim().trim_end_matches(',').trim_matches('"'))
                .collect();
            assert_eq!(listed, manifests, "{root}");
            assert!(!listed.iter().any(|m| m.contains('*')), "{root}");
            assert!(root.contains("resolver = \"3\""), "{root}");
            assert!(!root.contains("[package]"), "a virtual root: {root}");
        }
    }

    /// The monorepo's ports and names: `{{name}}` is each package's own
    /// name, the project's name is in what a person reads.
    #[test]
    fn the_monorepo_names_its_packages_and_ports() {
        let files = render(
            "monorepo",
            "notes",
            Platforms::from_flags([true, true, true, false]),
        );
        let web = file(&files, "apps/web/Cargo.toml").unwrap();
        assert!(
            web.contains("name = \"web\"") && web.contains("dev-port = 8080"),
            "{web}"
        );
        assert!(
            web.contains("export = \"web\""),
            "an executable is exported: {web}"
        );
        let api = file(&files, "apps/api/Cargo.toml").unwrap();
        assert!(
            api.contains("name = \"api\"") && api.contains("server-port = 3000"),
            "{api}"
        );
        let script = file(&files, "apps/web/ios/build-rust.sh").unwrap();
        assert!(script.contains("-p 'web' --bin 'web'"), "{script}");
        let main = file(&files, "apps/web/src/main.rs").unwrap();
        assert!(main.contains("use ::web::app;"), "{main}");
        let lib = file(&files, "apps/web/src/lib.rs").unwrap();
        assert!(lib.contains(".title(\"notes\")"), "{lib}");
        let hyve_toml = file(&files, "hyve.toml").unwrap();
        assert!(hyve_toml.contains("sqlite:notes.sqlite"), "{hyve_toml}");
        assert!(file(&files, ".gitignore").is_some());
        // A page only: no executable to export.
        let files = render("monorepo", "notes", Platforms::DEFAULT);
        let web = file(&files, "apps/web/Cargo.toml").unwrap();
        assert!(!web.contains("export ="), "{web}");
        assert_eq!(
            files.len(),
            14,
            "{:?}",
            files.iter().map(|(p, _)| p).collect::<Vec<_>>()
        );
    }

    /// An API server started from its own folder (`cd apps/api && cargo
    /// run`) uses the workspace's database, not a new one beside it, and no
    /// database file is committed wherever it is.
    #[test]
    fn a_server_uses_the_root_database_from_any_folder() {
        let files = render("monorepo", "notes", Platforms::DEFAULT);
        let member = render_member(
            MemberKind::Api,
            "billing",
            &member_options(WorkspaceHas::MONOREPO, Platforms::DEFAULT),
        );
        for main in [
            file(&files, "apps/api/src/main.rs").unwrap(),
            file(&member, "src/main.rs").unwrap(),
        ] {
            let moved = main.find("std::env::set_current_dir(root)").unwrap();
            let connected = main.find("Db::from_config()").unwrap();
            assert!(moved < connected, "{main}");
        }
        // Both have the root's `migrations/` compiled in (the next test).
        let ignored = file(&files, ".gitignore").unwrap();
        assert!(ignored.lines().any(|l| l == "*.sqlite"), "{ignored}");
    }

    /// The server `hyve build` leaves needs no file of the project
    /// (`docs/01-dx-and-dsl.md` §2, 배포): `build.rs` compiles the
    /// `migrations/` beside `hyve.toml` into it, where reading the folder at
    /// start would find the working folder's, or none and no error. It stops
    /// on SIGTERM, as process managers stop it, and takes a TLS proxy on
    /// another machine from `APP_TRUSTED_PROXY`. So do the `orbic-service`
    /// server and one `hyve add api` adds.
    #[test]
    fn the_built_server_carries_its_migrations_and_stops_on_sigterm() {
        let service = render("orbic-service", "my-app", Platforms::default());
        let member = render_member(
            MemberKind::Api,
            "billing",
            &member_options(WorkspaceHas::MONOREPO, Platforms::DEFAULT),
        );
        for platforms in every_choice() {
            let fullstack = render("fullstack", "my-app", platforms);
            let monorepo = render("monorepo", "my-app", platforms);
            for (files, server, script) in [
                (&fullstack, "src/bin/server.rs", "build.rs"),
                (&monorepo, "apps/api/src/main.rs", "apps/api/build.rs"),
                (&service, "src/main.rs", "build.rs"),
                (&member, "src/main.rs", "build.rs"),
            ] {
                let main = file(files, server).unwrap();
                let why = format!("{server} for {platforms:?}:\n{main}");
                for needed in [
                    "include!(concat!(env!(\"OUT_DIR\"), \"/migrations.rs\"))",
                    "db.migrate(&Migrations::new(migrations))",
                    "SignalKind::terminate()",
                    "orbic::serve(app, listener, stopped())",
                    "\"APP_TRUSTED_PROXY\"",
                ] {
                    assert!(main.contains(needed), "{needed}: {why}");
                }
                assert!(!main.contains("from_dir"), "{why}");
                let script = file(files, script).unwrap();
                for needed in [
                    "join(\"migrations\")",
                    "cargo::rerun-if-changed=",
                    "names.sort();",
                    "join(\"migrations.rs\")",
                ] {
                    assert!(script.contains(needed), "{needed}: {script}");
                }
            }
            // The monorepo's migrations are at the root, beside hyve.toml,
            // and so are those of the workspace a server is added to.
            for script in [
                file(&monorepo, "apps/api/build.rs").unwrap(),
                file(&member, "build.rs").unwrap(),
            ] {
                assert!(script.contains("join(\"hyve.toml\")"), "{script}");
            }
        }
    }

    /// The built server serves the page `hyve build` writes next to `/v1`
    /// when the UI runs on the web, through orbic's `serge` feature; a
    /// project without a page compiles none of it. The README says how to
    /// deploy either.
    #[test]
    fn the_built_server_serves_the_page_when_there_is_one() {
        for platforms in every_choice() {
            let fullstack = render("fullstack", "my-app", platforms);
            let monorepo = render("monorepo", "my-app", platforms);
            for (files, manifest, server, readme) in [
                (&fullstack, "Cargo.toml", "src/bin/server.rs", "README.md"),
                (
                    &monorepo,
                    "apps/api/Cargo.toml",
                    "apps/api/src/main.rs",
                    "README.md",
                ),
            ] {
                let manifest = file(files, manifest).unwrap();
                let main = file(files, server).unwrap();
                let why = format!("{server} for {platforms:?}:\n{main}");
                let feature = manifest
                    .lines()
                    .find(|l| l.starts_with("server = "))
                    .unwrap();
                assert_eq!(
                    feature.contains("\"orbic/serge\""),
                    platforms.web,
                    "{feature}"
                );
                for web_only in [
                    "SergeHost::open(",
                    "Policies::new().public(\"/\")",
                    "\"APP_SITE_DIR\"",
                    "join(\"serge-bundle.json\")",
                ] {
                    assert_eq!(main.contains(web_only), platforms.web, "{web_only}: {why}");
                }
                let readme = file(files, readme).unwrap();
                assert!(readme.contains("\n## Deploying\n"), "{readme}");
                assert_eq!(readme.contains("APP_SITE_DIR"), platforms.web, "{readme}");
                for variable in [
                    "APP_ADDR",
                    "HYPERISH_ORBIC_DATABASE_URL",
                    "APP_TRUSTED_PROXY",
                ] {
                    assert!(readme.contains(variable), "{variable}: {readme}");
                }
            }
            // The fullstack page is the package's own; the monorepo's is
            // apps/web's.
            let main = file(&monorepo, "apps/api/src/main.rs").unwrap();
            assert_eq!(main.contains("const PAGE: &str = \"web\";"), platforms.web);
            // It moves to the workspace's root, so a relative APP_SITE_DIR
            // is made absolute first.
            assert_eq!(main.contains("std::path::absolute(dir)"), platforms.web);
        }
    }

    #[test]
    fn members_inherit_from_the_root_or_pin() {
        let ui = render_member(
            MemberKind::Ui,
            "admin",
            &member_options(WorkspaceHas::MONOREPO, Platforms::DEFAULT),
        );
        let manifest = file(&ui, "Cargo.toml").unwrap();
        for line in [
            "version.workspace = true",
            "hyve.workspace = true",
            "serge.workspace = true",
            "wasm-bindgen.workspace = true",
            "dev-port = 8081",
            "api-server = \"billing\"",
        ] {
            assert!(manifest.contains(line), "{line}: {manifest}");
        }
        assert!(!manifest.contains("export ="), "{manifest}");
        let ui = render_member(
            MemberKind::Ui,
            "admin",
            &member_options(BARE, Platforms::DEFAULT),
        );
        let manifest = file(&ui, "Cargo.toml").unwrap();
        for line in [
            "version = \"0.1.0\"",
            "edition = \"2024\"",
            &format!("hyve = {{ version = \"={HYVE_LIB}\", default-features = false }}"),
            &format!("serge = \"={SERGE}\""),
            &format!("wasm-bindgen = \"={WASM_BINDGEN}\""),
        ] {
            assert!(manifest.contains(line), "{line}: {manifest}");
        }

        let api = render_member(
            MemberKind::Api,
            "billing-v2",
            &member_options(WorkspaceHas::MONOREPO, Platforms::DEFAULT),
        );
        let manifest = file(&api, "Cargo.toml").unwrap();
        for line in [
            "tokio = { workspace = true, optional = true }",
            "hyve = { workspace = true, features = [\"test\"] }",
            "server-port = 3001",
            "bin = \"billing-v2\"",
        ] {
            assert!(manifest.contains(line), "{line}: {manifest}");
        }
        assert!(!manifest.contains("api-server"), "{manifest}");
        let main = file(&api, "src/main.rs").unwrap();
        assert!(
            main.contains("const ADDR_ENV: &str = \"BILLING_V2_ADDR\";")
                && main.contains("\"127.0.0.1:3001\"")
                && main.contains("\"/health\""),
            "{main}"
        );
        let api = render_member(
            MemberKind::Api,
            "billing",
            &member_options(BARE, Platforms::DEFAULT),
        );
        let manifest = file(&api, "Cargo.toml").unwrap();
        assert!(
            manifest.contains(&format!(
                "hyve = {{ version = \"={HYVE_LIB}\", default-features = false, features = [\"test\"] }}"
            )) && manifest.contains("tokio = { version = \"1\", features = [\"macros\", \"net\", \"rt-multi-thread\", \"signal\"], optional = true }"),
            "{manifest}"
        );

        let lib = render_member(
            MemberKind::Lib,
            "common",
            &member_options(BARE, Platforms::DEFAULT),
        );
        assert_eq!(
            lib.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(),
            ["Cargo.toml", "src/lib.rs"]
        );
        assert!(file(&lib, "src/lib.rs").unwrap().contains("common::greet"));
        assert_eq!(
            workspace_dependency("common", "crates/common"),
            "common = { path = \"crates/common\" }"
        );
        assert_eq!(addr_env("billing-v2"), "BILLING_V2_ADDR");
    }

    #[test]
    fn writing_a_new_folder_is_all_or_nothing() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("apps/notes");
        let files = vec![
            ("Cargo.toml".to_owned(), "[package]\n".to_owned()),
            ("ios/build-rust.sh".to_owned(), "#!/bin/sh\n".to_owned()),
        ];
        write(&dir, &files, false).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("Cargo.toml")).unwrap(),
            "[package]\n"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.join("ios/build-rust.sh"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o755);
        }
        let left: Vec<_> = std::fs::read_dir(root.path().join("apps"))
            .unwrap()
            .collect();
        assert_eq!(left.len(), 1, "no staging folder is left");
        // Into an existing folder: never over a file, unless asked.
        let more = vec![("Cargo.toml".to_owned(), "other\n".to_owned())];
        let e = write(&dir, &more, false).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
        write(&dir, &more, true).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("Cargo.toml")).unwrap(),
            "other\n"
        );
        // A path that cannot be written leaves nothing behind.
        let blocked = root.path().join("blocked");
        let bad = vec![
            ("a".to_owned(), "x".to_owned()),
            ("a/b".to_owned(), "y".to_owned()),
        ];
        assert!(write(&blocked, &bad, false).is_err());
        assert!(!blocked.exists());
        assert!(!root.path().join(".blocked.hyve-tmp").exists());
    }

    /// Writes a monorepo with one member of each kind to
    /// `$HYVE_SAMPLE_DIR`, to compile by hand: `HYVE_SAMPLE_DIR=/tmp/s cargo
    /// test -p hyve-cli sample -- --ignored`, then `cargo test --workspace
    /// --features api/server,billing/server` there.
    #[test]
    #[ignore = "writes a sample workspace to compile by hand"]
    fn sample() {
        let Some(dir) = std::env::var_os("HYVE_SAMPLE_DIR") else {
            return;
        };
        let dir = Path::new(&dir).join("notes");
        let all = Platforms::from_flags([true; 4]);
        let mut files = render("monorepo", "notes", all);
        let root = files.iter_mut().find(|(p, _)| p == "Cargo.toml").unwrap();
        root.1 = root.1.replace(
            "    \"apps/api\",\n",
            "    \"apps/admin\",\n    \"apps/api\",\n    \"apps/billing\",\n",
        );
        root.1 = root.1.replace(
            "    \"crates/shared\",\n",
            "    \"crates/common\",\n    \"crates/shared\",\n",
        );
        root.1 = root.1.replace(
            "shared = { path = \"crates/shared\" }\n",
            &format!(
                "shared = {{ path = \"crates/shared\" }}\n{}\n",
                workspace_dependency("common", "crates/common")
            ),
        );
        let o = MemberOptions {
            project: "notes",
            folder: "apps/admin",
            workspace: WorkspaceHas::MONOREPO,
            platforms: all,
            dev_port: 8081,
            api_server: Some("billing"),
            server_port: 3001,
        };
        for (kind, name, folder) in [
            (MemberKind::Ui, "admin", "apps/admin"),
            (MemberKind::Api, "billing", "apps/billing"),
            (MemberKind::Lib, "common", "crates/common"),
        ] {
            for (p, text) in render_member(kind, name, &MemberOptions { folder, ..o }) {
                files.push((format!("{folder}/{p}"), text));
            }
        }
        write(&dir, &files, true).unwrap();
    }

    /// `hyve lint` checks formatting, so a new project must already be
    /// formatted: every Rust file of every template and member, for every
    /// choice of platforms, with the shortest and the longest names (the
    /// name must not move a line break). Needs `rustfmt`; skipped without it
    /// unless `CI` is set.
    #[test]
    fn every_rendered_rust_file_is_formatted() {
        use std::collections::BTreeMap;
        use std::io::Write as _;
        use std::process::{Command, Stdio};

        if Command::new("rustfmt").arg("--version").output().is_err() {
            assert!(std::env::var_os("CI").is_none(), "rustfmt is not installed");
            eprintln!("skipped: rustfmt is not installed");
            return;
        }
        let long = format!("n{}", "-x".repeat(31) + "z");
        assert_eq!(long.len(), 64);
        let mut texts: BTreeMap<String, String> = BTreeMap::new();
        let mut keep = |what: String, files: Vec<(String, String)>| {
            for (path, text) in files {
                if path.ends_with(".rs") {
                    texts
                        .entry(text)
                        .or_insert_with(|| format!("{what}: {path}"));
                }
            }
        };
        for platforms in every_choice() {
            for name in ["a", long.as_str()] {
                for t in TEMPLATES {
                    keep(
                        format!("{t} {name} {platforms:?}"),
                        render(t, name, platforms),
                    );
                }
                for kind in [MemberKind::Ui, MemberKind::Api, MemberKind::Lib] {
                    for ws in [WorkspaceHas::MONOREPO, BARE] {
                        let mut o = member_options(ws, platforms);
                        o.project = if name == "a" { "a" } else { "notes" };
                        keep(
                            format!("{kind:?} {name} {platforms:?}"),
                            render_member(kind, name, &o),
                        );
                    }
                }
            }
        }
        let mut wrong = Vec::new();
        for (text, what) in &texts {
            let mut child = Command::new("rustfmt")
                .args(["--edition", "2024", "--emit", "stdout"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(text.as_bytes())
                .unwrap();
            let out = child.wait_with_output().unwrap();
            let formatted = String::from_utf8_lossy(&out.stdout);
            if !out.status.success() || formatted != *text {
                let first = text
                    .lines()
                    .zip(formatted.lines())
                    .position(|(a, b)| a != b)
                    .map_or(String::new(), |i| {
                        format!(
                            "\n  line {}: {:?}",
                            i + 1,
                            text.lines().nth(i).unwrap_or("")
                        )
                    });
                wrong.push(format!(
                    "{what}{first}\n  {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                ));
            }
        }
        assert!(
            wrong.is_empty(),
            "{} of {} files are not rustfmt-clean:\n{}",
            wrong.len(),
            texts.len(),
            wrong.join("\n")
        );
    }

    #[test]
    fn names() {
        for ok in [
            "app", "my-app", "my_app2", "a1", "union", "matcher", "builder",
        ] {
            assert!(valid_name(ok), "{ok}");
        }
        for bad in [
            "", "1app", "-app", "my app", "my.app", "test", "std", "hyve", "é", "A1",
        ] {
            assert!(!valid_name(bad), "{bad}");
        }
        assert!(valid_name(&"a".repeat(64)));
        assert!(!valid_name(&"a".repeat(65)));
        // Each says why: a name that passed before and wrote a project that
        // did not compile, or failed `hyve lint`.
        for (bad, why) in [
            ("MyApp", "package names are lowercase, like `my-app`"),
            (
                "HTTPServer",
                "package names are lowercase, like `httpserver`",
            ),
            ("Self", "package names are lowercase"),
            ("Match", "package names are lowercase"),
            ("match", "`match` is a Rust keyword"),
            ("gen", "`gen` is a Rust keyword"),
            ("box", "`box` is a Rust keyword"),
            ("self", "`self` is a Rust keyword"),
            ("proc-macro", "`proc-macro` is one of Rust's own crates"),
            ("serge", "`serge` is a crate the project depends on"),
            ("orbic", "`orbic` is a crate the project depends on"),
            ("tokio", "`tokio` is a crate the project depends on"),
            (
                "wasm_bindgen",
                "`wasm_bindgen` is a crate the project depends on",
            ),
            ("build", "Cargo builds into a folder called `build`"),
            ("deps", "Cargo builds into a folder called `deps`"),
            ("1app", NAME_RULE),
        ] {
            assert_eq!(name_problem(bad).as_deref(), Some(why), "{bad}");
        }
        for k in KEYWORDS {
            assert_eq!(name_problem(k), Some(format!("`{k}` is a Rust keyword")));
        }
        // A monorepo's name names no package: only its shape counts. The
        // other templates, and one still to be chosen, take the full rule.
        for ok in ["MyCo", "serge", "build", "match", "hyve", "std"] {
            assert_eq!(project_name_problem(Some("monorepo"), ok), None, "{ok}");
            assert!(project_name_problem(None, ok).is_some(), "{ok}");
            assert!(
                project_name_problem(Some("serge-app"), ok).is_some(),
                "{ok}"
            );
        }
        for bad in ["", "1co", "my co", "my.co", "é", &"a".repeat(65)] {
            assert_eq!(
                project_name_problem(Some("monorepo"), bad).as_deref(),
                Some(PROJECT_RULE),
                "{bad}"
            );
        }
        assert_eq!(project_name_problem(Some("fullstack"), "notes"), None);
        // What a name in capitals is offered instead.
        assert_eq!(lowercase_name("MyCo").as_deref(), Some("my-co"));
        assert_eq!(lowercase_name("Match"), None);
        assert_eq!(lowercase_name("notes"), None);
    }

    /// A write into a folder that is already there takes back what it did
    /// when a file cannot be written: nothing half-made is left.
    #[cfg(unix)]
    #[test]
    fn a_failed_write_into_a_folder_leaves_it_as_it_was() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        std::fs::write(d.join("README.md"), "mine").unwrap();
        std::fs::create_dir(d.join("src")).unwrap();
        std::fs::set_permissions(d.join("src"), std::fs::Permissions::from_mode(0o555)).unwrap();
        let files: Vec<(String, String)> = [
            ("Cargo.toml", "[package]"),
            ("README.md", "theirs"),
            ("docs/a/b.md", "deep"),
            ("src/main.rs", "fn main() {}"),
            ("tests/t.rs", ""),
        ]
        .iter()
        .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
        .collect();
        let err = write(d, &files, true).unwrap_err();
        std::fs::set_permissions(d.join("src"), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied, "{err}");
        let mut left: Vec<String> = std::fs::read_dir(d)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["README.md", "src"], "new files and folders are gone");
        assert_eq!(
            std::fs::read_to_string(d.join("README.md")).unwrap(),
            "mine"
        );
        assert_eq!(std::fs::read_dir(d.join("src")).unwrap().count(), 0);
    }
}
