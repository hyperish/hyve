//! The Cargo workspace `hyve` works on, from `cargo metadata`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use hyve_core::Value;
use hyve_serde::from_json;

use crate::Fail;
use crate::prebuilt;
use crate::screen::Screen;

/// Frameworks whose stages `hyve` calls through `hyve-<framework>`, in order.
const FRAMEWORKS: [&str; 2] = ["orbic", "serge"];

/// The packages whose locked version decides which tool to use: the
/// frameworks, and `wasm-bindgen`, whose program must be the same version.
const LOCKED: [&str; 3] = ["orbic", "serge", "wasm-bindgen"];

/// How `Cargo.lock` names a package that comes from crates.io.
const CRATES_IO: &str = "registry+https://github.com/rust-lang/crates.io-index";

/// A framework (or `wasm-bindgen`) as `Cargo.lock` has it.
struct Locked {
    name: String,
    version: String,
    from_crates_io: bool,
}

/// A framework's stage program.
pub(crate) struct Tool {
    /// `hyve-<framework>`.
    name: String,
    /// What to run: that name, for `PATH` to resolve, or the file in the
    /// folder `hyve` keeps for itself.
    program: PathBuf,
}

/// What asking a stage program for its stages gave.
enum Listing {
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
    fn problem(&self, framework: &str, version: &str) -> String {
        match self {
            Listing::Missing(e) => format!("could not be run: {e}"),
            Listing::Failed => "did not list its stages".into(),
            Listing::Stages { version: other, .. } => {
                format!("is {framework} {other}, not {version}")
            }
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

pub(crate) struct Workspace {
    root: PathBuf,
    pub(crate) api_schema: Option<Value>,
    /// Frameworks some member depends on directly.
    frameworks: Vec<&'static str>,
    /// Whether a member is a web app (`[package.metadata.serge] web = true`),
    /// which `hyve-serge dev` builds for the browser unless told `--native`.
    web_apps: bool,
    /// Member directories and their qualified orbic server features.
    server_features: Vec<(PathBuf, Vec<String>)>,
    mobile_apps: Vec<MobileApp>,
    pub target_dir: PathBuf,
}

impl Workspace {
    /// The workspace enclosing the working directory.
    pub(crate) fn find() -> Result<Self, Fail> {
        let out = Command::new(cargo())
            .args(["metadata", "--format-version", "1", "--no-deps"])
            .output()
            .map_err(|e| {
                Fail::Failed(
                    format!("could not run cargo: {e}"),
                    Some("install Rust with rustup: https://rustup.rs".into()),
                )
            })?;
        if !out.status.success() {
            let why = String::from_utf8_lossy(&out.stderr);
            let why = why
                .lines()
                .find(|l| l.starts_with("error"))
                .unwrap_or("cargo metadata failed")
                .trim_start_matches("error: ");
            return Err(Fail::Failed(
                format!("no Cargo workspace here: {why}"),
                Some("run `hyve` inside a Cargo workspace (a directory with Cargo.toml, or below one)".into()),
            ));
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let meta = from_json::<Value>(&text)
            .map_err(|e| Fail::Failed(format!("unexpected `cargo metadata` output: {e}"), None))?;
        let root = match meta.get("workspace_root") {
            Some(Value::String(s)) => PathBuf::from(s),
            _ => {
                return Err(Fail::Failed(
                    "unexpected `cargo metadata` output: no workspace_root".into(),
                    None,
                ));
            }
        };
        let mut frameworks = Vec::new();
        let mut server_features = Vec::new();
        let mut mobile_apps = Vec::new();
        let mut web_apps = false;
        if let Some(Value::List(packages)) = meta.get("packages") {
            for p in packages {
                web_apps |= p
                    .get("metadata")
                    .and_then(|m| m.get("serge"))
                    .and_then(|s| s.get("web"))
                    == Some(&Value::Bool(true));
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
                if let Some(server) = declared_server_features(p) {
                    server_features.push(server);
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
            root,
            api_schema: meta
                .get("metadata")
                .and_then(|m| m.get("hyve"))
                .and_then(|m| m.get("api"))
                .cloned(),
            frameworks,
            web_apps,
            server_features,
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
        let roots = if self.server_features.is_empty() {
            None
        } else {
            self.selected_roots(packages)?
        };
        let mut features = Vec::new();
        for (dir, declared) in &self.server_features {
            if let Some(roots) = &roots {
                // Cargo prints a path package's directory in parentheses. A
                // dependency can share the member's name and version.
                let source = format!(" ({})", dir.display());
                if !roots.lines().any(|line| line.ends_with(&source)) {
                    continue;
                }
            }
            features.extend(declared.iter().map(String::as_str));
        }
        Ok(features)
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
        let providers = self.tools_for("widgets", false, None)?;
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
        let tools = self.tools_for(stage, false, None)?;
        for tool in &tools {
            let exe = &tool.name;
            let status = self
                .stage(tool, false)
                .arg(stage)
                .args(args)
                .status()
                .map_err(|e| Fail::Failed(format!("`{exe}` could not be run: {e}"), None))?;
            if !status.success() {
                return Err(Fail::Child(status.code()));
            }
        }
        Ok(tools.len())
    }

    /// Runs `stage` in every framework tool that provides it, all at once
    /// (`dev`: long-running servers and windows). Each tool's stdin is a
    /// pipe from `hyve` and `HYVE_STAGE_LIFELINE=stdin` tells it so: when the
    /// pipe closes (`hyve` stops it or exits), the tool stops what it
    /// started and exits. When any tool ends (a window closed, a failure),
    /// the development session ends: `hyve` stops the others and ends with that
    /// tool's exit code. Returns how many ran.
    ///
    /// With `install`, a framework tool that is missing is installed first,
    /// and the tools are told they may install what they lack themselves
    /// (`docs/01-dx-and-dsl.md` §2, 없는 도구의 설치).
    pub(crate) fn run_stage_together(
        &self,
        stage: &str,
        args: &[&str],
        install: bool,
        screen: Option<&Screen>,
    ) -> Result<usize, Fail> {
        use std::time::{Duration, Instant};
        if install && stage == "dev" {
            self.fetch_web_tools(args, screen);
        }
        let tools = self.tools_for(stage, install, screen)?;
        let mut running = Vec::new();
        for tool in &tools {
            let exe = &tool.name;
            let mut cmd = self.stage(tool, install);
            cmd.arg(stage)
                .args(args)
                .env("HYVE_STAGE_LIFELINE", "stdin")
                .stdin(Stdio::piped());
            if let Some(screen) = screen {
                screen.pipe(&mut cmd);
            }
            match cmd.spawn() {
                Ok(mut child) => {
                    if let Some(screen) = screen {
                        // `hyve-serge` is `serge` on the screen.
                        screen.attach(exe.strip_prefix("hyve-").unwrap_or(exe), &mut child);
                    }
                    running.push((exe.clone(), child));
                }
                Err(e) => {
                    stop_all(&mut running);
                    return Err(Fail::Failed(format!("`{exe}` could not be run: {e}"), None));
                }
            }
        }
        loop {
            let mut ended = None;
            running.retain_mut(|(_, child)| match child.try_wait() {
                Ok(Some(status)) => {
                    ended.get_or_insert(status);
                    false
                }
                Ok(None) => true,
                Err(_) => false,
            });
            if let Some(status) = ended {
                stop_all(&mut running);
                return if status.success() {
                    Ok(tools.len())
                } else {
                    Err(Fail::Child(status.code()))
                };
            }
            // No tool provides the stage (or none can be waited on).
            if running.is_empty() {
                return Ok(tools.len());
            }
            std::thread::sleep(Duration::from_millis(100));
        }

        /// Closes every tool's stdin, waits a moment for it to stop what it
        /// started, then kills what is left.
        fn stop_all(running: &mut Vec<(String, std::process::Child)>) {
            for (_, child) in running.iter_mut() {
                drop(child.stdin.take());
            }
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                running.retain_mut(|(_, c)| matches!(c.try_wait(), Ok(None)));
                if running.is_empty() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            for (exe, child) in running.iter_mut() {
                eprintln!("hyve: `{exe}` did not stop when asked; killing it");
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }

    /// What to call the workspace on the screen: its folder's name.
    pub(crate) fn name(&self) -> String {
        self.root
            .file_name()
            .map_or_else(|| "workspace".into(), |n| n.to_string_lossy().into_owned())
    }

    /// A framework tool's command, run in the workspace root and told where
    /// the tools `hyve` keeps for itself are, and whether it may add to them.
    fn stage(&self, tool: &Tool, install: bool) -> Command {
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
    ///
    /// A tool is looked for on `PATH`, then in the folder `hyve` keeps for
    /// itself. With `install`, one that is in neither at the workspace's
    /// version is installed into that folder.
    fn tools_for(
        &self,
        stage: &str,
        install: bool,
        screen: Option<&Screen>,
    ) -> Result<Vec<Tool>, Fail> {
        let mut tools = Vec::new();
        if self.frameworks.is_empty() {
            return Ok(tools);
        }
        let locked = self.locked_versions()?;
        for framework in &self.frameworks {
            let exe = format!("hyve-{framework}");
            let locked = locked.iter().find(|l| l.name == *framework);
            let want = locked.map(|l| l.version.as_str());
            let hint = format!(
                "install it: `cargo install {framework}-cli{}`",
                want.map(|v| format!(" --version ={v}")).unwrap_or_default()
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
                        let version = want.unwrap_or_default();
                        if let Listing::Stages { version: other, .. } = &on_path {
                            say(
                                screen,
                                &format!(
                                    "`{exe}` on PATH is {framework} {other}, and this workspace uses {framework} {version}"
                                ),
                            );
                        }
                        install_into(&root, &format!("{framework}-cli"), version, screen, || {
                            fits(&self.listing(&program))
                        })?;
                        let found = self.listing(&program);
                        if !fits(&found) {
                            return Err(Fail::Failed(
                                format!(
                                    "`{framework}-cli` {version} was installed into {}, but `{exe}` there {}",
                                    root.display(),
                                    found.problem(framework, version)
                                ),
                                None,
                            ));
                        }
                        (program, found)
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
            if stages.iter().any(|l| l == stage) {
                tools.push(Tool { name: exe, program });
            } else if stage == "dev" && stages.iter().any(|l| l == "preview") {
                return Err(Fail::Failed(
                    format!("`{exe}` still advertises the old `preview` stage"),
                    Some(format!(
                        "update `{framework}-cli` and the workspace's `{framework}` dependency together for `hyve dev`"
                    )),
                ));
            }
        }
        Ok(tools)
    }

    /// Before the stages start, the `wasm-bindgen` that `hyve-serge` looks
    /// for in the folder `hyve` keeps for itself, when `hyve` can download it
    /// (see [`download`]). `hyve-serge` would otherwise compile it after the
    /// page's first build, in front of the page. When it cannot be
    /// downloaded, nothing changes: `hyve-serge` installs it as before.
    fn fetch_web_tools(&self, args: &[&str], screen: Option<&Screen>) {
        if !self.web_apps || !self.frameworks.contains(&"serge") || args.contains(&"--native") {
            return;
        }
        let Ok(locked) = self.locked_versions() else {
            return;
        };
        // The first one, as `hyve-serge` reads it.
        let Some(wanted) = locked.iter().find(|l| l.name == "wasm-bindgen") else {
            return;
        };
        let (Some(dir), true) = (tools_dir(), wanted.from_crates_io) else {
            return;
        };
        let version = wanted.version.as_str();
        // `hyve-serge`'s test: a word of `wasm-bindgen --version` is the
        // version.
        let fits = |program: &Path| {
            Command::new(program)
                .arg("--version")
                .output()
                .is_ok_and(|out| {
                    String::from_utf8_lossy(&out.stdout)
                        .split_whitespace()
                        .any(|word| word == version)
                })
        };
        let root = dir.join(format!("wasm-bindgen-cli-{version}"));
        let program = root
            .join("bin")
            .join(format!("wasm-bindgen{}", std::env::consts::EXE_SUFFIX));
        if fits(Path::new("wasm-bindgen")) || fits(&program) {
            return;
        }
        download(
            &root,
            "wasm-bindgen-cli",
            version,
            screen,
            "hyve-serge will compile it",
            || fits(&program),
        );
    }

    /// What `<program> stages` says.
    fn listing(&self, program: &Path) -> Listing {
        let out = match Command::new(program)
            .arg("stages")
            .current_dir(&self.root)
            .output()
        {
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

    /// `(name, version)` of the frameworks in `Cargo.lock` (written by a full
    /// `cargo metadata` when missing).
    fn locked_versions(&self) -> Result<Vec<Locked>, Fail> {
        let lock = self.root.join("Cargo.lock");
        if !lock.exists() {
            let out = self
                .cargo("metadata")
                .args(["--format-version", "1"])
                .output()
                .map_err(|e| Fail::Failed(format!("could not run cargo: {e}"), None))?;
            if !out.status.success() {
                return Err(Fail::Failed(
                    "`cargo metadata` could not resolve the workspace".into(),
                    None,
                ));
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

/// The declaring member's directory and features as accepted by `cargo test`.
fn declared_server_features(package: &Value) -> Option<(PathBuf, Vec<String>)> {
    let declared = package.get("metadata")?.get("orbic")?.get("server")?;
    let (Value::List(features), Value::String(name), Value::String(manifest)) = (
        declared.get("features")?,
        package.get("name")?,
        package.get("manifest_path")?,
    ) else {
        return None;
    };
    let features: Vec<_> = features
        .iter()
        .filter_map(|feature| match feature {
            Value::String(f) if f.contains('/') => Some(f.clone()),
            Value::String(f) => Some(format!("{name}/{f}")),
            _ => None,
        })
        .collect();
    let dir = Path::new(manifest).parent()?;
    (!features.is_empty()).then(|| (dir.to_owned(), features))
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

/// Installs `package` at exactly `version` into `root`: downloaded when
/// [`download`] can and the program it gives `works`, otherwise compiled
/// from crates.io with Cargo's own output. Only `hyve dev` does this, and
/// not with `--no-install`.
fn install_into(
    root: &Path,
    package: &str,
    version: &str,
    screen: Option<&Screen>,
    works: impl Fn() -> bool,
) -> Result<(), Fail> {
    if download(
        root,
        package,
        version,
        screen,
        "compiling it instead",
        works,
    ) {
        return Ok(());
    }
    let failed = |why: String| {
        Fail::Failed(
            format!("could not install `{package}` {version}: {why}"),
            Some("`hyve dev --no-install` does not install anything".into()),
        )
    };
    // Outside the workspace, so that its Cargo configuration and toolchain
    // file do not shape a tool that other workspaces share.
    let Some(parent) = root.parent() else {
        return Err(failed(format!("{} has no parent", root.display())));
    };
    std::fs::create_dir_all(parent).map_err(|e| failed(format!("{}: {e}", parent.display())))?;
    match screen {
        // The screen has little room, and `hyve dev --help` has the option.
        Some(screen) => screen.say(&format!(
            "installing {package} {version}, once, into {}",
            root.display()
        )),
        None => eprintln!(
            "hyve: installing {package} {version} into {} (only hyve uses it; `hyve dev --no-install` does not install)",
            root.display()
        ),
    }
    let started = std::time::Instant::now();
    let mut cmd = Command::new(cargo());
    cmd.args(["install", package, "--version"])
        .arg(format!("={version}"))
        .args(["--locked", "--root"])
        .arg(root)
        .current_dir(parent)
        .env("PATH", path_with(&root.join("bin")))
        .stdin(Stdio::null());
    if let Some(screen) = screen {
        screen.pipe(&mut cmd);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| failed(format!("could not run cargo: {e}")))?;
    if let Some(screen) = screen {
        screen.attach("hyve", &mut child);
    }
    let status = child
        .wait()
        .map_err(|e| failed(format!("could not run cargo: {e}")))?;
    if status.success() {
        // On the screen Cargo's own `Installed` line is progress and is
        // gone by now.
        if let Some(screen) = screen {
            screen.say(&format!(
                "installed {package} {version} in {}s",
                started.elapsed().as_secs()
            ));
        }
        Ok(())
    } else {
        Err(failed("`cargo install` failed; its output is above".into()))
    }
}

/// Downloads the programs of `package` at `version` into `root/bin`, when
/// its publisher releases them for this machine and `hyve` carries the
/// archive's SHA-256 ([`prebuilt`]), and keeps them when the program `works`.
/// Returns whether it did. When it tried and could not, it says why and
/// what happens `instead`, and leaves nothing in `root/bin`.
fn download(
    root: &Path,
    package: &str,
    version: &str,
    screen: Option<&Screen>,
    instead: &str,
    works: impl Fn() -> bool,
) -> bool {
    let Some(archive) = prebuilt::archive(package, version) else {
        return false;
    };
    let target = archive.target;
    match screen {
        Some(screen) => screen.say(&format!(
            "downloading {package} {version} ({target}), once, into {}",
            root.display()
        )),
        None => eprintln!(
            "hyve: downloading {package} {version} built for {target} into {} (only hyve uses it; `hyve dev --no-install` does not install)",
            root.display()
        ),
    }
    let started = std::time::Instant::now();
    let why = match prebuilt::Fetcher::default().install(&archive, root) {
        Ok(()) if works() => {
            say(
                screen,
                &format!(
                    "downloaded {package} {version} in {:.1}s; its SHA-256 matched",
                    started.elapsed().as_secs_f64()
                ),
            );
            return true;
        }
        Ok(()) => {
            archive.remove_from(root);
            "the downloaded program does not run here".to_owned()
        }
        Err(why) => why,
    };
    say(
        screen,
        &format!("could not download {package} {version}: {why}; {instead}"),
    );
    false
}

/// A line of `hyve`'s own: on the screen when there is one, otherwise on
/// standard error as before.
fn say(screen: Option<&Screen>, text: &str) {
    match screen {
        Some(screen) => screen.say(text),
        None => eprintln!("hyve: {text}"),
    }
}

/// `PATH` with `folder` in front. Cargo warns that the folder it installs
/// into is not on `PATH`; here that is intended, so the install is given a
/// `PATH` that has it.
fn path_with(folder: &Path) -> OsString {
    let rest = std::env::var_os("PATH").unwrap_or_default();
    let folders = std::iter::once(folder.to_path_buf()).chain(std::env::split_paths(&rest));
    std::env::join_paths(folders).unwrap_or(rest)
}

/// The `cargo` that runs `hyve`'s commands: `$CARGO` when set (inside a
/// Cargo invocation), otherwise `cargo` from `PATH`.
fn cargo() -> OsString {
    std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into())
}
