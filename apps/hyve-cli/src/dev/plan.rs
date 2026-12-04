//! What `hyve dev` starts (`docs/01-dx-and-dsl.md` §2, "`hyve dev`"): one
//! `hyve-orbic dev` for every declared server and one `hyve-serge dev` per
//! UI app, each told its port, with the ports checked before anything
//! starts.
//!
//! A workspace that depends on serge where no member writes
//! `[package.metadata.serge] web` or `desktop` keeps the plan of earlier
//! releases: each stage once, with the options as given, and nothing else
//! (no ports, no addresses). One without serge (an API server) has no such
//! earlier plan: its servers get their ports and addresses.

use std::fmt;
use std::net::IpAddr;

use hyve_diagnostics::suggest;

use crate::Fail;
use crate::workspace::Member;

/// A framework whose stage program `hyve dev` runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Framework {
    Orbic,
    Serge,
}

impl Framework {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Framework::Orbic => "orbic",
            Framework::Serge => "serge",
        }
    }
}

/// The options of `hyve dev`.
pub(crate) const OPTIONS: [&str; 5] = [
    "--web",
    "--native",
    "--no-install",
    "--verbose",
    "--timings",
];

/// What the command line asked for.
#[derive(Debug, Default, Clone)]
pub(crate) struct Options {
    pub(crate) web: bool,
    pub(crate) native: bool,
    /// Missing tools may be installed (not `--no-install`).
    pub(crate) install: bool,
    pub(crate) verbose: bool,
    pub(crate) timings: bool,
    /// The UI apps named on the command line; empty is all of them.
    pub(crate) apps: Vec<String>,
    /// `--web` and `--native` as given: what the stages of an earlier
    /// workspace receive, and what `hyve-orbic dev` receives.
    pub(crate) flags: Vec<String>,
}

/// Reads `hyve dev [<app>...] [options]`.
pub(crate) fn options(args: &[String]) -> Result<Options, Fail> {
    let mut o = Options {
        install: true,
        ..Options::default()
    };
    for a in args {
        match a.as_str() {
            "--web" => {
                o.web = true;
                o.flags.push(a.clone());
            }
            "--native" => {
                o.native = true;
                o.flags.push(a.clone());
            }
            "--no-install" => o.install = false,
            "--verbose" => o.verbose = true,
            "--timings" => o.timings = true,
            app if !app.starts_with('-') && !app.is_empty() => o.apps.push(app.to_owned()),
            other => return Err(crate::unknown_option("dev", other, &OPTIONS)),
        }
    }
    Ok(o)
}

/// A host and port, as servers read them from `<PKG>_ADDR`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Addr {
    pub(crate) host: String,
    pub(crate) port: u16,
}

impl Addr {
    pub(crate) fn local(port: u16) -> Addr {
        Addr {
            host: "127.0.0.1".into(),
            port,
        }
    }

    /// `host:port`, `[::1]:port` or `localhost:port`.
    pub(crate) fn parse(text: &str) -> Option<Addr> {
        let (host, port) = text.trim().rsplit_once(':')?;
        let port = port.parse().ok()?;
        let host = host.trim_start_matches('[').trim_end_matches(']');
        (!host.is_empty()).then(|| Addr {
            host: host.to_owned(),
            port,
        })
    }

    /// Whether it is this machine's own loopback (what a bind test covers).
    fn is_loopback(&self) -> bool {
        matches!(self.host.as_str(), "127.0.0.1" | "localhost" | "::1")
    }

    /// Whether it means every address of this machine (`0.0.0.0`, `::`).
    fn is_unspecified(&self) -> bool {
        self.host
            .parse::<IpAddr>()
            .is_ok_and(|ip| ip.is_unspecified())
    }
}

impl fmt::Display for Addr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.host.contains(':') {
            write!(f, "[{}]:{}", self.host, self.port)
        } else {
            write!(f, "{}:{}", self.host, self.port)
        }
    }
}

/// `[serge] api_proxy` of the root `hyve.toml`: where a page's `/v1` goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ApiProxy {
    pub(crate) addr: Addr,
    /// The path, `/v1` by default.
    pub(crate) prefix: String,
}

impl ApiProxy {
    /// `http://127.0.0.1:3000/v1`.
    pub(crate) fn parse(url: &str) -> Option<ApiProxy> {
        let rest = url.trim().strip_prefix("http://")?;
        let (authority, path) = match rest.find('/') {
            Some(at) => (&rest[..at], &rest[at..]),
            None => (rest, ""),
        };
        let addr = Addr::parse(authority).or_else(|| {
            (!authority.is_empty()).then(|| Addr {
                host: authority.to_owned(),
                port: 80,
            })
        })?;
        let prefix = path.trim_end_matches('/');
        Some(ApiProxy {
            addr,
            prefix: if prefix.is_empty() {
                "/v1".into()
            } else {
                prefix.to_owned()
            },
        })
    }
}

/// One process `hyve dev` starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Proc {
    pub(crate) framework: Framework,
    /// What its lines are labelled with.
    pub(crate) label: String,
    /// The UI app a `hyve-serge dev` runs.
    pub(crate) app: Option<String>,
    /// What follows `dev`.
    pub(crate) args: Vec<String>,
    /// Variables added to its environment.
    pub(crate) env: Vec<(String, String)>,
    /// The port its page was given (`--port`).
    pub(crate) page: Option<u16>,
    /// Whether it opens a window.
    pub(crate) window: bool,
}

/// A declared server (`[package.metadata.orbic.server]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Server {
    pub(crate) package: String,
    /// The binary `hyve-orbic dev` runs; its lines name it.
    pub(crate) bin: Option<String>,
    pub(crate) label: String,
    /// Where it listens, when `hyve` knows (and has checked that nobody
    /// else does).
    pub(crate) addr: Option<Addr>,
    /// `<PKG>_ADDR`.
    pub(crate) var: String,
    /// The port it was moved from, when the one asked for was taken.
    pub(crate) moved_from: Option<u16>,
}

/// Who planned a port before another member asked for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Clash {
    /// Its label.
    pub(crate) with: String,
    /// What it declared the port as (`server-port`, `dev-port`); `None`
    /// when `hyve` chose the port.
    pub(crate) key: Option<&'static str>,
}

/// Something `hyve` says about the plan before it starts it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Note {
    /// A port was taken (or planned twice), so something moved.
    Moved {
        label: String,
        from: u16,
        to: u16,
        server: bool,
        /// `<PKG>_ADDR` for a server.
        var: Option<String>,
        /// The member that planned `from` first. `None` when something
        /// else listened there.
        clash: Option<Clash>,
    },
    /// `--web` or `--native` left an app out.
    Skipped { app: String, has: &'static str },
    /// An app from before the `desktop` key has a window it does not open.
    WindowHint { app: String },
    /// Several servers and no `server-port`: their address is unknown.
    NoAddress { server: String },
    /// `APP_ADDR` from the environment is used as it is, though taken.
    KeptTaken { addr: Addr },
    /// `APP_ADDR` from the environment is an address `hyve` does not ask
    /// (not this machine's loopback, nor every address).
    Unasked { addr: Addr },
    /// `api-server` names no server with an address.
    NoProxyTarget { app: String, server: String },
}

/// Everything `hyve dev` starts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Plan {
    /// The plan of earlier releases (`legacy`).
    pub(crate) legacy: bool,
    /// One package runs everything: lines are labelled `orbic` and `serge`.
    pub(crate) single: bool,
    pub(crate) procs: Vec<Proc>,
    pub(crate) servers: Vec<Server>,
    pub(crate) notes: Vec<Note>,
}

impl Plan {
    /// What runs, for the header: `web + api`, or `page + server` in a
    /// single package.
    pub(crate) fn parts(&self) -> Vec<String> {
        let mut parts = Vec::new();
        if self.legacy {
            return self
                .procs
                .iter()
                .map(|p| p.framework.name().to_owned())
                .collect();
        }
        for p in self
            .procs
            .iter()
            .filter(|p| p.framework == Framework::Serge)
        {
            if self.single {
                if p.page.is_some() {
                    parts.push("page".to_owned());
                }
                if p.window {
                    parts.push("window".to_owned());
                }
            } else if let Some(app) = &p.app {
                parts.push(app.clone());
            }
        }
        if self.procs.iter().any(|p| p.framework == Framework::Orbic) {
            if self.single {
                parts.push("server".into());
            } else if self.servers.is_empty() {
                parts.push("orbic".into());
            } else {
                // A package that is an app and a server is named once.
                for s in &self.servers {
                    if !parts.contains(&s.package) {
                        parts.push(s.package.clone());
                    }
                }
            }
        }
        parts
    }
}

/// What the plan is made from.
pub(crate) struct Input<'a> {
    pub(crate) members: &'a [Member],
    /// One package runs everything (`single`).
    pub(crate) single: bool,
    /// The plan of earlier releases (`legacy`).
    pub(crate) legacy: bool,
    /// `[serge] api_proxy` of the root `hyve.toml`.
    pub(crate) api_proxy: Option<&'a str>,
    /// `APP_ADDR` from the environment.
    pub(crate) app_addr: Option<&'a str>,
    pub(crate) options: &'a Options,
    /// `hyve-orbic dev` runs (the tool offers `dev`).
    pub(crate) orbic: bool,
    /// A `hyve-serge` is there for the UI apps.
    pub(crate) serge: bool,
    /// Its `stages` offer `dev` (what an earlier workspace needs).
    pub(crate) serge_dev: bool,
}

/// Whether a member writes `[package.metadata.serge] web` or `desktop`.
pub(crate) fn declares_ui(members: &[Member]) -> bool {
    members
        .iter()
        .any(|m| m.web.is_some() || m.desktop.is_some())
}

/// Whether the workspace keeps the plan of earlier releases: it depends on
/// serge (`frameworks`), and no member writes `web` or `desktop`.
pub(crate) fn legacy(members: &[Member], frameworks: &[&str]) -> bool {
    frameworks.contains(&"serge") && !declares_ui(members)
}

/// Whether one package runs everything: lines are labelled with the stage
/// (`orbic`, `serge`), not the package. Members that run nothing (a
/// library) do not count.
pub(crate) fn single(members: &[Member]) -> bool {
    members
        .iter()
        .filter(|m| m.is_ui() || m.server.is_some())
        .count()
        <= 1
}

/// `billing-v2` → `BILLING_V2_ADDR`.
pub(crate) fn addr_var(package: &str) -> String {
    let mut var: String = package
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect();
    var.push_str("_ADDR");
    var
}

/// The first port from `want` that is neither planned nor `taken`, and
/// whether a port was passed over because something else holds it.
pub(crate) fn take_port(
    want: u16,
    planned: &mut Vec<u16>,
    taken: &mut dyn FnMut(u16) -> bool,
) -> (u16, bool) {
    let mut stranger = false;
    let mut port = want;
    for _ in 0..200 {
        if !planned.contains(&port) {
            if taken(port) {
                stranger = true;
            } else {
                planned.push(port);
                return (port, stranger);
            }
        }
        match port.checked_add(1) {
            Some(next) => port = next,
            None => break,
        }
    }
    // Nothing free nearby: keep what was asked for and let the stage say.
    planned.push(want);
    (want, stranger)
}

/// Which targets a UI app runs.
struct Mode {
    page: bool,
    window: bool,
    flag: Option<&'static str>,
}

/// The plan for `input`. `taken` says whether something already listens
/// on a loopback port (it is asked only in a workspace that declares its
/// apps).
pub(crate) fn plan(input: &Input<'_>, taken: &mut dyn FnMut(u16) -> bool) -> Result<Plan, Fail> {
    let o = input.options;
    if input.legacy {
        if let Some(app) = o.apps.first() {
            return Err(Fail::Usage(
                format!("no UI app named `{app}`"),
                Some(
                    "`hyve dev <app>` picks among apps that write `[package.metadata.serge] web` or `desktop`"
                        .into(),
                ),
            ));
        }
        let mut procs = Vec::new();
        for (on, framework) in [
            (input.orbic, Framework::Orbic),
            (input.serge && input.serge_dev, Framework::Serge),
        ] {
            if on {
                procs.push(Proc {
                    framework,
                    label: framework.name().into(),
                    app: None,
                    args: o.flags.clone(),
                    env: Vec::new(),
                    page: None,
                    window: false,
                });
            }
        }
        return Ok(Plan {
            legacy: true,
            single: true,
            procs,
            ..Plan::default()
        });
    }
    if o.web && o.native {
        return Err(Fail::Usage(
            "choose `--web` or `--native`".into(),
            Some("with neither, `hyve dev` starts every page and window the apps have".into()),
        ));
    }
    let mut ui: Vec<&Member> = input.members.iter().filter(|m| m.is_ui()).collect();
    ui.sort_by(|a, b| a.name.cmp(&b.name));
    for name in &o.apps {
        if ui.iter().any(|m| &m.name == name) {
            continue;
        }
        if input.members.iter().any(|m| &m.name == name) {
            return Err(Fail::Usage(
                format!("`{name}` has no page or window to start"),
                Some("servers always run; name UI apps to start only those".into()),
            ));
        }
        let names: Vec<&str> = ui.iter().map(|m| m.name.as_str()).collect();
        let help = suggest(name, names.iter().copied())
            .map(|n| format!("did you mean `{n}`?"))
            .or_else(|| {
                (!names.is_empty()).then(|| format!("the UI apps are: {}", names.join(", ")))
            });
        return Err(Fail::Usage(format!("no UI app named `{name}`"), help));
    }
    if !o.apps.is_empty() {
        ui.retain(|m| o.apps.contains(&m.name));
    }
    let mut notes = Vec::new();
    let mut modes = Vec::new();
    if input.serge {
        for m in ui {
            let web = m.web == Some(true);
            let desktop = m.desktop == Some(true);
            // An app from before the `desktop` key: its binary is a window.
            let old_window = m.desktop.is_none() && !m.plain_bins.is_empty();
            let mode = if o.web {
                web.then_some(Mode {
                    page: true,
                    window: false,
                    flag: Some("--web"),
                })
            } else if o.native {
                (desktop || old_window).then_some(Mode {
                    page: false,
                    window: true,
                    flag: Some("--native"),
                })
            } else if web && desktop {
                Some(Mode {
                    page: true,
                    window: true,
                    flag: None,
                })
            } else if web {
                if old_window {
                    notes.push(Note::WindowHint {
                        app: m.name.clone(),
                    });
                }
                Some(Mode {
                    page: true,
                    window: false,
                    flag: Some("--web"),
                })
            } else {
                // serge 0.1.2 runs a desktop-only app with `--native -p`.
                Some(Mode {
                    page: false,
                    window: true,
                    flag: Some("--native"),
                })
            };
            match mode {
                Some(mode) => modes.push((m, mode)),
                None => notes.push(Note::Skipped {
                    app: m.name.clone(),
                    has: if o.web { "no page" } else { "no window" },
                }),
            }
        }
    }
    let mut members_servers: Vec<&Member> = if input.orbic {
        input
            .members
            .iter()
            .filter(|m| m.server.is_some())
            .collect()
    } else {
        Vec::new()
    };
    members_servers.sort_by(|a, b| a.name.cmp(&b.name));
    let proxy = input.api_proxy.and_then(ApiProxy::parse);
    let single_server = members_servers.len() == 1;
    let user_addr = input.app_addr.and_then(Addr::parse);
    let mut planned = Vec::new();
    // Who planned each port, for a note that names them.
    let mut owners: Vec<(u16, Clash)> = Vec::new();
    let owner = |owners: &[(u16, Clash)], port: u16| {
        owners
            .iter()
            .find(|(p, _)| *p == port)
            .map(|(_, c)| c.clone())
    };
    let mut servers = Vec::new();
    // The server the root `api_proxy` reaches, by its index, with the
    // address that was asked for.
    let mut proxied: Option<usize> = None;
    for m in &members_servers {
        let label = if input.single {
            "server".to_owned()
        } else {
            m.name.clone()
        };
        let var = addr_var(&m.name);
        let mut moved_from = None;
        let mut clash = None;
        let addr = if let Some(port) = m.server_port {
            clash = owner(&owners, port);
            let (to, _) = take_port(port, &mut planned, taken);
            if to != port {
                moved_from = Some(port);
            }
            // A port it was moved to is not the one it declared.
            owners.push((
                to,
                Clash {
                    with: label.clone(),
                    key: (to == port).then_some("server-port"),
                },
            ));
            Some(Addr::local(to))
        } else if single_server {
            if let Some(addr) = &user_addr {
                // The user's own address is kept as it is.
                if addr.is_loopback() && taken(addr.port) {
                    notes.push(Note::KeptTaken { addr: addr.clone() });
                    None
                } else {
                    // One on every address is checked on loopback, by its
                    // port. It keeps its address: the screen asks it only
                    // once whoever holds it has gone (`board::unchecked`).
                    if addr.is_unspecified() {
                        if taken(addr.port) {
                            notes.push(Note::KeptTaken { addr: addr.clone() });
                        }
                    } else if !addr.is_loopback() {
                        notes.push(Note::Unasked { addr: addr.clone() });
                    }
                    planned.push(addr.port);
                    owners.push((
                        addr.port,
                        Clash {
                            with: label.clone(),
                            key: None,
                        },
                    ));
                    Some(addr.clone())
                }
            } else {
                let want = proxy
                    .as_ref()
                    .filter(|p| p.addr.is_loopback())
                    .map_or(3000, |p| p.addr.port);
                let (to, _) = take_port(want, &mut planned, taken);
                if to != want {
                    moved_from = Some(want);
                }
                owners.push((
                    to,
                    Clash {
                        with: label.clone(),
                        key: None,
                    },
                ));
                Some(Addr::local(to))
            }
        } else {
            notes.push(Note::NoAddress {
                server: m.name.clone(),
            });
            None
        };
        if let (Some(p), Some(addr)) = (&proxy, &addr) {
            let asked = moved_from.unwrap_or(addr.port);
            // A loopback `api_proxy` in a workspace with one server is
            // that server's, whatever port it names.
            let ours = p.addr.is_loopback() && (p.addr.port == asked || single_server);
            if ours && proxied.is_none() {
                proxied = Some(servers.len());
            }
        }
        if let (Some(from), Some(addr)) = (moved_from, &addr) {
            notes.push(Note::Moved {
                label: label.clone(),
                from,
                to: addr.port,
                server: true,
                var: Some(var.clone()),
                clash,
            });
        }
        servers.push(Server {
            package: m.name.clone(),
            bin: m.server.as_ref().and_then(|s| s.bin.clone()),
            label,
            addr,
            var,
            moved_from,
        });
    }
    let prefix = proxy.as_ref().map_or("/v1", |p| p.prefix.as_str());
    let url_of = |s: &Server| s.addr.as_ref().map(|a| format!("http://{a}{prefix}"));
    // Where every page's `/v1` goes when the app names no server: the
    // `api_proxy` as written, unless its server listens elsewhere (moved,
    // or given another `server-port`).
    let moved_proxy = proxied
        .map(|i| &servers[i])
        .filter(|s| {
            let at = proxy.as_ref().map(|p| p.addr.port);
            s.addr.as_ref().is_some_and(|a| Some(a.port) != at)
        })
        .and_then(url_of);
    let mut procs = Vec::new();
    // Declared page ports first, so that a default never takes one.
    let mut reserved: Vec<(&str, u16)> = Vec::new();
    for (m, mode) in &modes {
        if let (true, Some(port)) = (mode.page, m.dev_port) {
            if planned.contains(&port) || taken(port) {
                continue;
            }
            planned.push(port);
            reserved.push((m.name.as_str(), port));
            owners.push((
                port,
                Clash {
                    with: m.name.clone(),
                    key: Some("dev-port"),
                },
            ));
        }
    }
    for (m, mode) in &modes {
        let page = if mode.page {
            match m.dev_port {
                Some(port) if reserved.contains(&(m.name.as_str(), port)) => Some(port),
                Some(port) => {
                    let clash = owner(&owners, port);
                    let (to, _) = take_port(port, &mut planned, taken);
                    notes.push(Note::Moved {
                        label: m.name.clone(),
                        from: port,
                        to,
                        server: false,
                        var: None,
                        clash,
                    });
                    owners.push((
                        to,
                        Clash {
                            with: m.name.clone(),
                            key: None,
                        },
                    ));
                    Some(to)
                }
                None => {
                    let (to, stranger) = take_port(8080, &mut planned, taken);
                    if stranger {
                        notes.push(Note::Moved {
                            label: m.name.clone(),
                            from: 8080,
                            to,
                            server: false,
                            var: None,
                            clash: None,
                        });
                    }
                    owners.push((
                        to,
                        Clash {
                            with: m.name.clone(),
                            key: None,
                        },
                    ));
                    Some(to)
                }
            }
        } else {
            None
        };
        let mut args: Vec<String> = mode.flag.map(str::to_owned).into_iter().collect();
        args.extend(["-p".to_owned(), m.name.clone()]);
        if let Some(port) = page {
            args.extend(["--port".to_owned(), port.to_string()]);
        }
        let own = m.api_server.as_ref().map(|name| {
            let url = servers.iter().find(|s| &s.package == name).and_then(url_of);
            if url.is_none() {
                notes.push(Note::NoProxyTarget {
                    app: m.name.clone(),
                    server: name.clone(),
                });
            }
            url
        });
        let api = match own {
            Some(url) => url,
            None => moved_proxy.clone(),
        };
        if let (true, Some(url)) = (mode.page, &api) {
            args.extend(["--api-proxy".to_owned(), url.clone()]);
        }
        let mut env = Vec::new();
        if mode.window {
            let url = api.or_else(|| {
                proxy
                    .as_ref()
                    .map(|p| format!("http://{}{}", p.addr, p.prefix))
            });
            if let Some(url) = url {
                env.push(("SERGE_API_URL".to_owned(), url));
            }
        }
        procs.push(Proc {
            framework: Framework::Serge,
            label: if input.single {
                "serge".into()
            } else {
                m.name.clone()
            },
            app: Some(m.name.clone()),
            args,
            env,
            page,
            window: mode.window,
        });
    }
    if input.orbic {
        let mut env = Vec::new();
        for s in &servers {
            if let Some(addr) = &s.addr {
                env.push((s.var.clone(), addr.to_string()));
            }
        }
        if let ([only], None) = (servers.as_slice(), &user_addr) {
            if let Some(addr) = &only.addr {
                env.push(("APP_ADDR".to_owned(), addr.to_string()));
            }
        }
        // One server names orbic's lines, unless an app of that name
        // labels serge's.
        let label = match (input.single, servers.as_slice()) {
            (false, [only]) if !procs.iter().any(|p| p.label == only.package) => {
                only.package.clone()
            }
            _ => "orbic".to_owned(),
        };
        // The servers first: pages wait for nothing, but read better after.
        procs.insert(
            0,
            Proc {
                framework: Framework::Orbic,
                label,
                app: None,
                args: o.flags.clone(),
                env,
                page: None,
                window: false,
            },
        );
    }
    Ok(Plan {
        legacy: false,
        single: input.single,
        procs,
        servers,
        notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::ServerDecl;

    fn ui(name: &str, web: bool, desktop: Option<bool>) -> Member {
        Member {
            name: name.into(),
            web: Some(web),
            desktop,
            ..Member::default()
        }
    }

    fn server(name: &str, port: Option<u16>) -> Member {
        Member {
            name: name.into(),
            server: Some(ServerDecl {
                bin: Some(name.into()),
            }),
            server_port: port,
            ..Member::default()
        }
    }

    fn opts(args: &[&str]) -> Options {
        options(&args.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>())
            .unwrap_or_else(|_| panic!("options {args:?}"))
    }

    fn run(members: &[Member], single: bool, args: &[&str], busy: &[u16]) -> Plan {
        let o = opts(args);
        let input = Input {
            members,
            single,
            legacy: legacy(members, &["orbic", "serge"]),
            api_proxy: Some("http://127.0.0.1:3000/v1"),
            app_addr: None,
            options: &o,
            orbic: members.iter().any(|m| m.server.is_some()),
            serge: true,
            serge_dev: true,
        };
        plan(&input, &mut |p| busy.contains(&p)).unwrap_or_else(|_| panic!("plan"))
    }

    fn env<'a>(p: &'a Proc, key: &str) -> Option<&'a str> {
        p.env
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    #[test]
    fn options_are_read_and_apps_are_names() {
        let o = opts(&["web", "--native", "--no-install", "admin", "--timings"]);
        assert_eq!(o.apps, ["web", "admin"]);
        assert!(o.native && !o.web && !o.install && o.timings && !o.verbose);
        assert_eq!(o.flags, ["--native"]);
        assert!(options(&["--desktop".into()]).is_err());
    }

    #[test]
    fn a_fullstack_package_runs_its_server_and_its_page() {
        let mut m = ui("notes-app", true, Some(false));
        m.server = Some(ServerDecl {
            bin: Some("notes-app-server".into()),
        });
        let plan = run(&[m], true, &[], &[]);
        assert!(!plan.legacy);
        let [orbic, serge] = plan.procs.as_slice() else {
            panic!("{plan:?}")
        };
        assert_eq!(orbic.framework, Framework::Orbic);
        assert_eq!(orbic.label, "orbic");
        assert!(orbic.args.is_empty());
        assert_eq!(env(orbic, "APP_ADDR"), Some("127.0.0.1:3000"));
        assert_eq!(env(orbic, "NOTES_APP_ADDR"), Some("127.0.0.1:3000"));
        assert_eq!(serge.label, "serge");
        assert_eq!(serge.args, ["--web", "-p", "notes-app", "--port", "8080"]);
        assert_eq!(serge.page, Some(8080));
        assert!(!serge.window && serge.env.is_empty());
        assert_eq!(plan.parts(), ["page", "server"]);
        assert_eq!(plan.servers[0].bin.as_deref(), Some("notes-app-server"));
    }

    #[test]
    fn web_and_desktop_get_no_flag_and_the_window_learns_the_api() {
        let plan = run(&[ui("counter", true, Some(true))], true, &[], &[]);
        let [serge] = plan.procs.as_slice() else {
            panic!("{plan:?}")
        };
        assert_eq!(serge.args, ["-p", "counter", "--port", "8080"]);
        assert!(serge.window);
        assert_eq!(
            env(serge, "SERGE_API_URL"),
            Some("http://127.0.0.1:3000/v1")
        );
        assert_eq!(plan.parts(), ["page", "window"]);
    }

    #[test]
    fn a_desktop_only_app_runs_natively() {
        let plan = run(&[ui("deskonly", false, Some(true))], true, &[], &[]);
        assert_eq!(plan.procs[0].args, ["--native", "-p", "deskonly"]);
        assert_eq!(plan.procs[0].page, None);
        assert!(plan.procs[0].window);
    }

    #[test]
    fn an_app_without_the_desktop_key_gets_a_hint() {
        let mut m = ui("old", true, None);
        m.plain_bins = vec!["old".into()];
        let plan = run(&[m], true, &[], &[]);
        assert_eq!(plan.procs[0].args[0], "--web");
        assert_eq!(plan.notes, [Note::WindowHint { app: "old".into() }]);
    }

    #[test]
    fn a_monorepo_runs_one_serge_per_app_and_addresses_each_server() {
        let mut admin = ui("admin", true, Some(false));
        admin.dev_port = Some(18081);
        admin.api_server = Some("billing".into());
        let mut web = ui("web", true, Some(false));
        web.dev_port = Some(18080);
        let members = [
            web,
            server("api", Some(13000)),
            admin,
            server("billing", Some(13001)),
            Member {
                name: "shared".into(),
                ..Member::default()
            },
        ];
        let plan = run(&members, false, &[], &[]);
        let orbic = &plan.procs[0];
        assert_eq!(orbic.label, "orbic");
        assert_eq!(env(orbic, "API_ADDR"), Some("127.0.0.1:13000"));
        assert_eq!(env(orbic, "BILLING_ADDR"), Some("127.0.0.1:13001"));
        assert_eq!(env(orbic, "APP_ADDR"), None, "two servers: no APP_ADDR");
        let serge: Vec<_> = plan.procs[1..].iter().map(|p| p.args.join(" ")).collect();
        assert_eq!(
            serge,
            [
                "--web -p admin --port 18081 --api-proxy http://127.0.0.1:13001/v1",
                "--web -p web --port 18080",
            ]
        );
        assert_eq!(plan.procs[1].label, "admin");
        assert_eq!(plan.parts(), ["admin", "web", "api", "billing"]);
    }

    #[test]
    fn a_taken_server_port_moves_and_the_proxy_follows() {
        let mut web = ui("web", true, Some(false));
        web.dev_port = Some(18080);
        let mut api = server("api", None);
        api.server_port = Some(3000);
        let plan = run(&[web, api], false, &[], &[3000]);
        assert_eq!(
            plan.procs[0].label, "api",
            "one server labels orbic's lines"
        );
        assert_eq!(env(&plan.procs[0], "API_ADDR"), Some("127.0.0.1:3001"));
        assert_eq!(env(&plan.procs[0], "APP_ADDR"), Some("127.0.0.1:3001"));
        assert_eq!(
            plan.procs[1].args,
            [
                "--web",
                "-p",
                "web",
                "--port",
                "18080",
                "--api-proxy",
                "http://127.0.0.1:3001/v1"
            ]
        );
        assert_eq!(
            plan.notes,
            [Note::Moved {
                label: "api".into(),
                from: 3000,
                to: 3001,
                server: true,
                var: Some("API_ADDR".into()),
                clash: None,
            }]
        );
    }

    #[test]
    fn one_server_on_another_port_takes_the_proxy_along() {
        let mut m = ui("notes-app", true, Some(false));
        m.server = Some(ServerDecl {
            bin: Some("notes-app-server".into()),
        });
        m.server_port = Some(13000);
        m.dev_port = Some(18080);
        let plan = run(&[m], true, &[], &[]);
        assert_eq!(env(&plan.procs[0], "APP_ADDR"), Some("127.0.0.1:13000"));
        assert_eq!(
            plan.procs[1].args,
            [
                "--web",
                "-p",
                "notes-app",
                "--port",
                "18080",
                "--api-proxy",
                "http://127.0.0.1:13000/v1"
            ]
        );
        assert!(plan.notes.is_empty(), "{:?}", plan.notes);
    }

    #[test]
    fn default_page_ports_go_by_name_and_skip_taken_ones() {
        let members = [ui("web", true, Some(false)), ui("admin", true, Some(false))];
        let plan = run(&members, false, &[], &[8080]);
        let ports: Vec<_> = plan.procs.iter().map(|p| p.page).collect();
        assert_eq!(ports, [Some(8081), Some(8082)], "admin, then web");
        assert_eq!(plan.notes.len(), 2, "{:?}", plan.notes);
        let mut planned = vec![8080];
        assert_eq!(
            take_port(8080, &mut planned, &mut |p| p == 8081),
            (8082, true)
        );
        assert_eq!(take_port(9000, &mut planned, &mut |_| false), (9000, false));
        assert_eq!(planned, [8080, 8082, 9000]);
    }

    #[test]
    fn web_and_native_pick_targets_and_names_pick_apps() {
        let members = [
            ui("web", true, Some(false)),
            ui("desk", false, Some(true)),
            server("api", Some(13000)),
        ];
        let plan = run(&members, false, &["--native"], &[]);
        assert_eq!(plan.procs[0].args, ["--native"], "orbic gets the flag");
        assert_eq!(plan.procs[1].args, ["--native", "-p", "desk"]);
        assert_eq!(
            plan.notes,
            [Note::Skipped {
                app: "web".into(),
                has: "no window"
            }]
        );
        let plan = run(&members, false, &["web"], &[]);
        assert_eq!(plan.procs.len(), 2, "api and web");
        let o = opts(&["wbe"]);
        let input = Input {
            members: &members,
            single: false,
            legacy: false,
            api_proxy: None,
            app_addr: None,
            options: &o,
            orbic: true,
            serge: true,
            serge_dev: true,
        };
        match plan_err(&input) {
            Fail::Usage(m, h) => {
                assert_eq!(m, "no UI app named `wbe`");
                assert_eq!(h.as_deref(), Some("did you mean `web`?"));
            }
            _ => panic!("usage"),
        }
    }

    fn plan_err(input: &Input<'_>) -> Fail {
        match plan(input, &mut |_| false) {
            Ok(p) => panic!("{p:?}"),
            Err(f) => f,
        }
    }

    #[test]
    fn an_earlier_workspace_keeps_its_plan() {
        let members = [Member {
            name: "app".into(),
            server: server("app", None).server,
            ..Member::default()
        }];
        let o = opts(&["--web"]);
        let input = Input {
            members: &members,
            single: true,
            legacy: legacy(&members, &["orbic", "serge"]),
            api_proxy: None,
            app_addr: None,
            options: &o,
            orbic: true,
            serge: true,
            serge_dev: true,
        };
        let plan = plan(&input, &mut |p| panic!("no port is checked: {p}")).unwrap_or_default();
        assert!(plan.legacy && plan.servers.is_empty());
        let args: Vec<_> = plan
            .procs
            .iter()
            .map(|p| (p.label.as_str(), p.args.join(" ")))
            .collect();
        assert_eq!(args, [("orbic", "--web".into()), ("serge", "--web".into())]);
        assert!(plan.procs.iter().all(|p| p.env.is_empty()));
    }

    /// An API server (`hyve init`'s orbic-service: a declared server, no
    /// serge, no `bin`) has no earlier plan: it gets its port and address.
    #[test]
    fn an_api_server_without_serge_is_addressed() {
        let members = [Member {
            name: "svc".into(),
            server: Some(ServerDecl { bin: None }),
            ..Member::default()
        }];
        assert!(!legacy(&members, &["orbic"]));
        assert!(single(&members));
        let o = opts(&[]);
        let plan_for = |server_port: Option<u16>, busy: &[u16]| {
            let mut members = members.clone();
            members[0].server_port = server_port;
            let input = Input {
                members: &members,
                single: true,
                legacy: false,
                api_proxy: Some("http://127.0.0.1:13996/v1"),
                app_addr: None,
                options: &o,
                orbic: true,
                serge: false,
                serge_dev: false,
            };
            plan(&input, &mut |p| busy.contains(&p)).unwrap_or_else(|_| panic!("plan"))
        };
        let plan = plan_for(None, &[]);
        let [orbic] = plan.procs.as_slice() else {
            panic!("{plan:?}")
        };
        assert_eq!(env(orbic, "APP_ADDR"), Some("127.0.0.1:13996"));
        assert_eq!(env(orbic, "SVC_ADDR"), Some("127.0.0.1:13996"));
        assert_eq!(plan.parts(), ["server"]);
        let plan = plan_for(Some(13997), &[13997]);
        assert_eq!(env(&plan.procs[0], "APP_ADDR"), Some("127.0.0.1:13998"));
        assert!(
            matches!(
                &plan.notes[..],
                [Note::Moved {
                    from: 13997,
                    to: 13998,
                    clash: None,
                    ..
                }]
            ),
            "{:?}",
            plan.notes
        );
    }

    fn with_app_addr(addr: &str, busy: &[u16]) -> Plan {
        let members = [server("api", None)];
        let o = opts(&[]);
        let input = Input {
            members: &members,
            single: true,
            legacy: false,
            api_proxy: None,
            app_addr: Some(addr),
            options: &o,
            orbic: true,
            serge: false,
            serge_dev: false,
        };
        plan(&input, &mut |p| busy.contains(&p)).unwrap_or_else(|_| panic!("plan"))
    }

    /// A user's `APP_ADDR` on every address is checked by its port and
    /// kept; one hyve cannot ask is said to be so.
    #[test]
    fn a_user_address_is_checked_where_hyve_can_ask_it() {
        let plan = with_app_addr("0.0.0.0:13252", &[13252]);
        assert_eq!(
            plan.notes,
            [Note::KeptTaken {
                addr: Addr {
                    host: "0.0.0.0".into(),
                    port: 13252
                }
            }]
        );
        assert_eq!(
            plan.servers[0]
                .addr
                .as_ref()
                .map(ToString::to_string)
                .as_deref(),
            Some("0.0.0.0:13252"),
            "kept: the screen asks it once its holder has gone"
        );
        assert!(with_app_addr("[::]:13252", &[]).notes.is_empty());
        assert!(matches!(
            &with_app_addr("[::]:13252", &[13252]).notes[..],
            [Note::KeptTaken { .. }]
        ));
        let plan = with_app_addr("192.168.1.20:13252", &[]);
        assert!(
            matches!(&plan.notes[..], [Note::Unasked { addr }] if addr.port == 13252),
            "{:?}",
            plan.notes
        );
        assert!(plan.servers[0].addr.is_some());
        let plan = with_app_addr("127.0.0.1:13252", &[13252]);
        assert!(matches!(&plan.notes[..], [Note::KeptTaken { .. }]));
        assert_eq!(plan.servers[0].addr, None);
    }

    /// A port two members declare moves the second, and the note names
    /// them both instead of blaming something else.
    #[test]
    fn a_port_declared_twice_names_both_members() {
        let mut web = ui("web", true, Some(false));
        web.dev_port = Some(13301);
        let mut admin = ui("admin", true, Some(false));
        admin.dev_port = Some(13301);
        let mut docs = ui("docs", true, Some(false));
        docs.dev_port = Some(13303);
        let members = [
            web,
            admin,
            docs,
            server("api", Some(13303)),
            server("billing", Some(13303)),
        ];
        let plan = run(&members, false, &[], &[]);
        let moved: Vec<_> = plan
            .notes
            .iter()
            .filter_map(|n| match n {
                Note::Moved {
                    label,
                    from,
                    to,
                    clash: Some(c),
                    ..
                } => Some((label.as_str(), *from, *to, c.with.as_str(), c.key)),
                _ => None,
            })
            .collect();
        assert_eq!(
            moved,
            [
                ("billing", 13303, 13304, "api", Some("server-port")),
                ("docs", 13303, 13305, "api", Some("server-port")),
                ("web", 13301, 13302, "admin", Some("dev-port")),
            ]
        );
        // A port someone else holds is no clash.
        let members = [ui("web", true, Some(false)), server("api", Some(13303))];
        let plan = run(&members, false, &[], &[13303]);
        assert!(
            matches!(&plan.notes[..], [Note::Moved { clash: None, .. }]),
            "{:?}",
            plan.notes
        );
    }

    /// A port a server was moved to is not one it declared: the member that
    /// asks for it next is told whose port it is, not that both declare it.
    #[test]
    fn a_port_moved_to_is_no_declared_one() {
        let mut web = ui("web", true, Some(false));
        web.dev_port = Some(13405);
        let members = [
            web,
            server("api", Some(13403)),
            server("billing", Some(13404)),
        ];
        let plan = run(&members, false, &[], &[13403]);
        let moved: Vec<_> = plan
            .notes
            .iter()
            .filter_map(|n| match n {
                Note::Moved {
                    label,
                    from,
                    to,
                    clash,
                    ..
                } => Some((
                    label.as_str(),
                    *from,
                    *to,
                    clash.as_ref().map(|c| (c.with.as_str(), c.key)),
                )),
                _ => None,
            })
            .collect();
        assert_eq!(
            moved,
            [
                ("api", 13403, 13404, None),
                ("billing", 13404, 13405, Some(("api", None))),
                ("web", 13405, 13406, Some(("billing", None))),
            ]
        );
    }

    /// Stage names label the lines when one package runs everything, also
    /// beside a library or in a virtual manifest; an app that is a server
    /// too is named once.
    #[test]
    fn labels_go_by_the_packages_that_run() {
        let mut notes = ui("notes", true, Some(false));
        notes.server = Some(ServerDecl {
            bin: Some("notes".into()),
        });
        let lib = Member {
            name: "model".into(),
            ..Member::default()
        };
        let members = [notes.clone(), lib];
        assert!(single(&members));
        let plan = run(&members, single(&members), &[], &[]);
        assert_eq!(plan.parts(), ["page", "server"]);
        let labels: Vec<_> = plan.procs.iter().map(|p| p.label.as_str()).collect();
        assert_eq!(labels, ["orbic", "serge"]);

        let members = [notes, ui("admin", true, Some(false))];
        assert!(!single(&members));
        let plan = run(&members, false, &[], &[]);
        let labels: Vec<_> = plan.procs.iter().map(|p| p.label.as_str()).collect();
        assert_eq!(labels, ["orbic", "admin", "notes"], "orbic is not `notes`");
        assert_eq!(plan.parts(), ["admin", "notes"]);
    }

    #[test]
    fn addresses_and_variables_read_well() {
        assert_eq!(addr_var("billing-v2"), "BILLING_V2_ADDR");
        assert_eq!(Addr::parse("127.0.0.1:3000"), Some(Addr::local(3000)));
        assert_eq!(
            Addr::parse("[::1]:80").map(|a| a.to_string()).as_deref(),
            Some("[::1]:80")
        );
        assert_eq!(Addr::parse("nope"), None);
        let p = ApiProxy::parse("http://127.0.0.1:3137/v1").unwrap_or_else(|| panic!());
        assert_eq!((p.addr.port, p.prefix.as_str()), (3137, "/v1"));
        let p = ApiProxy::parse("http://localhost:4000").unwrap_or_else(|| panic!());
        assert_eq!(
            (p.addr.host.as_str(), p.prefix.as_str()),
            ("localhost", "/v1")
        );
    }
}
