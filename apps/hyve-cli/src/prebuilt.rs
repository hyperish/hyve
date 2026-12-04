//! Tools that `hyve dev` downloads, already built, instead of compiling them
//! with `cargo install` (`docs/01-dx-and-dsl.md` §2, 없는 도구의 설치).
//!
//! A tool is downloaded only when its publisher releases an archive of that
//! version for this machine and `hyve` carries the archive's SHA-256 below.
//! The archive is checked before anything in it is unpacked. Anything else
//! (no archive for this machine, no `curl` or `tar`, no network, another
//! checksum) leaves the tool to `cargo install`, as before.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Where a package's publisher puts its archives, and what is in them.
struct Publisher {
    package: &'static str,
    /// The archive's address; `{version}` and `{target}` are filled in.
    url: &'static str,
    /// The folder inside the archive that holds the programs.
    folder: &'static str,
    /// The programs `cargo install` would put in `bin/`, without `.exe`.
    programs: &'static [&'static str],
}

const PUBLISHERS: &[Publisher] = &[Publisher {
    package: "wasm-bindgen-cli",
    url: "https://github.com/wasm-bindgen/wasm-bindgen/releases/download/{version}/wasm-bindgen-{version}-{target}.tar.gz",
    folder: "wasm-bindgen-{version}-{target}",
    programs: &["wasm-bindgen", "wasm-bindgen-test-runner", "wasm2es6js"],
}];

/// `(package, version, target, SHA-256 of the archive)`. Each was
/// downloaded and hashed when it was added, and matched the publisher's
/// own `.sha256sum` (2026-12-03). The `wasm-bindgen-cli` entries are for the
/// version the templates pin ([`crate::templates::WASM_BINDGEN`]).
const ARCHIVES: &[(&str, &str, &str, &str)] = &[
    (
        "wasm-bindgen-cli",
        "0.2.130",
        "aarch64-apple-darwin",
        "b90ddb9357f584b1af897d58ad77e4cce2b48fc17e2a967bc249a87f72809444",
    ),
    (
        "wasm-bindgen-cli",
        "0.2.130",
        "x86_64-apple-darwin",
        "eb209c115b7cb95832423c1aa3f4d06d6c53f63ef74fc4b6fb79ef0b2eea5f10",
    ),
    (
        "wasm-bindgen-cli",
        "0.2.130",
        "x86_64-unknown-linux-musl",
        "9687f3bb551b9f66f37ed32a40d7913a00f7962db653054e56857bc306c3227f",
    ),
    (
        "wasm-bindgen-cli",
        "0.2.130",
        "aarch64-unknown-linux-musl",
        "99ffc93ce80081b91632e2b539b782821a8f3439ab0fddc645287462b2f55d3d",
    ),
    (
        "wasm-bindgen-cli",
        "0.2.130",
        "x86_64-pc-windows-msvc",
        "844d23f1b56097549b936dd2e0d561fadebc1e8c9e985d5068b6b919654104ad",
    ),
];

/// The archive target whose programs run here. Linux takes the static
/// (musl) build, which runs whatever the C library.
fn here() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Some("aarch64-apple-darwin"),
        ("macos", "x86_64") => Some("x86_64-apple-darwin"),
        ("linux", "x86_64") => Some("x86_64-unknown-linux-musl"),
        ("linux", "aarch64") => Some("aarch64-unknown-linux-musl"),
        ("windows", "x86_64") => Some("x86_64-pc-windows-msvc"),
        _ => None,
    }
}

/// An archive `hyve` may download: where from, its checksum, and what to
/// take out of it.
pub(crate) struct Archive {
    pub(crate) target: &'static str,
    url: String,
    sha256: &'static str,
    folder: String,
    programs: &'static [&'static str],
}

/// The archive of `package` at `version` for this machine, if `hyve`
/// carries its checksum.
pub(crate) fn archive(package: &str, version: &str) -> Option<Archive> {
    let target = here()?;
    let publisher = PUBLISHERS.iter().find(|p| p.package == package)?;
    let &(_, _, _, sha256) = ARCHIVES
        .iter()
        .find(|(p, v, t, _)| *p == package && *v == version && *t == target)?;
    let fill = |s: &str| s.replace("{version}", version).replace("{target}", target);
    Some(Archive {
        target,
        url: fill(publisher.url),
        sha256,
        folder: fill(publisher.folder),
        programs: publisher.programs,
    })
}

impl Archive {
    /// Takes this archive's programs out of `root/bin` again, so that a
    /// `cargo install --root <root>` after it does not refuse to replace
    /// programs it did not install.
    pub(crate) fn remove_from(&self, root: &Path) {
        for program in self.programs {
            let name = format!("{program}{}", std::env::consts::EXE_SUFFIX);
            let _ = std::fs::remove_file(root.join("bin").join(name));
        }
    }
}

/// The programs that download and unpack: `curl` and `tar` from `PATH`
/// (both come with macOS, Windows 10 and later, and most Linux systems).
pub(crate) struct Fetcher {
    curl: PathBuf,
    tar: PathBuf,
}

impl Default for Fetcher {
    fn default() -> Self {
        Fetcher {
            curl: "curl".into(),
            tar: "tar".into(),
        }
    }
}

impl Fetcher {
    /// Downloads `archive`, checks it, and puts its programs in
    /// `root/bin`, where `cargo install --root <root>` would. The work is
    /// done in a folder next to `root`, which is removed afterwards; a
    /// program appears in `bin/` whole or not at all.
    #[cfg(all(test, unix))]
    pub(crate) fn install(&self, archive: &Archive, root: &Path) -> Result<(), String> {
        self.install_until(archive, root, &|| false)
    }

    /// [`Fetcher::install`], stopped when `stop` says so (asked every 50 ms
    /// while `curl` runs): `hyve dev` downloads next to its installs, and
    /// `q` or Ctrl-C must not wait for a slow download.
    pub(crate) fn install_until(
        &self,
        archive: &Archive,
        root: &Path,
        stop: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        let parent = root
            .parent()
            .ok_or_else(|| format!("{} has no parent", root.display()))?;
        let name = root.file_name().unwrap_or_default().to_string_lossy();
        let work = parent.join(format!(".{name}.download-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&work);
        std::fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;
        let done = self.unpack_into(archive, &work, root, stop);
        let _ = std::fs::remove_dir_all(&work);
        done
    }

    fn unpack_into(
        &self,
        archive: &Archive,
        work: &Path,
        root: &Path,
        stop: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        let file = work.join("archive.tar.gz");
        let mut curl = own_group(&mut Command::new(&self.curl))
            .args(["--fail", "--silent", "--show-error", "--location"])
            .args(["--proto", "=https", "--proto-redir", "=https"])
            .args([
                "--connect-timeout",
                "10",
                "--max-time",
                "300",
                "--retry",
                "2",
            ])
            .arg("--output")
            .arg(&file)
            .arg(&archive.url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("could not run curl: {e}"))?;
        // `--silent` leaves only errors and retry notices on stderr, a few
        // lines, so the pipe cannot fill before curl ends.
        let status = loop {
            match curl.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if stop() => {
                    let _ = curl.kill();
                    let _ = curl.wait();
                    return Err("stopped".into());
                }
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(50)),
                Err(e) => return Err(format!("could not wait for curl: {e}")),
            }
        };
        if !status.success() {
            let mut stderr = Vec::new();
            if let Some(mut pipe) = curl.stderr.take() {
                let _ = std::io::Read::read_to_end(&mut pipe, &mut stderr);
            }
            let why = String::from_utf8_lossy(&stderr);
            return Err(format!(
                "downloading {} failed: {}",
                archive.url,
                why.trim().lines().last().unwrap_or("curl failed")
            ));
        }
        let bytes = std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        let got = sha256_hex(&bytes);
        if got != archive.sha256 {
            return Err(format!(
                "{} has SHA-256 {got}, not the {} hyve expects",
                archive.url, archive.sha256
            ));
        }
        let unpacked = work.join("unpacked");
        std::fs::create_dir_all(&unpacked).map_err(|e| format!("{}: {e}", unpacked.display()))?;
        let out = own_group(&mut Command::new(&self.tar))
            .arg("-xzf")
            .arg(&file)
            .arg("-C")
            .arg(&unpacked)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("could not run tar: {e}"))?;
        if !out.status.success() {
            let why = String::from_utf8_lossy(&out.stderr);
            return Err(format!("unpacking the archive failed: {}", why.trim()));
        }
        let from = unpacked.join(&archive.folder);
        let names: Vec<String> = archive
            .programs
            .iter()
            .map(|p| format!("{p}{}", std::env::consts::EXE_SUFFIX))
            .collect();
        if let Some(name) = names.iter().find(|name| !from.join(name).is_file()) {
            return Err(format!("the archive has no `{}/{name}`", archive.folder));
        }
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).map_err(|e| format!("{}: {e}", bin.display()))?;
        for (moved, name) in names.iter().enumerate() {
            // The work folder is next to `root`, so the rename does not
            // cross file systems.
            if let Err(e) = std::fs::rename(from.join(name), bin.join(name)) {
                for name in &names[..moved] {
                    let _ = std::fs::remove_file(bin.join(name));
                }
                return Err(format!("{}: {e}", bin.join(name).display()));
            }
        }
        Ok(())
    }
}

/// `cmd` in a process group of its own, so that the terminal's Ctrl-C,
/// which reaches every process of `hyve`'s group, does not end it: a
/// download is stopped by `hyve` (see [`Fetcher::install_until`]), which can
/// then tell a stop from a failure. If `hyve` is killed outright, `curl`
/// still ends at its `--max-time`.
pub(crate) fn own_group(cmd: &mut Command) -> &mut Command {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NEW_PROCESS_GROUP: Ctrl-C is not delivered to it.
        cmd.creation_flags(0x0000_0200);
    }
    cmd
}

fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let digest = ring::digest::digest(&ring::digest::SHA256, bytes);
    digest
        .as_ref()
        .iter()
        .fold(String::with_capacity(64), |mut hex, b| {
            let _ = write!(hex, "{b:02x}");
            hex
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every archive `hyve` carries is one the templates' versions use, and
    /// every target `here` names has one.
    #[test]
    fn the_templates_wasm_bindgen_has_an_archive_for_every_target() {
        for target in [
            "aarch64-apple-darwin",
            "x86_64-apple-darwin",
            "x86_64-unknown-linux-musl",
            "aarch64-unknown-linux-musl",
            "x86_64-pc-windows-msvc",
        ] {
            assert!(
                ARCHIVES.iter().any(|(p, v, t, _)| *p == "wasm-bindgen-cli"
                    && *v == crate::templates::WASM_BINDGEN
                    && *t == target),
                "{target}"
            );
        }
        for (package, _, _, sha256) in ARCHIVES {
            assert!(PUBLISHERS.iter().any(|p| p.package == *package));
            assert_eq!(sha256.len(), 64);
            assert!(
                sha256
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            );
        }
        if here().is_some() {
            let a = archive("wasm-bindgen-cli", crate::templates::WASM_BINDGEN).unwrap();
            assert!(
                a.url
                    .starts_with("https://github.com/wasm-bindgen/wasm-bindgen/releases/download/")
            );
            assert!(
                a.url.ends_with(&format!("-{}.tar.gz", a.target)),
                "{}",
                a.url
            );
        }
        assert!(archive("wasm-bindgen-cli", "0.0.1").is_none());
        assert!(archive("orbic-cli", "0.1.2").is_none());
    }

    #[test]
    fn sha256_is_lower_case_hex() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[cfg(unix)]
    mod unix {
        use super::super::*;
        use std::os::unix::fs::PermissionsExt;
        use std::sync::atomic::{AtomicU32, Ordering};

        fn temp() -> PathBuf {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!(
                "hyve-prebuilt-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            dir
        }

        fn script(path: &Path, body: &str) {
            std::fs::write(path, format!("#!/bin/sh\n{body}")).unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        /// An archive like the publisher's, a `curl` that serves it from
        /// disk (and logs what it was asked), and an archive entry for it.
        fn served(dir: &Path, programs: &'static [&'static str]) -> (Fetcher, Archive) {
            let src = dir.join("src/tool-1.0-here");
            std::fs::create_dir_all(&src).unwrap();
            for p in programs {
                script(&src.join(p), &format!("echo {p} 1.0\n"));
            }
            std::fs::write(src.join("README.md"), "not a program").unwrap();
            let tgz = dir.join("tool.tar.gz");
            let made = Command::new("tar")
                .arg("-czf")
                .arg(&tgz)
                .arg("-C")
                .arg(dir.join("src"))
                .arg("tool-1.0-here")
                .status()
                .unwrap();
            assert!(made.success());
            let curl = dir.join("curl");
            script(
                &curl,
                &format!(
                    "echo \"$@\" >> {log}\n\
                     while [ \"$1\" != --output ]; do shift; done\n\
                     cp {tgz} \"$2\"\n",
                    log = dir.join("curl.log").display(),
                    tgz = tgz.display()
                ),
            );
            let archive = Archive {
                target: "here",
                url: "https://example.invalid/tool-1.0-here.tar.gz".into(),
                sha256: Box::leak(sha256_hex(&std::fs::read(&tgz).unwrap()).into_boxed_str()),
                folder: "tool-1.0-here".into(),
                programs,
            };
            (
                Fetcher {
                    curl,
                    tar: "tar".into(),
                },
                archive,
            )
        }

        #[test]
        fn installs_the_programs_of_a_checked_archive() {
            let dir = temp();
            let (fetcher, archive) = served(&dir, &["tool", "tool-helper"]);
            let root = dir.join("hyve-tools/tool-cli-1.0");
            fetcher.install(&archive, &root).unwrap();
            for p in ["tool", "tool-helper"] {
                let out = Command::new(root.join("bin").join(p)).output().unwrap();
                assert_eq!(String::from_utf8_lossy(&out.stdout), format!("{p} 1.0\n"));
            }
            // Only the programs, and the work folder is gone.
            assert!(!root.join("bin/README.md").exists());
            let left: Vec<_> = std::fs::read_dir(dir.join("hyve-tools"))
                .unwrap()
                .map(|e| e.unwrap().file_name())
                .collect();
            assert_eq!(left, ["tool-cli-1.0"]);
            // Over HTTPS only, failing on an HTTP error.
            let log = std::fs::read_to_string(dir.join("curl.log")).unwrap();
            assert!(log.contains("--fail"), "{log}");
            assert!(log.contains("--proto =https --proto-redir =https"), "{log}");
            assert!(log.contains(&archive.url), "{log}");

            // Taken out again, for a `cargo install` into the same folder.
            archive.remove_from(&root);
            assert_eq!(std::fs::read_dir(root.join("bin")).unwrap().count(), 0);
        }

        #[test]
        fn an_archive_with_another_checksum_is_not_unpacked() {
            let dir = temp();
            let (fetcher, mut archive) = served(&dir, &["tool"]);
            archive.sha256 = "0000000000000000000000000000000000000000000000000000000000000000";
            let root = dir.join("hyve-tools/tool-cli-1.0");
            let e = fetcher.install(&archive, &root).unwrap_err();
            assert!(e.contains("has SHA-256"), "{e}");
            assert!(e.contains("not the 0000"), "{e}");
            assert!(!root.exists());
            assert_eq!(
                std::fs::read_dir(dir.join("hyve-tools")).unwrap().count(),
                0
            );
        }

        #[test]
        fn a_failed_download_or_a_missing_program_is_an_error() {
            let dir = temp();
            let (mut fetcher, archive) = served(&dir, &["tool"]);
            let root = dir.join("hyve-tools/tool-cli-1.0");

            let failing = dir.join("failing-curl");
            script(
                &failing,
                "echo 'curl: (6) Could not resolve host' >&2\nexit 6\n",
            );
            let real = std::mem::replace(&mut fetcher.curl, failing);
            let e = fetcher.install(&archive, &root).unwrap_err();
            assert!(e.contains("Could not resolve host"), "{e}");

            fetcher.curl = dir.join("no-such-curl");
            let e = fetcher.install(&archive, &root).unwrap_err();
            assert!(e.contains("could not run curl"), "{e}");

            fetcher.curl = real;
            let wanting = Archive {
                programs: &["tool", "absent"],
                ..archive
            };
            let e = fetcher.install(&wanting, &root).unwrap_err();
            assert!(e.contains("no `tool-1.0-here/absent`"), "{e}");
        }
    }
}
