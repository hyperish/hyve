//! The Cargo workspace `hyve` works on, from `cargo metadata`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use hyve_core::Value;
use hyve_serde::from_json;

use crate::Fail;

/// Frameworks whose stages `hyve` calls through `hyve-<framework>`, in order.
const FRAMEWORKS: [&str; 2] = ["orbic", "serge"];

/// The packages whose locked version decides which tool to use: the
/// frameworks, and `wasm-bindgen`, whose program must be the same version.
const LOCKED: [&str; 3] = ["orbic", "serge", "wasm-bindgen"];

/// How `Cargo.lock` names a package that comes from crates.io.
const CRATES_IO: &str = "registry+https://github.com/rust-lang/crates.io-index";

/// A framework (or `wasm-bindgen`) as `Cargo.lock` has it.
pub(crate) struct Locked {
    pub(crate) name: String,
    pub(crate) version: String,
    pub(crate) from_crates_io: bool,
}

/// A framework's stage program.
pub(crate) struct Tool {
    /// `hyve-<framework>`.
    pub(crate) name: String,
    /// What to run: that name, for `PATH` to resolve, or the file in the
    /// folder `hyve` keeps for itself.
    pub(crate) program: PathBuf,
}

/// Where a framework's stage program is, or where `hyve` would install it.
pub(crate) enum Found {
    /// There, at the workspace's version, with its stages.
    Ready { tool: Tool, stages: Vec<String> },
    /// Missing; `hyve dev` may install it into `root`.
    Install {
        framework: &'static str,
        exe: String,
        root: PathBuf,
        program: PathBuf,
        version: String,
        /// What the one on `PATH` is, when it is another version.
        on_path: Option<String>,
    },
}

/// What asking a stage program for its stages gave.
pub(crate) enum Listing {
    Missing(std::io::Error),
    Failed,
    Stages {
        /// The framework version the program was built for.
        version: String,
        stages: Vec<String>,
    },
}

impl Listing {
    /// Why this is not a `framework` tool at `version`, after "`<exe>` there".
    pub(crate) fn problem(&self, framework: &str, version: &str) -> String {
        match self {
            Listing::Missing(e) => format!("could not be run: {e}"),
            Listing::Failed => "did not list its stages".into(),
            Listing::Stages { version: other, .. } => {
                format!("is {framework} {other}, not {version}")
            }
        }
    }
}

/// A server a member declares in `[package.metadata.orbic.server]`
/// (`orbic/docs/01-dx-and-dsl.md` §3) with `features`.
struct Server {
    package: String,
    /// The member's directory.
    dir: PathBuf,
    manifest: PathBuf,
    /// `bin`, when the declaration names the executable.
    bin: Option<String>,
    /// The member's executables.
    bins: Vec<String>,
    /// The declared features, qualified with the package name.
    features: Vec<String>,
    /// `default-features`: whether the package's default features are on.
    /// The fullstack template turns them off, so that its server does not
    /// compile the UI's (serge).
    default_features: bool,
}

impl Server {
    /// The server's executable, chosen as `hyve-orbic dev` chooses it: the
    /// one `bin` names, else the package's only executable, else the one
    /// named after the package.
    fn bin(&self) -> Result<&str, Fail> {
        let name = &self.package;
        match &self.bin {
            Some(bin) if self.bins.contains(bin) => Ok(bin),
            Some(bin) => Err(Fail::Failed(
                format!(
                    "`{name}` declares the server executable `{bin}`, but its executables are: {}",
                    self.bins.join(", ")
                ),
                None,
            )),
            None => match self.bins.as_slice() {
                [one] => Ok(one),
                bins if bins.contains(name) => Ok(name),
                [] => Err(Fail::Failed(
                    format!("`{name}` declares a server but has no executable"),
                    None,
                )),
                _ => Err(Fail::Failed(
                    format!("`{name}` declares a server and has several executables"),
                    Some("name it: [package.metadata.orbic.server] bin = \"<executable>\"".into()),
                )),
            },
        }
    }
}

pub(crate) struct MobileApp {
    has_widgets: bool,
    platform: &'static str,
    pub name: String,
    pub dir: PathBuf,
    pub settings: Value,
}

/// A workspace member as `hyve dev`, `hyve add` and `hyve remove` see it,
/// from `cargo metadata --no-deps`.
#[derive(Debug, Clone, Default)]
pub(crate) struct Member {
    /// The package name.
    pub(crate) name: String,
    /// The folder holding its `Cargo.toml`.
    pub(crate) dir: PathBuf,
    /// `[package.metadata.serge] web`, when written.
    pub(crate) web: Option<bool>,
    /// `[package.metadata.serge] desktop`, when written.
    pub(crate) desktop: Option<bool>,
    /// `[package.metadata.orbic.server]`, when declared.
    pub(crate) server: Option<ServerDecl>,
    /// `[package.metadata.hyve] dev-port`: where `hyve dev` serves its page.
    pub(crate) dev_port: Option<u16>,
    /// `[package.metadata.hyve] server-port`: where its server listens under
    /// `hyve dev`.
    pub(crate) server_port: Option<u16>,
    /// `[package.metadata.hyve] api-server`: the server package its `/v1`
    /// reaches.
    pub(crate) api_server: Option<String>,
    /// Folders of its path dependencies (normal, dev and build).
    pub(crate) path_deps: Vec<PathBuf>,
    /// Binary targets that build without extra features (with the default
    /// ones).
    pub(crate) plain_bins: Vec<String>,
}

/// A declared orbic server: `[package.metadata.orbic.server]`.
#[derive(Debug, Clone, Default)]
pub(crate) struct ServerDecl {
    /// `bin`: the binary `hyve-orbic dev` builds and runs.
    pub(crate) bin: Option<String>,
}

impl Member {
    /// Whether it is a UI app `hyve dev` starts: `web` or `desktop` is true.
    pub(crate) fn is_ui(&self) -> bool {
        self.web == Some(true) || self.desktop == Some(true)
    }
}

pub(crate) struct Workspace {
    root: PathBuf,
    /// Every member, in `cargo metadata` order (which is not sorted).
    pub(crate) members: Vec<Member>,
    /// Whether the root `Cargo.toml` has no package of its own (a virtual
    /// manifest, as a monorepo's).
    pub(crate) virtual_root: bool,
    pub(crate) api_schema: Option<Value>,
    /// Frameworks some member depends on directly.
    frameworks: Vec<&'static str>,
    /// The orbic servers members declare with features.
    servers: Vec<Server>,
    mobile_apps: Vec<MobileApp>,
    pub target_dir: PathBuf,
}

/// Why there is no [`Workspace`] here.
pub(crate) enum NotFound {
    /// `cargo metadata` ran and refused: what it wrote on standard error.
    Refused(String),
    /// Anything else, said in full.
    Failed(Fail),
}

impl Workspace {
    /// The workspace enclosing the working directory.
    pub(crate) fn find() -> Result<Self, Fail> {
        Self::find_or_refusal().map_err(|e| match e {
            // No Cargo.toml here or above: the place is wrong.
            NotFound::Refused(stderr) if stderr.contains("could not find `Cargo.toml`") => {
                Fail::Failed(
                    format!("no Cargo workspace here: {}", cargo_error(&stderr)),
                    Some("run `hyve` inside a Cargo workspace (a directory with Cargo.toml, or below one)".into()),
                )
            }
            // There is one, and Cargo cannot read it (a manifest half
            // edited, a member whose folder is gone): say what Cargo names.
            NotFound::Refused(stderr) => Fail::Failed(
                format!("Cargo could not read the workspace: {}", cargo_error(&stderr)),
                Some("fix what it names, then run the command again".into()),
            ),
            NotFound::Failed(fail) => fail,
        })
    }

    /// [`Workspace::find`], with all Cargo said when it refuses, for a
    /// caller that tells why from the files (`hyve add`, `hyve remove`).
    pub(crate) fn find_or_refusal() -> Result<Self, NotFound> {
        let out = Command::new(cargo())
            .args(["metadata", "--format-version", "1", "--no-deps"])
            .output()
            .map_err(|e| {
                NotFound::Failed(Fail::Failed(
                    format!("could not run cargo: {e}"),
                    Some("install Rust with rustup: https://rustup.rs".into()),
                ))
            })?;
        if !out.status.success() {
            return Err(NotFound::Refused(
                String::from_utf8_lossy(&out.stderr).into_owned(),
            ));
        }
        let unexpected = |why: String| {
            NotFound::Failed(Fail::Failed(
                format!("unexpected `cargo metadata` output: {why}"),
                None,
            ))
        };
        let text = String::from_utf8_lossy(&out.stdout);
        let meta = from_json::<Value>(&text).map_err(|e| unexpected(e.to_string()))?;
        let root = match meta.get("workspace_root") {
            Some(Value::String(s)) => PathBuf::from(s),
            _ => return Err(unexpected("no workspace_root".into())),
        };
        let mut frameworks = Vec::new();
        let mut servers = Vec::new();
        let mut mobile_apps = Vec::new();
        let mut members = Vec::new();
        let mut virtual_root = true;
        if let Some(Value::List(packages)) = meta.get("packages") {
            for p in packages {
                if let Some(member) = member(p) {
                    if member.dir == root {
                        virtual_root = false;
                    }
                    members.push(member);
                }
                if let (Some(Value::String(name)), Some(Value::String(manifest))) =
                    (p.get("name"), p.get("manifest_path"))
                {
                    for platform in ["android", "ios"] {
                        if let (Some(settings @ Value::Map(_)), Some(dir)) = (
                            p.get("metadata").and_then(|m| m.get(platform)),
                            Path::new(manifest).parent(),
                        ) {
                            mobile_apps.push(MobileApp {
                                has_widgets: p
                                    .get("metadata")
                                    .and_then(|m| m.get("serge"))
                                    .and_then(|s| s.get("widgets"))
                                    .is_some(),
                                platform,
                                name: name.clone(),
                                dir: dir.into(),
                                settings: settings.clone(),
                            });
                        }
                    }
                }
                if let Some(server) = declared_server(p).map_err(NotFound::Failed)? {
                    servers.push(server);
                }
                if let Some(Value::List(deps)) = p.get("dependencies") {
                    for d in deps {
                        if let Some(Value::String(name)) = d.get("name") {
                            if let Some(f) = FRAMEWORKS.iter().find(|f| *f == name) {
                                if !frameworks.contains(f) {
                                    frameworks.push(*f);
                                }
                            }
                        }
                    }
                }
            }
        }
        frameworks.sort_by_key(|f| FRAMEWORKS.iter().position(|x| x == f));
        let target_dir = match meta.get("target_directory") {
            Some(Value::String(dir)) => PathBuf::from(dir),
            _ => root.join("target"),
        };
        Ok(Workspace {
            target_dir,
            members,
            virtual_root,
            root,
            api_schema: meta
                .get("metadata")
                .and_then(|m| m.get("hyve"))
                .and_then(|m| m.get("api"))
                .cloned(),
            frameworks,
            servers,
            mobile_apps,
        })
    }

    /// Whether a member depends on `orbic` or `serge` directly.
    pub(crate) fn uses_frameworks(&self) -> bool {
        !self.frameworks.is_empty()
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// `cargo <subcommand>` run in the workspace root.
    pub(crate) fn cargo(&self, subcommand: &str) -> Command {
        let mut cmd = Command::new(cargo());
        cmd.arg(subcommand).current_dir(&self.root);
        cmd
    }

    /// Resolves Cargo package names, globs and package ID specifications.
    pub(crate) fn selected_roots(&self, packages: &[String]) -> Result<Option<String>, Fail> {
        if packages.is_empty() {
            Ok(None)
        } else {
            let mut tree = self.cargo("tree");
            crate::select(&mut tree, packages);
            let out = tree
                .args([
                    "--depth", "0", "--prefix", "none", "--format", "{p}", "--color", "never",
                ])
                .stderr(Stdio::inherit())
                .output()
                .map_err(|e| Fail::Failed(format!("could not run cargo: {e}"), None))?;
            if !out.status.success() {
                return Err(Fail::Child(out.status.code()));
            }
            Ok(Some(String::from_utf8_lossy(&out.stdout).into_owned()))
        }
    }

    /// Mobile targets explicitly declared by selected application members.
    pub(crate) fn mobile_packages(
        &self,
        platform: &str,
        roots: Option<&str>,
    ) -> Result<Vec<&MobileApp>, Fail> {
        let available = self
            .mobile_apps
            .iter()
            .filter(|app| app.platform == platform);
        let apps: Vec<_> =
            match roots {
                Some(roots) => roots
                    .lines()
                    .filter_map(|line| line.split_whitespace().next())
                    .map(|name| {
                        available.clone().find(|app| app.name == name).ok_or_else(|| Fail::Failed(
                    format!("{name} has no {platform} application metadata"),
                    Some(format!("add [package.metadata.{platform}] to the application manifest")),
                ))
                    })
                    .collect::<Result<_, _>>()?,
                None => available.collect(),
            };
        if apps.is_empty() {
            return Err(Fail::Failed(
                format!("no {platform} application selected"),
                Some(format!(
                    "select an app declaring [package.metadata.{platform}]"
                )),
            ));
        }
        Ok(apps)
    }

    /// Features for the declared servers among the packages under test.
    pub(crate) fn test_features(&self, packages: &[String]) -> Result<Vec<&str>, Fail> {
        let roots = if self.servers.is_empty() {
            None
        } else {
            self.selected_roots(packages)?
        };
        Ok(self
            .selected_servers(roots.as_deref())
            .into_iter()
            .flat_map(|server| server.features.iter().map(String::as_str))
            .collect())
    }

    /// Builds each declared server among the selected packages
    /// ([`Workspace::selected_roots`]) with its features, one `cargo build`
    /// each. The workspace's own build cannot: there the features would also
    /// reach the package's other executables (the desktop app), and without
    /// them a server that requires them is not built. A server declared with
    /// `default-features = false` is built without the package's defaults
    /// (`--no-default-features`), as `hyve-orbic dev` builds it.
    pub(crate) fn build_servers(&self, roots: Option<&str>, debug: bool) -> Result<(), Fail> {
        for server in self.selected_servers(roots) {
            let mut cmd = self.cargo("build");
            cmd.arg("--manifest-path")
                .arg(&server.manifest)
                .args(["--bin", server.bin()?]);
            if !server.features.is_empty() {
                cmd.arg("--features").arg(server.features.join(","));
            }
            if !server.default_features {
                cmd.arg("--no-default-features");
            }
            if !debug {
                cmd.arg("--release");
            }
            crate::run_cargo(cmd)?;
        }
        Ok(())
    }

    /// The declared servers of the selected packages (all without `roots`).
    fn selected_servers(&self, roots: Option<&str>) -> Vec<&Server> {
        self.servers
            .iter()
            .filter(|server| {
                // Cargo prints a path package's directory in parentheses. A
                // dependency can share the member's name and version.
                let source = format!(" ({})", server.dir.display());
                roots.is_none_or(|roots| roots.lines().any(|line| line.ends_with(&source)))
            })
            .collect()
    }

    /// Runs `stage` of every framework the workspace uses that provides it,
    /// `orbic` before `serge` (`docs/01-dx-and-dsl.md` §2, 프레임워크 단계
    /// 호출): `hyve-<framework> stages` says the executable's version (first
    /// line) and its stages (one per line); the version must equal the
    /// framework's in the workspace's `Cargo.lock`.
    pub(crate) fn widget_sources(&self, app: &MobileApp) -> Result<Option<PathBuf>, Fail> {
        if !app.has_widgets {
            return Ok(None);
        }
        let providers = self.tools_for("widgets")?;
        let [tool] = providers.as_slice() else {
            return Err(Fail::Failed(
                "this app's widgets require a matching hyve-serge with widget generation".into(),
                None,
            ));
        };
        let out = self
            .stage(tool, false)
            .args(["widgets", "-p", &app.name])
            .stderr(Stdio::inherit())
            .output()
            .map_err(|e| Fail::Failed(e.to_string(), None))?;
        if !out.status.success() {
            return Err(Fail::Child(out.status.code()));
        }
        match from_json::<Value>(&String::from_utf8_lossy(&out.stdout)) {
            Ok(Value::String(s)) if Path::new(&s).is_dir() => Ok(Some(s.into())),
            _ => Err(Fail::Failed(
                format!("no generated widget sources for {}", app.name),
                None,
            )),
        }
    }

    /// Runs `stage` in every framework tool that provides it (orbic, then
    /// serge); returns how many ran it.
    pub(crate) fn run_stages(&self, stage: &str, args: &[&str]) -> Result<usize, Fail> {
        self.run_stages_with(stage, args, &[])
    }

    /// [`Workspace::run_stages`], with `env` added to each tool's
    /// environment.
    pub(crate) fn run_stages_with(
        &self,
        stage: &str,
        args: &[&str],
        env: &[(&str, String)],
    ) -> Result<usize, Fail> {
        let tools = self.tools_for(stage)?;
        for tool in &tools {
            let exe = &tool.name;
            let status = self
                .stage(tool, false)
                .arg(stage)
                .args(args)
                .envs(env.iter().map(|(k, v)| (*k, v.as_str())))
                .status()
                .map_err(|e| Fail::Failed(format!("`{exe}` could not be run: {e}"), None))?;
            if !status.success() {
                return Err(Fail::Child(status.code()));
            }
        }
        Ok(tools.len())
    }

    /// What to call the workspace on the screen: its folder's name.
    pub(crate) fn name(&self) -> String {
        self.root
            .file_name()
            .map_or_else(|| "workspace".into(), |n| n.to_string_lossy().into_owned())
    }

    /// The frameworks some member depends on, orbic before serge.
    pub(crate) fn frameworks(&self) -> &[&'static str] {
        &self.frameworks
    }

    /// The UI platforms (`ios`, `android`) `name` declares.
    pub(crate) fn mobile_platforms(&self, name: &str) -> Vec<&'static str> {
        self.mobile_apps
            .iter()
            .filter(|app| app.name == name)
            .map(|app| app.platform)
            .collect()
    }

    /// A framework tool's command, run in the workspace root and told where
    /// the tools `hyve` keeps for itself are, and whether it may add to them.
    pub(crate) fn stage(&self, tool: &Tool, install: bool) -> Command {
        let mut cmd = Command::new(&tool.program);
        cmd.current_dir(&self.root);
        cmd.env_remove("HYVE_TOOLS")
            .env_remove("HYVE_TOOLS_INSTALL");
        if let Some(dir) = tools_dir() {
            cmd.env("HYVE_TOOLS", dir);
            if install {
                cmd.env("HYVE_TOOLS_INSTALL", "1");
            }
        }
        cmd
    }

    /// The framework tools that provide `stage` (orbic, then serge), after
    /// checking each one's version against the workspace's `Cargo.lock`.
    fn tools_for(&self, stage: &str) -> Result<Vec<Tool>, Fail> {
        let mut tools = Vec::new();
        if self.frameworks.is_empty() {
            return Ok(tools);
        }
        let locked = self.locked_versions()?;
        for framework in &self.frameworks {
            match self.find_tool(framework, &locked, false)? {
                Found::Ready { tool, stages } => {
                    if offers(&tool, &stages, stage)? {
                        tools.push(tool);
                    }
                }
                Found::Install { .. } => unreachable!("nothing is installed here"),
            }
        }
        Ok(tools)
    }

    /// Where `framework`'s stage program is, at the version `locked` has.
    ///
    /// A tool is looked for on `PATH`, then in the folder `hyve` keeps for
    /// itself. With `install`, one that is in neither, for a framework from
    /// crates.io, is to be installed into that folder; otherwise it is an
    /// error that says how to install it.
    pub(crate) fn find_tool(
        &self,
        framework: &'static str,
        locked: &[Locked],
        install: bool,
    ) -> Result<Found, Fail> {
        let exe = format!("hyve-{framework}");
        let locked = locked.iter().find(|l| l.name == framework);
        let want = locked.map(|l| l.version.as_str());
        let hint = format!(
            "install it: `cargo install {framework}-cli{}`",
            want.map(|v| format!(" --version {v}")).unwrap_or_default()
        );
        let on_path = self.listing(Path::new(&exe));
        let fits = |found: &Listing| match (found, want) {
            (Listing::Stages { version, .. }, Some(want)) => version == want,
            (Listing::Stages { .. }, None) => true,
            _ => false,
        };
        let (program, listing) = if fits(&on_path) {
            (PathBuf::from(&exe), on_path)
        } else {
            // Only a framework from crates.io has a tool that `cargo
            // install` gives at the same version.
            let kept = locked
                .filter(|l| l.from_crates_io)
                .zip(tools_dir())
                .map(|(l, dir)| dir.join(format!("{framework}-cli-{}", l.version)));
            let kept_program = kept.as_ref().map(|root| {
                root.join("bin")
                    .join(format!("{exe}{}", std::env::consts::EXE_SUFFIX))
            });
            let in_folder = kept_program.as_deref().map(|program| self.listing(program));
            match (kept, kept_program, in_folder) {
                (_, Some(program), Some(found)) if fits(&found) => (program, found),
                (Some(root), Some(program), _) if install => {
                    return Ok(Found::Install {
                        framework,
                        exe,
                        root,
                        program,
                        version: want.unwrap_or_default().to_owned(),
                        on_path: match on_path {
                            Listing::Stages { version, .. } => Some(version),
                            _ => None,
                        },
                    });
                }
                _ => {
                    return Err(match on_path {
                        Listing::Missing(e) => {
                            Fail::Failed(format!("`{exe}` could not be run: {e}"), Some(hint))
                        }
                        Listing::Failed => {
                            Fail::Failed(format!("`{exe} stages` failed"), Some(hint))
                        }
                        Listing::Stages { version, .. } => Fail::Failed(
                            format!(
                                "`{exe}` is {framework} {version}, but this workspace uses {framework} {}",
                                want.unwrap_or_default()
                            ),
                            Some(hint),
                        ),
                    });
                }
            }
        };
        let Listing::Stages { stages, .. } = listing else {
            unreachable!("a listing that fits has stages");
        };
        Ok(Found::Ready {
            tool: Tool { name: exe, program },
            stages,
        })
    }

    /// What `<program> stages` says.
    fn listing(&self, program: &Path) -> Listing {
        listing(&self.root, program)
    }

    /// `(name, version)` of the frameworks in `Cargo.lock` (written by a full
    /// `cargo metadata` when missing).
    pub(crate) fn locked_versions(&self) -> Result<Vec<Locked>, Fail> {
        let lock = self.root.join("Cargo.lock");
        if !lock.exists() {
            let out = self
                .cargo("metadata")
                .args(["--format-version", "1"])
                .output()
                .map_err(|e| Fail::Failed(format!("could not run cargo: {e}"), None))?;
            if !out.status.success() {
                let mut message = "`cargo metadata` could not resolve the workspace".to_owned();
                let said = cargo_says(&String::from_utf8_lossy(&out.stderr));
                if !said.is_empty() {
                    message.push('\n');
                    message.push_str(&said);
                }
                return Err(Fail::Failed(message, None));
            }
        }
        let text = std::fs::read_to_string(&lock)
            .map_err(|e| Fail::Failed(format!("could not read Cargo.lock: {e}"), None))?;
        let mut found = Vec::new();
        for block in text.split("[[package]]").skip(1) {
            let field = |key: &str| {
                block.lines().find_map(|l| {
                    let (k, v) = l.split_once('=')?;
                    (k.trim() == key).then(|| v.trim().trim_matches('"').to_owned())
                })
            };
            if let (Some(name), Some(version)) = (field("name"), field("version")) {
                if LOCKED.contains(&name.as_str()) {
                    found.push(Locked {
                        name,
                        version,
                        from_crates_io: field("source").as_deref() == Some(CRATES_IO),
                    });
                }
            }
        }
        Ok(found)
    }
}

#[cfg(test)]
impl Workspace {
    /// A workspace at `root` with no members that builds in `target_dir`,
    /// as `cargo metadata` would say: for the tests of what `hyve` starts.
    pub(crate) fn bare(root: &Path, target_dir: &Path) -> Workspace {
        Workspace {
            root: root.into(),
            members: Vec::new(),
            virtual_root: true,
            api_schema: None,
            frameworks: Vec::new(),
            servers: Vec::new(),
            mobile_apps: Vec::new(),
            target_dir: target_dir.into(),
        }
    }
}

/// What `<program> stages`, run in `root`, says.
pub(crate) fn listing(root: &Path, program: &Path) -> Listing {
    stages_of(Command::new(program).current_dir(root))
}

/// [`listing`] for a program `hyve` has just downloaded, in a process group
/// of its own as the download was: a Ctrl-C meant for `hyve` must not make
/// it look like a program that does not run.
pub(crate) fn listing_alone(root: &Path, program: &Path) -> Listing {
    stages_of(crate::prebuilt::own_group(
        Command::new(program).current_dir(root),
    ))
}

fn stages_of(cmd: &mut Command) -> Listing {
    let out = match cmd.arg("stages").output() {
        Ok(out) => out,
        Err(e) => return Listing::Missing(e),
    };
    if !out.status.success() {
        return Listing::Failed;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    Listing::Stages {
        version: lines.next().unwrap_or_default().to_owned(),
        stages: lines.map(str::to_owned).collect(),
    }
}

/// `tool` when its `stages` offer `stage`. A tool that offers `preview`
/// but not `dev` is from before the rename, and would start half the app.
pub(crate) fn offers(tool: &Tool, stages: &[String], stage: &str) -> Result<bool, Fail> {
    if stages.iter().any(|l| l == stage) {
        return Ok(true);
    }
    if stage == "dev" && stages.iter().any(|l| l == "preview") {
        let framework = tool.name.trim_start_matches("hyve-");
        return Err(Fail::Failed(
            format!("`{}` still advertises the old `preview` stage", tool.name),
            Some(format!(
                "update `{framework}-cli` and the workspace's `{framework}` dependency together for `hyve dev`"
            )),
        ));
    }
    Ok(false)
}

/// A package of `cargo metadata --no-deps` as a [`Member`].
fn member(p: &Value) -> Option<Member> {
    let (Value::String(name), Value::String(manifest)) = (p.get("name")?, p.get("manifest_path")?)
    else {
        return None;
    };
    let dir = Path::new(manifest).parent()?.to_path_buf();
    let meta = p.get("metadata");
    let flag =
        |table: &str, key: &str| match meta.and_then(|m| m.get(table)).and_then(|t| t.get(key)) {
            Some(Value::Bool(b)) => Some(*b),
            _ => None,
        };
    let hyve = meta.and_then(|m| m.get("hyve"));
    let port = |key: &str| match hyve.and_then(|h| h.get(key)) {
        Some(Value::Int(n)) => u16::try_from(*n).ok(),
        Some(Value::UInt(n)) => u16::try_from(*n).ok(),
        _ => None,
    };
    let server = meta
        .and_then(|m| m.get("orbic"))
        .and_then(|o| o.get("server"))
        .filter(|s| matches!(s, Value::Map(_)))
        .map(|s| ServerDecl {
            bin: match s.get("bin") {
                Some(Value::String(b)) => Some(b.clone()),
                _ => None,
            },
        });
    let mut path_deps = Vec::new();
    if let Some(Value::List(deps)) = p.get("dependencies") {
        for d in deps {
            if let Some(Value::String(path)) = d.get("path") {
                path_deps.push(PathBuf::from(path));
            }
        }
    }
    let mut plain_bins = Vec::new();
    let defaults = default_features(p);
    if let Some(Value::List(targets)) = p.get("targets") {
        for t in targets {
            let is_bin = matches!(t.get("kind"), Some(Value::List(k)) if k.iter().any(|k| matches!(k, Value::String(k) if k == "bin")));
            // A binary that requires only features on by default (the
            // fullstack app's window requires `ui`) builds as it is.
            let needs_features = matches!(t.get("required-features"), Some(Value::List(f))
                if f.iter().any(|f| !matches!(f, Value::String(f) if defaults.contains(f))));
            if let (true, false, Some(Value::String(bin))) = (is_bin, needs_features, t.get("name"))
            {
                plain_bins.push(bin.clone());
            }
        }
    }
    Some(Member {
        name: name.clone(),
        dir,
        web: flag("serge", "web"),
        desktop: flag("serge", "desktop"),
        server,
        dev_port: port("dev-port"),
        server_port: port("server-port"),
        api_server: match hyve.and_then(|h| h.get("api-server")) {
            Some(Value::String(s)) => Some(s.clone()),
            _ => None,
        },
        path_deps,
        plain_bins,
    })
}

/// The features `package` turns on by default: `default`, and what those
/// turn on in turn. `dep:x` and `x/y` name dependencies, not features.
fn default_features(package: &Value) -> Vec<String> {
    let features = package.get("features");
    let mut on: Vec<String> = Vec::new();
    let mut next = vec!["default".to_owned()];
    while let Some(feature) = next.pop() {
        if on.contains(&feature) {
            continue;
        }
        if let Some(Value::List(implied)) = features.and_then(|f| f.get(&feature)) {
            next.extend(implied.iter().filter_map(|f| match f {
                Value::String(f) if !f.contains(':') && !f.contains('/') => Some(f.clone()),
                _ => None,
            }));
        }
        on.push(feature);
    }
    on
}

/// The server `package` declares, when it declares one that needs a build
/// of its own: with features, or without the default ones. A
/// `default-features` that is not `true` or `false` is an error, and so is
/// `default_features`, as in `hyve-orbic`.
fn declared_server(package: &Value) -> Result<Option<Server>, Fail> {
    let Some(declared) = package
        .get("metadata")
        .and_then(|m| m.get("orbic"))
        .and_then(|o| o.get("server"))
    else {
        return Ok(None);
    };
    let (Some(Value::String(name)), Some(Value::String(manifest))) =
        (package.get("name"), package.get("manifest_path"))
    else {
        return Ok(None);
    };
    // Cargo's spelling, though `cache_features` beside it has an
    // underscore. Ignored, the underscore one would have `hyve build`
    // compile the UI into the server while `hyve-orbic dev` refuses it.
    if declared.get("default_features").is_some() {
        return Err(Fail::Failed(
            format!("`{name}` declares `default_features`; the key is `default-features`"),
            None,
        ));
    }
    let default_features = match declared.get("default-features") {
        None => true,
        Some(Value::Bool(on)) => *on,
        Some(_) => {
            return Err(Fail::Failed(
                format!(
                    "`{name}`'s `[package.metadata.orbic.server] default-features` must be `true` or `false`"
                ),
                None,
            ));
        }
    };
    let features = match declared.get("features") {
        Some(Value::List(features)) => features.as_slice(),
        _ => &[],
    };
    let features: Vec<_> = features
        .iter()
        .filter_map(|feature| match feature {
            Value::String(f) if f.contains('/') => Some(f.clone()),
            Value::String(f) => Some(format!("{name}/{f}")),
            _ => None,
        })
        .collect();
    let bins = match package.get("targets") {
        Some(Value::List(targets)) => targets
            .iter()
            .filter(|t| {
                matches!(t.get("kind"), Some(Value::List(kinds))
                    if kinds.iter().any(|k| matches!(k, Value::String(k) if k == "bin")))
            })
            .filter_map(|t| match t.get("name") {
                Some(Value::String(bin)) => Some(bin.clone()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    let bin = match declared.get("bin") {
        Some(Value::String(bin)) => Some(bin.clone()),
        _ => None,
    };
    let Some(dir) = Path::new(manifest).parent() else {
        return Ok(None);
    };
    Ok((!features.is_empty() || !default_features).then(|| Server {
        package: name.clone(),
        dir: dir.to_owned(),
        manifest: manifest.into(),
        bin,
        bins,
        features,
        default_features,
    }))
}

/// The folder for tools `hyve` installs for its own use, one folder per
/// package and version: `hyve-tools` in Cargo's home. Nothing in it is on
/// `PATH`, so a tool the user installed is never replaced.
pub(crate) fn tools_dir() -> Option<PathBuf> {
    let home = match std::env::var_os("CARGO_HOME").filter(|home| !home.is_empty()) {
        Some(home) => std::path::absolute(home).ok()?,
        None => {
            let user = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
            let user = std::env::var_os(user).filter(|home| !home.is_empty())?;
            Path::new(&user).join(".cargo")
        }
    };
    Some(home.join("hyve-tools"))
}

/// `PATH` with `folder` in front. Cargo warns that the folder it installs
/// into is not on `PATH`; here that is intended, so the install is given a
/// `PATH` that has it.
pub(crate) fn path_with(folder: &Path) -> OsString {
    let rest = std::env::var_os("PATH").unwrap_or_default();
    let folders = std::iter::once(folder.to_path_buf()).chain(std::env::split_paths(&rest));
    std::env::join_paths(folders).unwrap_or(rest)
}

/// The `cargo` that runs `hyve`'s commands: `$CARGO` when set (inside a
/// Cargo invocation), otherwise `cargo` from `PATH`.
pub(crate) fn cargo() -> OsString {
    std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into())
}

/// Cargo's first error on one line: what failed and what it was caused by,
/// or, for an error in a file, which file and the line it quotes. Cargo's
/// line number is left out: it counts the lines of a text hyve may have put
/// back since.
pub(crate) fn cargo_error(stderr: &str) -> String {
    // `CARGO_TERM_COLOR=always` (as CI sets it) colours `error`.
    let plain = console::strip_ansi_codes(stderr);
    let lines: Vec<&str> = plain
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    // An error starts `error:` (or `error[E…]:`); a cause in its chain can
    // start with the word too (`error inheriting …`) and belongs to it.
    let is_error = |l: &&str| l.starts_with("error:") || l.starts_with("error[");
    let Some(start) = lines.iter().position(is_error) else {
        return "`cargo metadata` failed".into();
    };
    let first = lines[start]
        .trim_start_matches("error:")
        .trim()
        .trim_end_matches(':');
    // The error's own lines, up to the next error.
    let rest = &lines[start + 1..];
    let own = rest
        .iter()
        .position(is_error)
        .map_or(rest, |end| &rest[..end]);
    // Cargo quotes a file in a frame: `--> Cargo.toml:31:25`, `|`,
    // `31 | <the line>`, `| ^^^^`.
    fn quoted(l: &str) -> Option<&str> {
        let (n, text) = l.split_once('|')?;
        let n = n.trim();
        (!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).then(|| text.trim())
    }
    let frame = |l: &str| l.starts_with("-->") || l.starts_with('|') || quoted(l).is_some();
    // The last two causes of the chain: the last alone can leave out what
    // it is about (`No such file or directory` without the file, `was not
    // defined` without the dependency).
    let causes: Vec<&str> = own
        .split(|l| *l == "Caused by:")
        .skip(1)
        .filter_map(|cause| cause.iter().rev().find(|l| !frame(l)).copied())
        .collect();
    if !causes.is_empty() {
        let from = causes.len().saturating_sub(2);
        return format!("{first}: {}", causes[from..].join(": "));
    }
    let file = own
        .first()
        .and_then(|l| l.strip_prefix("-->"))
        .and_then(|at| at.trim().rsplitn(3, ':').nth(2));
    let line = own.iter().find_map(|l| quoted(l)).filter(|l| !l.is_empty());
    match (file, line) {
        (Some(file), Some(line)) => format!("{first} in {file}: `{line}`"),
        _ => first.to_owned(),
    }
}

/// All Cargo said from its first error on, for a failure whose reason can
/// be on any line under it: a resolver error gives it there, with no
/// `Caused by:` (`version 1.0.229 is yanked`), where [`cargo_error`] keeps
/// only the error's own line. Cargo's progress before the error
/// (`Updating crates.io index`) is left out, and so is the first
/// `error: `, which the message that carries this says.
pub(crate) fn cargo_says(stderr: &str) -> String {
    // `CARGO_TERM_COLOR=always` (as CI sets it) colours `error`.
    let plain = console::strip_ansi_codes(stderr);
    let lines: Vec<&str> = plain.lines().collect();
    let start = lines
        .iter()
        .position(|l| l.starts_with("error:") || l.starts_with("error["))
        .unwrap_or(0);
    let said = lines[start..].join("\n");
    let said = said.trim();
    said.strip_prefix("error:")
        .map_or(said, str::trim_start)
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package(json: &str) -> Value {
        from_json::<Value>(json).unwrap_or_else(|e| panic!("{e}"))
    }

    /// A binary that requires only features on by default (the fullstack
    /// app's window requires `ui`, which `default` turns on) builds as it
    /// is; one that requires the server's feature does not.
    #[test]
    fn a_bin_whose_features_are_on_by_default_is_plain() {
        let p = package(
            r#"{"name":"app","manifest_path":"/w/app/Cargo.toml",
            "features":{"default":["gui"],"gui":["ui","serge/web"],"ui":["dep:serge"],"server":["orbic/server"]},
            "targets":[
              {"kind":["bin"],"name":"app","required-features":["ui"]},
              {"kind":["bin"],"name":"app-server","required-features":["server"]},
              {"kind":["bin"],"name":"both","required-features":["ui","server"]},
              {"kind":["bin"],"name":"tool"},
              {"kind":["lib"],"name":"app"}]}"#,
        );
        let mut on = default_features(&p);
        on.sort();
        assert_eq!(on, ["default", "gui", "ui"]);
        let m = member(&p).unwrap_or_else(|| panic!("a member"));
        assert_eq!(m.plain_bins, ["app", "tool"]);
        // Without defaults, only a binary that requires nothing is plain.
        let p = package(
            r#"{"name":"app","manifest_path":"/w/app/Cargo.toml","features":{"ui":[]},
            "targets":[{"kind":["bin"],"name":"app","required-features":["ui"]}]}"#,
        );
        assert!(member(&p).is_some_and(|m| m.plain_bins.is_empty()));
    }

    /// `[package.metadata.orbic.server] default-features` says whether the
    /// server is built with the package's default features; anything but a
    /// boolean is an error that names the key, and `default_features` is
    /// one that names the right spelling (`hyve-orbic`'s words).
    #[test]
    fn a_server_may_leave_the_default_features_out() {
        let with = |features: &str, extra: &str| {
            package(&format!(
                r#"{{"name":"app","manifest_path":"/w/app/Cargo.toml",
                "targets":[{{"kind":["bin"],"name":"app-server"}}],
                "metadata":{{"orbic":{{"server":{{"bin":"app-server"{features}{extra}}}}}}}}}"#
            ))
        };
        let server = |p: &Value| declared_server(p).ok().flatten();
        let features = r#","features":["server"]"#;
        let s = server(&with(features, "")).unwrap_or_else(|| panic!("declared"));
        assert!(s.default_features);
        assert_eq!(s.features, ["app/server"]);
        let off = r#","default-features":false"#;
        let s = server(&with(features, off)).unwrap_or_else(|| panic!("declared"));
        assert!(!s.default_features);
        // A server without features is built by the workspace's build,
        // unless it leaves the default features out.
        assert!(server(&with("", "")).is_none());
        assert!(server(&with("", off)).is_some_and(|s| s.features.is_empty()));
        match declared_server(&with(features, r#","default-features":"no""#)) {
            Err(Fail::Failed(message, _)) => assert_eq!(
                message,
                "`app`'s `[package.metadata.orbic.server] default-features` must be `true` or `false`"
            ),
            _ => panic!("an error"),
        }
        // Even where no build of its own would follow (no features), and
        // beside a right `default-features`.
        for extra in [
            r#","default_features":false"#,
            r#","default_features":true"#,
            r#","default-features":false,"default_features":false"#,
        ] {
            for features in ["", features] {
                match declared_server(&with(features, extra)) {
                    Err(Fail::Failed(message, _)) => assert_eq!(
                        message,
                        "`app` declares `default_features`; the key is `default-features`"
                    ),
                    _ => panic!("an error for {features}{extra}"),
                }
            }
        }
    }

    /// A resolver error says why under its line, with no `Caused by:`:
    /// what Cargo 1.100 says of serde 1.0.229, yanked while serge pinned it.
    #[test]
    fn cargo_says_the_lines_under_the_error() {
        assert_eq!(
            cargo_says(
                "    Updating crates.io index\n\u{1b}[1m\u{1b}[91merror\u{1b}[0m\u{1b}[1m:\u{1b}[0m failed to select a version for the requirement `serde = \"=1.0.229\"`\n  version 1.0.229 is yanked\nlocation searched: crates.io index\nrequired by package `serge v0.1.4`\n"
            ),
            "failed to select a version for the requirement `serde = \"=1.0.229\"`\n  version 1.0.229 is yanked\nlocation searched: crates.io index\nrequired by package `serge v0.1.4`"
        );
        // No error line: all of it.
        assert_eq!(cargo_says("  something else\n"), "something else");
        assert_eq!(cargo_says(""), "");
    }

    /// When there is no Cargo.lock and Cargo cannot write one, the error
    /// says what Cargo said, not only that it failed.
    #[test]
    fn a_workspace_cargo_cannot_resolve_says_why() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let write = |path: &str, text: &str| {
            std::fs::write(dir.path().join(path), text).unwrap_or_else(|e| panic!("{e}"))
        };
        std::fs::create_dir(dir.path().join("src")).unwrap_or_else(|e| panic!("{e}"));
        write(
            "Cargo.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n\
             [dependencies]\nno-such-dep = { path = \"no-such-dep\" }\n\n[workspace]\n",
        );
        write("src/lib.rs", "");
        let ws = Workspace::bare(dir.path(), &dir.path().join("target"));
        let Err(Fail::Failed(message, _)) = ws.locked_versions() else {
            panic!("a missing path dependency resolved");
        };
        assert!(
            message.starts_with("`cargo metadata` could not resolve the workspace\n"),
            "{message}"
        );
        // Cargo's wording changes between versions; the dependency's name
        // is only in what Cargo said.
        assert!(message.contains("`no-such-dep`"), "{message}");
    }
}
