//! `hyve init` templates (`docs/01-dx-and-dsl.md` §2). The files live in
//! `templates/<name>/` with a `.tmpl` suffix (so cargo does not take a
//! template's `Cargo.toml` for a package of its own) and placeholders:
//! `{{name}}` the package name, `{{crate}}` its Rust name, and the versions
//! the template was verified with.

/// The template names, the default first.
pub(crate) const TEMPLATES: [&str; 3] = ["fullstack", "serge-app", "orbic-service"];

/// The versions the templates pin, verified with this release of `hyve`
/// (`docs/01-dx-and-dsl.md` §2: the versions a template writes are the ones
/// tested with that CLI release).
pub(crate) const HYVE: &str = env!("CARGO_PKG_VERSION");
pub(crate) const ORBIC: &str = "0.1.2";
pub(crate) const SERGE: &str = "0.1.2";
/// serge's `wasm-bindgen`: the CLI that builds the page must match it.
pub(crate) const WASM_BINDGEN: &str = "0.2.130";

macro_rules! files {
    ($dir:literal: $($path:literal),* $(,)?) => {
        &[$(($path, include_str!(concat!("../templates/", $dir, "/", $path, ".tmpl")))),*]
    };
}

const FULLSTACK: &[(&str, &str)] = files!("fullstack":
    "Cargo.toml", "hyve.toml", "README.md", "gitignore", "migrations/0001_notes.sql",
    "src/lib.rs", "src/notes.rs", "src/main.rs", "src/bin/server.rs", "tests/notes.rs",
);
const SERGE_APP: &[(&str, &str)] = files!("serge-app":
    "Cargo.toml", "README.md", "gitignore", "src/lib.rs", "src/main.rs",
);
const ORBIC_SERVICE: &[(&str, &str)] = files!("orbic-service":
    "Cargo.toml", "hyve.toml", "README.md", "gitignore", "migrations/0001_notes.sql",
    "src/lib.rs", "src/main.rs",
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
    /// are that executable), and `cdylib`, the library the browser and
    /// Android load.
    fn conditions(self) -> [(&'static str, bool); 6] {
        [
            ("web", self.web),
            ("desktop", self.desktop),
            ("ios", self.ios),
            ("android", self.android),
            ("bin", self.desktop || self.ios),
            ("cdylib", self.web || self.android),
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

/// The files of `template` for package `name`: (path, contents). `platforms`
/// is where its UI runs; `orbic-service` has none.
pub(crate) fn render(template: &str, name: &str, platforms: Platforms) -> Vec<(String, String)> {
    let files = match template {
        "fullstack" => FULLSTACK,
        "serge-app" => SERGE_APP,
        "orbic-service" => ORBIC_SERVICE,
        other => unreachable!("unknown template `{other}`"),
    };
    let ui = matches!(template, "fullstack" | "serge-app");
    let platforms = if ui { platforms } else { Platforms::default() };
    let conditions = platforms.conditions();
    let bin = platforms.desktop || platforms.ios;
    let ios: &[(&str, &str)] = if ui && platforms.ios {
        files!("mobile": "ios/App.xcodeproj/project.pbxproj", "ios/App.xcodeproj/xcshareddata/xcschemes/App.xcscheme", "ios/build-rust.sh", "ios/ExportOptions.plist")
    } else {
        &[]
    };
    let krate = name.replace('-', "_");
    let bundle_name = name.replace('_', "-").to_ascii_lowercase();
    files
        .iter()
        .chain(ios)
        // The app's own executable is written only for a platform that
        // runs it.
        .filter(|(path, _)| !(ui && *path == "src/main.rs") || bin)
        .map(|(path, text)| {
            let path = if *path == "gitignore" {
                ".gitignore".to_owned()
            } else {
                (*path).to_owned()
            };
            let text = conditional(text, &conditions)
                .replace("{{name}}", name)
                .replace("{{crate}}", &krate)
                .replace("{{bundle_name}}", &bundle_name)
                .replace("{{web}}", if platforms.web { "true" } else { "false" })
                .replace(
                    "{{desktop}}",
                    if platforms.desktop { "true" } else { "false" },
                )
                .replace("{{platforms}}", &platforms.names().join(", "))
                .replace("{{hyve}}", HYVE)
                .replace("{{orbic}}", ORBIC)
                .replace("{{serge}}", SERGE)
                .replace("{{wasm_bindgen}}", WASM_BINDGEN);
            (path, text)
        })
        .collect()
}

/// Whether `name` can be a package name (and, with `-` as `_`, a crate
/// name): ASCII letters, digits, `-` and `_`, starting with a letter.
pub(crate) fn valid_name(name: &str) -> bool {
    const RESERVED: [&str; 9] = [
        "test",
        "core",
        "std",
        "alloc",
        "proc_macro",
        "self",
        "super",
        "crate",
        "hyve",
    ];
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && !RESERVED.contains(&name.replace('-', "_").as_str())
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

    #[test]
    fn every_placeholder_is_filled() {
        for t in TEMPLATES {
            for platforms in every_choice() {
                for (path, text) in render(t, "my-app", platforms) {
                    assert!(!text.contains("{{"), "{t}/{path} for {platforms:?}: {text}");
                    assert!(!path.ends_with(".tmpl"), "{t}/{path}");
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
        for t in ["fullstack", "serge-app"] {
            for platforms in every_choice() {
                let files = render(t, "my-app", platforms);
                let manifest = file(&files, "Cargo.toml").unwrap();
                let lib = file(&files, "src/lib.rs").unwrap();
                let why = format!("{t} for {platforms:?}:\n{manifest}");
                assert_eq!(
                    files.iter().any(|(p, _)| p.starts_with("ios/")),
                    platforms.ios,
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
                    file(&files, "src/main.rs").is_some(),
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

    #[test]
    fn the_package_and_crate_names_are_filled_in() {
        let files = render("orbic-service", "my-app", Platforms::default());
        let manifest = &files.iter().find(|(p, _)| p == "Cargo.toml").unwrap().1;
        assert!(manifest.contains("name = \"my-app\""), "{manifest}");
        assert!(
            manifest.contains(&format!(
                "hyve = {{ version = \"={HYVE}\", default-features = false }}"
            )),
            "{manifest}"
        );
        let main = &files.iter().find(|(p, _)| p == "src/main.rs").unwrap().1;
        assert!(main.contains("my_app::app(db, cache)"), "{main}");
        assert!(files.iter().any(|(p, _)| p == ".gitignore"));
    }

    /// The `hyve` package turns its command on by default so that `cargo
    /// install hyve` works. An app that left the default on would compile
    /// what the command depends on.
    #[test]
    fn no_template_builds_the_command_into_the_app() {
        for t in TEMPLATES {
            let files = render(t, "my-app", Platforms::from_flags([true; 4]));
            let manifest = &files.iter().find(|(p, _)| p == "Cargo.toml").unwrap().1;
            let lines: Vec<&str> = manifest
                .lines()
                .filter(|line| line.starts_with("hyve = "))
                .collect();
            assert!(!lines.is_empty(), "{t}: {manifest}");
            for line in lines {
                assert!(line.contains("default-features = false"), "{t}: {line}");
            }
        }
    }

    #[test]
    fn names() {
        for ok in ["app", "my-app", "my_app2", "A1"] {
            assert!(valid_name(ok), "{ok}");
        }
        for bad in [
            "", "1app", "-app", "my app", "my.app", "test", "std", "hyve", "é",
        ] {
            assert!(!valid_name(bad), "{bad}");
        }
    }
}
