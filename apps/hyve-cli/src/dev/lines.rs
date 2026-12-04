//! The lines of the 0.1.2 stage tools that `hyve dev` reads
//! (`docs/01-dx-and-dsl.md` §2, "`hyve dev`의 화면"; design §F.4).
//!
//! Matching is exact, on text without escapes. A line that is worded
//! otherwise is shown as it is: it never makes anything ready.
//!
//! Sources, all verbatim in the published 0.1.2 crates: serge-cli
//! `src/main.rs` (`hyve-serge: …`), serge-platform-desktop `src/lib.rs`
//! (`serge: rendering on the …`), orbic-cli `src/dev.rs` (`hyve-orbic: …`).

use crate::dev::plan::Framework;

/// What a line says, for the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Line {
    /// S1 `built <app> in <s>s`.
    Built { secs: String },
    /// S2 `serving <app> at http://<addr>/`.
    Serving { url: String },
    /// S3 `<prefix>/* → http://<target>`.
    Proxy { prefix: String, target: String },
    /// S4 `building the native window next to the page`.
    WindowBuilding,
    /// S5 `the native window could not start: <why>`.
    WindowFailed(String),
    /// S6 `keeping the running window: <why>`.
    WindowKept(String),
    /// S7, O5 `watching sources; …`.
    Watching,
    /// S8 `rebuilt in <s>s, reloading <n> page(s)`.
    Rebuilt { secs: String, pages: u32 },
    /// S9 `rebuild failed (the page keeps the last build): <why>`.
    RebuildFailed(String),
    /// W1 `serge: rendering on the GPU (<adapter>)` / `… the CPU`.
    WindowOpen(String),
    /// W2 `serge: GPU surface unavailable: <why>`.
    GpuUnavailable(String),
    /// O1 `` `<bin>` is running ``: spawned, not yet listening.
    Running { bin: String },
    /// O2 `` `<bin>` could not start: <why> ``.
    CouldNotStart { bin: String, why: String },
    /// O3 `the migrations failed: <why>`.
    MigrationsFailed(String),
    /// O4 `` the build of `<bin>` failed; it starts after the next source change ``.
    FirstBuildFailed { bin: String },
    /// O6 `` `<bin>` exited (<status>); it starts again after the next source change ``.
    Exited { bin: String, status: String },
    /// O7 `` the build of `<bin>` failed; the server keeps running the last build ``.
    BuildFailed { bin: String },
    /// O8 `codegen failed; …` / `codegen could not run: …`.
    CodegenFailed(String),
    /// X1: a server could not listen (its own words, any tool).
    AddrInUse,
    /// Anything else.
    Other,
}

/// `` `name` `` → `name`, when it is one word.
fn ticked(text: &str) -> Option<&str> {
    let name = text.strip_prefix('`')?.strip_suffix('`')?;
    (!name.is_empty() && !name.contains(['`', ' '])).then_some(name)
}

/// `1.4` — the `{:.1}` of a number of seconds.
fn seconds(text: &str) -> Option<&str> {
    let n = text.strip_suffix('s')?;
    n.parse::<f64>().ok().map(|_| n)
}

/// What `plain` (a line without escapes) from `framework`'s stage says.
pub(crate) fn classify(framework: Framework, plain: &str) -> Line {
    let line = plain.trim_end();
    let classified = match framework {
        Framework::Serge => serge(line),
        Framework::Orbic => orbic(line),
    };
    if let Some(line) = classified {
        return line;
    }
    if in_use(line) {
        return Line::AddrInUse;
    }
    Line::Other
}

/// X1: the ways a server says its address is taken.
fn in_use(line: &str) -> bool {
    line.contains("AddrInUse")
        || line.contains("Address already in use")
        || ["os error 48", "os error 98", "os error 10048"]
            .iter()
            .any(|e| line.contains(e))
}

fn serge(line: &str) -> Option<Line> {
    if let Some(rest) = line.strip_prefix("serge: ") {
        if let Some(on) = rest.strip_prefix("rendering on the ") {
            if on == "CPU" || (on.starts_with("GPU (") && on.ends_with(')')) {
                return Some(Line::WindowOpen(on.to_owned()));
            }
        }
        if let Some(why) = rest.strip_prefix("GPU surface unavailable: ") {
            return Some(Line::GpuUnavailable(why.to_owned()));
        }
        return None;
    }
    let rest = line.strip_prefix("hyve-serge: ")?;
    if let Some(built) = rest.strip_prefix("built ") {
        let (_, secs) = built.rsplit_once(" in ")?;
        return seconds(secs).map(|s| Line::Built { secs: s.to_owned() });
    }
    if let Some(serving) = rest.strip_prefix("serving ") {
        let (_, url) = serving.rsplit_once(" at ")?;
        let ok = url.starts_with("http://") && url.ends_with('/') && !url.contains(' ');
        return ok.then(|| Line::Serving {
            url: url.to_owned(),
        });
    }
    if rest == "building the native window next to the page" {
        return Some(Line::WindowBuilding);
    }
    if let Some(why) = rest.strip_prefix("the native window could not start: ") {
        return Some(Line::WindowFailed(why.to_owned()));
    }
    if let Some(why) = rest.strip_prefix("keeping the running window: ") {
        return Some(Line::WindowKept(why.to_owned()));
    }
    if rest.starts_with("watching sources; ") {
        return Some(Line::Watching);
    }
    if let Some(rebuilt) = rest.strip_prefix("rebuilt in ") {
        let (secs, pages) = rebuilt.split_once(", reloading ")?;
        let pages = pages.strip_suffix(" page(s)")?.parse().ok()?;
        return seconds(secs).map(|s| Line::Rebuilt {
            secs: s.to_owned(),
            pages,
        });
    }
    if let Some(why) = rest.strip_prefix("rebuild failed (the page keeps the last build): ") {
        return Some(Line::RebuildFailed(why.to_owned()));
    }
    if let Some((prefix, target)) = rest.split_once("/* → http://") {
        if prefix.starts_with('/') && !prefix.contains(' ') && !target.contains(' ') {
            return Some(Line::Proxy {
                prefix: prefix.to_owned(),
                target: target.to_owned(),
            });
        }
    }
    None
}

fn orbic(line: &str) -> Option<Line> {
    let rest = line.strip_prefix("hyve-orbic: ")?;
    if let Some(name) = rest.strip_suffix(" is running") {
        return ticked(name).map(|bin| Line::Running { bin: bin.into() });
    }
    if let Some((name, why)) = rest.split_once(" could not start: ") {
        return ticked(name).map(|bin| Line::CouldNotStart {
            bin: bin.into(),
            why: why.into(),
        });
    }
    if let Some(why) = rest.strip_prefix("the migrations failed: ") {
        return Some(Line::MigrationsFailed(why.to_owned()));
    }
    if let Some(build) = rest.strip_prefix("the build of ") {
        if let Some(name) = build.strip_suffix(" failed; it starts after the next source change") {
            return ticked(name).map(|bin| Line::FirstBuildFailed { bin: bin.into() });
        }
        if let Some(name) = build.strip_suffix(" failed; the server keeps running the last build") {
            return ticked(name).map(|bin| Line::BuildFailed { bin: bin.into() });
        }
        return None;
    }
    if let Some(exited) = rest.strip_suffix("); it starts again after the next source change") {
        let (name, status) = exited.split_once(" exited (")?;
        return ticked(name).map(|bin| Line::Exited {
            bin: bin.into(),
            status: status.into(),
        });
    }
    if rest.starts_with("watching sources; ") {
        return Some(Line::Watching);
    }
    if rest.starts_with("codegen failed; ") || rest.starts_with("codegen could not run: ") {
        return Some(Line::CodegenFailed(rest.to_owned()));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(line: &str) -> Line {
        classify(Framework::Serge, line)
    }

    fn o(line: &str) -> Line {
        classify(Framework::Orbic, line)
    }

    #[test]
    fn the_serge_lines_of_0_1_2() {
        assert_eq!(
            s("hyve-serge: built web in 10.5s"),
            Line::Built {
                secs: "10.5".into()
            }
        );
        assert_eq!(
            s("hyve-serge: serving web at http://127.0.0.1:8137/"),
            Line::Serving {
                url: "http://127.0.0.1:8137/".into()
            }
        );
        assert_eq!(
            s("hyve-serge: /v1/* → http://127.0.0.1:3137"),
            Line::Proxy {
                prefix: "/v1".into(),
                target: "127.0.0.1:3137".into()
            }
        );
        assert_eq!(
            s("hyve-serge: building the native window next to the page"),
            Line::WindowBuilding
        );
        assert_eq!(
            s(
                "hyve-serge: the native window could not start: `web` has no binary named after it to run natively"
            ),
            Line::WindowFailed("`web` has no binary named after it to run natively".into())
        );
        assert_eq!(
            s("hyve-serge: keeping the running window: the native build failed"),
            Line::WindowKept("the native build failed".into())
        );
        assert_eq!(
            s(
                "hyve-serge: watching sources; saving a file rebuilds and reloads the page (Ctrl-C stops)"
            ),
            Line::Watching
        );
        assert_eq!(
            s("hyve-serge: rebuilt in 0.7s, reloading 2 page(s)"),
            Line::Rebuilt {
                secs: "0.7".into(),
                pages: 2
            }
        );
        assert_eq!(
            s("hyve-serge: rebuild failed (the page keeps the last build): the web build failed"),
            Line::RebuildFailed("the web build failed".into())
        );
        assert_eq!(
            s("serge: rendering on the GPU (Apple M5 Pro (Metal))"),
            Line::WindowOpen("GPU (Apple M5 Pro (Metal))".into())
        );
        assert_eq!(
            s("serge: rendering on the CPU"),
            Line::WindowOpen("CPU".into())
        );
        assert_eq!(
            s("serge: GPU surface unavailable: no adapter"),
            Line::GpuUnavailable("no adapter".into())
        );
    }

    #[test]
    fn the_orbic_lines_of_0_1_2() {
        assert_eq!(
            o("hyve-orbic: `api` is running"),
            Line::Running { bin: "api".into() }
        );
        assert_eq!(
            o("hyve-orbic: `api` could not start: No such file or directory (os error 2)"),
            Line::CouldNotStart {
                bin: "api".into(),
                why: "No such file or directory (os error 2)".into()
            }
        );
        assert_eq!(
            o("hyve-orbic: the migrations failed: syntax error"),
            Line::MigrationsFailed("syntax error".into())
        );
        assert_eq!(
            o("hyve-orbic: the build of `api` failed; it starts after the next source change"),
            Line::FirstBuildFailed { bin: "api".into() }
        );
        assert_eq!(
            o(
                "hyve-orbic: `notes-app-server` exited (exit status: 101); it starts again after the next source change"
            ),
            Line::Exited {
                bin: "notes-app-server".into(),
                status: "exit status: 101".into()
            }
        );
        assert_eq!(
            o("hyve-orbic: the build of `api` failed; the server keeps running the last build"),
            Line::BuildFailed { bin: "api".into() }
        );
        assert_eq!(
            o(
                "hyve-orbic: watching sources; saving a file rebuilds and restarts the server (Ctrl-C stops)"
            ),
            Line::Watching
        );
        assert!(matches!(
            o("hyve-orbic: codegen failed; a `sql!` it could not cache fails the build:"),
            Line::CodegenFailed(_)
        ));
        assert!(matches!(
            o("hyve-orbic: codegen could not run: not found"),
            Line::CodegenFailed(_)
        ));
        assert_eq!(
            o("Error: Os { code: 48, kind: AddrInUse, message: \"Address already in use\" }"),
            Line::AddrInUse
        );
    }

    #[test]
    fn reworded_lines_pass_through() {
        for line in [
            "hyve-serge: serving web on http://127.0.0.1:8080/",
            "hyve-serge: serving web at 127.0.0.1:8080",
            "hyve-serge: built web in a while",
            "hyve-serge: rebuilt in 0.7s, reloading some pages",
            "hyve-orbic: `api` is up",
            "hyve-orbic: api is running",
            "notes api on http://127.0.0.1:3000/v1",
            "hyve-orbic: codegen: 3 checked, 0 written",
            "serge: rendering on a toaster",
        ] {
            let framework = if line.contains("orbic") || line.starts_with("notes") {
                Framework::Orbic
            } else {
                Framework::Serge
            };
            assert_eq!(classify(framework, line), Line::Other, "{line}");
        }
        // Each tool's lines are its own.
        assert_eq!(o("hyve-serge: built web in 1.0s"), Line::Other);
        assert_eq!(s("hyve-orbic: `api` is running"), Line::Other);
    }
}
