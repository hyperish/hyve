//! `hyve dev --timings` (design §G6): where the time to "ready" went, as
//! JSON in `target/hyve/dev-timings.json`, so that two runs compare.

use std::fmt::Write;
use std::time::Duration;

use crate::dev::board::{Kind, TargetTiming, duration};

/// What `--timings` writes.
pub(crate) struct Timings<'a> {
    /// "Ready in", if everything became ready.
    pub(crate) ready: Option<Duration>,
    /// Steps before the stages: `lock`, `tools`.
    pub(crate) phases: &'a [(&'static str, Duration)],
    /// `hyve`'s own jobs (installs) and how long each took.
    pub(crate) jobs: &'a [(String, Duration)],
    pub(crate) targets: &'a [TargetTiming],
}

fn ms(d: Option<Duration>) -> String {
    d.map_or_else(|| "null".into(), |d| d.as_millis().to_string())
}

fn string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn kind(k: Kind) -> &'static str {
    match k {
        Kind::Page => "page",
        Kind::Window => "window",
        Kind::Server => "server",
    }
}

/// The JSON document.
pub(crate) fn json(t: &Timings<'_>) -> String {
    let mut out = String::from("{\n");
    let _ = writeln!(out, "  \"hyve\": {},", string(env!("CARGO_PKG_VERSION")));
    let _ = writeln!(out, "  \"ready_ms\": {},", ms(t.ready));
    let phases: Vec<String> = t
        .phases
        .iter()
        .map(|(name, d)| format!("{}: {}", string(name), d.as_millis()))
        .collect();
    let _ = writeln!(out, "  \"phases_ms\": {{{}}},", phases.join(", "));
    let jobs: Vec<String> = t
        .jobs
        .iter()
        .map(|(name, d)| {
            format!(
                "    {{\"job\": {}, \"ms\": {}}}",
                string(name),
                d.as_millis()
            )
        })
        .collect();
    if jobs.is_empty() {
        out.push_str("  \"jobs\": [],\n");
    } else {
        let _ = writeln!(out, "  \"jobs\": [\n{}\n  ],", jobs.join(",\n"));
    }
    let targets: Vec<String> = t
        .targets
        .iter()
        .map(|target| {
            format!(
                "    {{\"label\": {}, \"kind\": \"{}\", \"url\": {}, \"ready_ms\": {}}}",
                string(&target.label),
                kind(target.kind),
                target.url.as_deref().map_or_else(|| "null".into(), string),
                ms(target.ready)
            )
        })
        .collect();
    if targets.is_empty() {
        out.push_str("  \"targets\": []\n");
    } else {
        let _ = writeln!(out, "  \"targets\": [\n{}\n  ]", targets.join(",\n"));
    }
    out.push_str("}\n");
    out
}

/// One line: `ready 524 ms · lock 0.41 s · web 350 ms · api 520 ms`, the
/// parts between `dot`s.
pub(crate) fn summary(
    ready: Option<Duration>,
    phases: &[(&'static str, Duration)],
    targets: &[TargetTiming],
    dot: &str,
) -> String {
    let mut parts = vec![match ready {
        Some(d) => format!("ready {}", duration(d)),
        None => "not ready".to_owned(),
    }];
    parts.extend(phases.iter().map(|(n, d)| format!("{n} {}", duration(*d))));
    parts.extend(
        targets
            .iter()
            .filter_map(|t| Some(format!("{} {}", t.label, duration(t.ready?)))),
    );
    parts.join(&format!(" {dot} "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_json_has_every_number() {
        let targets = [
            TargetTiming {
                label: "web".into(),
                kind: Kind::Page,
                url: Some("http://127.0.0.1:18080/".into()),
                ready: Some(Duration::from_millis(350)),
            },
            TargetTiming {
                label: "api \"v2\"".into(),
                kind: Kind::Server,
                url: None,
                ready: None,
            },
        ];
        let jobs = [("orbic-cli 0.1.2".to_owned(), Duration::from_secs(19))];
        let phases = [("lock", Duration::from_millis(410))];
        let text = json(&Timings {
            ready: Some(Duration::from_millis(524)),
            phases: &phases,
            jobs: &jobs,
            targets: &targets,
        });
        assert!(text.contains("\"ready_ms\": 524,"), "{text}");
        assert!(text.contains("\"phases_ms\": {\"lock\": 410},"), "{text}");
        assert!(
            text.contains("{\"job\": \"orbic-cli 0.1.2\", \"ms\": 19000}"),
            "{text}"
        );
        assert!(
            text.contains("{\"label\": \"web\", \"kind\": \"page\", \"url\": \"http://127.0.0.1:18080/\", \"ready_ms\": 350}"),
            "{text}"
        );
        assert!(
            text.contains("{\"label\": \"api \\\"v2\\\"\", \"kind\": \"server\", \"url\": null, \"ready_ms\": null}"),
            "{text}"
        );
        // It parses.
        assert!(
            hyve_serde::from_json::<hyve_core::Value>(&text).is_ok(),
            "{text}"
        );
        assert_eq!(
            summary(Some(Duration::from_millis(524)), &phases, &targets, "·"),
            "ready 524 ms · lock 410 ms · web 350 ms"
        );
        assert_eq!(
            summary(None, &phases, &targets, "-"),
            "not ready - lock 410 ms - web 350 ms"
        );
        let empty = json(&Timings {
            ready: None,
            phases: &[],
            jobs: &[],
            targets: &[],
        });
        assert!(
            hyve_serde::from_json::<hyve_core::Value>(&empty).is_ok(),
            "{empty}"
        );
    }
}
