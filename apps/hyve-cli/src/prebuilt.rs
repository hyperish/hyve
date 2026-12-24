//! Tools that `hyve dev` downloads, already built, instead of compiling them
//! with `cargo install` (`docs/01-dx-and-dsl.md` §2, 없는 도구의 설치).
//!
//! A tool is downloaded only when its publisher releases an archive of that
//! version for this machine and `hyve` can check it: `wasm-bindgen-cli` by
//! a SHA-256 `hyve` carries ([`ARCHIVES`]), the frameworks' own tools by the
//! release's `SHA256SUMS`, signed with the hyperish release key
//! ([`HYPERISH_KEYS`]). The archive is checked before anything in it is
//! unpacked. Anything else (no archive for this machine, no `curl` or `tar`,
//! no network, another checksum, a missing or wrong signature) leaves the
//! tool to `cargo install`, as before.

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
    /// How `hyve` checks an archive of it.
    trust: Trust,
}

/// How `hyve` checks a publisher's archives.
enum Trust {
    /// Only the archives in [`ARCHIVES`], by their SHA-256.
    Table,
    /// From version `since` on (a plain `major.minor.patch`; pre-releases
    /// have no archives), any archive that the release's `SHA256SUMS`
    /// lists, once that list's signature checks out against one of
    /// [`HYPERISH_KEYS`]. `sums` is the list's address, filled in like the
    /// archive's; the signature is at `<sums>.sig`, the 64-byte Ed25519
    /// signature (RFC 8032) of the list's bytes.
    Signed {
        sums: &'static str,
        since: (u64, u64, u64),
    },
}

const PUBLISHERS: &[Publisher] = &[
    Publisher {
        package: "wasm-bindgen-cli",
        url: "https://github.com/wasm-bindgen/wasm-bindgen/releases/download/{version}/wasm-bindgen-{version}-{target}.tar.gz",
        folder: "wasm-bindgen-{version}-{target}",
        programs: &["wasm-bindgen", "wasm-bindgen-test-runner", "wasm2es6js"],
        trust: Trust::Table,
    },
    // The frameworks' tools, from the binaries workflow of each repository
    // (0.1.4 is the first release it builds): a gzip tar for every target of
    // `here` (Windows too), one folder holding the program and LICENSE, and
    // a signed `SHA256SUMS` beside them, all assets of the GitHub release
    // `v<version>`.
    Publisher {
        package: "orbic-cli",
        url: "https://github.com/hyperish/orbic/releases/download/v{version}/orbic-cli-{version}-{target}.tar.gz",
        folder: "orbic-cli-{version}-{target}",
        programs: &["hyve-orbic"],
        trust: Trust::Signed {
            sums: "https://github.com/hyperish/orbic/releases/download/v{version}/SHA256SUMS",
            since: (0, 1, 4),
        },
    },
    Publisher {
        package: "serge-cli",
        url: "https://github.com/hyperish/serge/releases/download/v{version}/serge-cli-{version}-{target}.tar.gz",
        folder: "serge-cli-{version}-{target}",
        programs: &["hyve-serge"],
        trust: Trust::Signed {
            sums: "https://github.com/hyperish/serge/releases/download/v{version}/SHA256SUMS",
            since: (0, 1, 4),
        },
    },
];

/// The public halves (raw 32 bytes, in hex) of the Ed25519 keys whose
/// signature on a release's `SHA256SUMS` lets `hyve` download the
/// frameworks' tools. The binaries workflow of `orbic` and `serge` signs
/// with the private half, which exists only as the secret
/// `HYVE_TOOLS_SIGNING_KEY` of both repositories' GitHub environment
/// `release`, which only `main` may use (made 2026-12-05, with no other
/// copy; decision record #7).
///
/// A new key goes in here, beside the old one, before releases are signed
/// with it (then the secret and the workflows' `PUBLIC_KEY` change). A
/// release carries one signature, so a `hyve` from before the new key
/// compiles what the new key signs. A leaked key comes out, but every
/// `hyve` already installed keeps trusting it. With none, the tools are
/// compiled.
const HYPERISH_KEYS: &[&str] =
    &["251e301bb1393894fb77a052007d4b7a3523362787385963934831f7bc9326a5"];

/// `(package, version, target, SHA-256 of the archive)`, for the
/// publishers checked by [`Trust::Table`]. Each was downloaded and hashed
/// when it was added, and matched the publisher's own `.sha256sum`
/// (2026-12-03). The `wasm-bindgen-cli` entries are for the version the
/// templates pin ([`crate::templates::WASM_BINDGEN`]). `orbic-cli` and
/// `serge-cli` have none: their releases are signed ([`Trust::Signed`]).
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

/// An archive `hyve` may download: where from, how it is checked, and
/// what to take out of it.
pub(crate) struct Archive {
    pub(crate) target: &'static str,
    url: String,
    check: Check,
    folder: String,
    programs: &'static [&'static str],
}

/// How a downloaded archive is checked before anything in it is unpacked.
enum Check {
    /// Its SHA-256 is this ([`Trust::Table`]).
    Sha256(&'static str),
    /// The list at `sums`, signed by one of `keys` (`<sums>.sig`), gives
    /// its SHA-256 on the one line for `file`, the archive's file name
    /// ([`Trust::Signed`]).
    Signed {
        sums: String,
        file: String,
        keys: &'static [&'static str],
    },
}

/// The archive of `package` at `version` for this machine, if its
/// publisher releases one `hyve` can check.
pub(crate) fn archive(package: &str, version: &str) -> Option<Archive> {
    let target = here()?;
    let publisher = PUBLISHERS.iter().find(|p| p.package == package)?;
    let check = match publisher.trust {
        Trust::Table => {
            let &(_, _, _, sha256) = ARCHIVES
                .iter()
                .find(|(p, v, t, _)| *p == package && *v == version && *t == target)?;
            Check::Sha256(sha256)
        }
        Trust::Signed { .. } => signed(publisher, version, target, HYPERISH_KEYS)?,
    };
    Some(publisher.archive(version, target, check))
}

/// The check of `publisher`'s archive of `version` for `target` against
/// its release's signed `SHA256SUMS`: none when `keys` is empty, the
/// publisher's archives are not signed, or `version` is not a plain version
/// from its first signed release on.
fn signed(
    publisher: &Publisher,
    version: &str,
    target: &str,
    keys: &'static [&'static str],
) -> Option<Check> {
    let Trust::Signed { sums, since } = publisher.trust else {
        return None;
    };
    if keys.is_empty() || plain_version(version)? < since {
        return None;
    }
    let url = publisher.fill(publisher.url, version, target);
    Some(Check::Signed {
        sums: publisher.fill(sums, version, target),
        file: url.rsplit('/').next()?.to_owned(),
        keys,
    })
}

/// `(major, minor, patch)` of a version that has nothing else (no
/// pre-release or build part).
fn plain_version(version: &str) -> Option<(u64, u64, u64)> {
    let mut parts = [0u64; 3];
    let mut fields = version.split('.');
    for part in &mut parts {
        let field = fields.next()?;
        if field.is_empty() || !field.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *part = field.parse().ok()?;
    }
    fields
        .next()
        .is_none()
        .then_some((parts[0], parts[1], parts[2]))
}

impl Publisher {
    fn fill(&self, s: &str, version: &str, target: &str) -> String {
        s.replace("{version}", version).replace("{target}", target)
    }

    /// Its archive of `version` for `target`, checked by `check`.
    fn archive(&self, version: &str, target: &'static str, check: Check) -> Archive {
        Archive {
            target,
            url: self.fill(self.url, version, target),
            check,
            folder: self.fill(self.folder, version, target),
            programs: self.programs,
        }
    }
}

impl Archive {
    /// What its check found once it passed, for the screen: `SHA-256
    /// matched` or `signature verified`.
    pub(crate) fn checked(&self) -> &'static str {
        match self.check {
            Check::Sha256(_) => "SHA-256 matched",
            Check::Signed { .. } => "signature verified",
        }
    }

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
        let (sums, signature) = (work.join("SHA256SUMS"), work.join("SHA256SUMS.sig"));
        // What to download, in order: a signed archive's signature and list
        // first (small, and their absence ends the run before the archive).
        let mut fetch: Vec<(String, &Path)> = Vec::new();
        if let Check::Signed { sums: url, .. } = &archive.check {
            fetch.push((format!("{url}.sig"), signature.as_path()));
            fetch.push((url.clone(), sums.as_path()));
        }
        fetch.push((archive.url.clone(), file.as_path()));
        // A download that stays under 1 KB/s for 15 seconds ends (curl's
        // exit 28, a timeout) and falls back to `cargo install`; one that
        // stalls from the start ends 15 seconds after it connected (the
        // connect takes up to 10). `--retry` retries timeouts too, so it may
        // only start a retry in the first 10 seconds: a quick HTTP 408, 429,
        // 500, 502, 503 or 504 is still retried, but a stall, or a connect
        // that used its whole 10 seconds, is not (each retry would cost that
        // wait again; with `--max-time` alone, which counts each attempt, one
        // download could cost 3 × 300).
        let mut command = Command::new(&self.curl);
        let curl = own_group(&mut command);
        curl.args(["--fail", "--silent", "--show-error", "--location"]);
        // With several addresses, curl otherwise goes on after a failed one
        // and exits with the last one's status. Only then: a curl older than
        // 7.52 does not know the option, and one address needs none.
        if fetch.len() > 1 {
            curl.arg("--fail-early");
        }
        curl.args(["--proto", "=https", "--proto-redir", "=https"])
            .args([
                "--connect-timeout",
                "10",
                "--max-time",
                "300",
                "--speed-limit",
                "1024",
                "--speed-time",
                "15",
                "--retry",
                "2",
                "--retry-max-time",
                "10",
            ]);
        for (url, path) in &fetch {
            curl.arg("--output").arg(path).arg(url);
        }
        let mut curl = curl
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
            let what = match &archive.check {
                Check::Sha256(_) => archive.url.clone(),
                Check::Signed { .. } => format!("{} or its signed SHA256SUMS", archive.url),
            };
            return Err(format!(
                "downloading {what} failed: {}",
                why.trim().lines().last().unwrap_or("curl failed")
            ));
        }
        let bytes = std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        let got = sha256_hex(&bytes);
        match &archive.check {
            Check::Sha256(want) if got != *want => {
                return Err(format!(
                    "{} has SHA-256 {got}, not the {want} hyve expects",
                    archive.url
                ));
            }
            Check::Sha256(_) => {}
            Check::Signed {
                sums: url,
                file: name,
                keys,
            } => {
                let want = signed_sha256(&sums, &signature, url, name, keys)?;
                if got != want {
                    return Err(format!(
                        "{} has SHA-256 {got}, not the {want} its signed SHA256SUMS lists",
                        archive.url
                    ));
                }
            }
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
/// still ends at its `--max-time`, or sooner when the download stalls
/// (`--speed-time`).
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

/// The SHA-256 that the list at `sums` gives for the file `name`, once the
/// list's signature at `signature` checks out against one of `keys`. `url`
/// is the list's address, for the reasons.
fn signed_sha256(
    sums: &Path,
    signature: &Path,
    url: &str,
    name: &str,
    keys: &[&str],
) -> Result<String, String> {
    /// A list of five archives is well under 1 KiB (562 bytes at 0.1.4).
    const MAX_SUMS: u64 = 64 * 1024;
    let size = |path: &Path| {
        std::fs::metadata(path)
            .map(|m| m.len())
            .map_err(|e| format!("{}: {e}", path.display()))
    };
    if size(signature)? != 64 {
        return Err(format!("{url}.sig is not a 64-byte Ed25519 signature"));
    }
    if size(sums)? > MAX_SUMS {
        return Err(format!("{url} is larger than {MAX_SUMS} bytes"));
    }
    let read = |path: &Path| std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()));
    let (list, signature) = (read(sums)?, read(signature)?);
    if !verified(keys, &list, &signature) {
        return Err(format!("{url} is not signed by the hyperish release key"));
    }
    listed_sha256(&list, name).map_err(|why| format!("{url} {why}"))
}

/// Whether `signature` is the Ed25519 signature of `message` by one of
/// `keys` (public halves, hex).
fn verified(keys: &[&str], message: &[u8], signature: &[u8]) -> bool {
    use ring::signature::{ED25519, UnparsedPublicKey};
    keys.iter().filter_map(|key| unhex(key)).any(|key| {
        UnparsedPublicKey::new(&ED25519, key)
            .verify(message, signature)
            .is_ok()
    })
}

/// The SHA-256 a `SHA256SUMS` list gives for the file `name`. Every line is
/// `<lower-case hex SHA-256>  <file name>` (what `sha256sum` writes), ending
/// in a new line, and `name` is on exactly one.
fn listed_sha256(list: &[u8], name: &str) -> Result<String, String> {
    let text = std::str::from_utf8(list).map_err(|_| "is not text".to_owned())?;
    let lines = text
        .strip_suffix('\n')
        .ok_or_else(|| "does not end in a new line".to_owned())?;
    let mut found = Vec::new();
    for (n, line) in lines.split('\n').enumerate() {
        let entry = line.split_once("  ").filter(|(sha256, file)| {
            sha256.len() == 64
                && sha256
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
                && !file.is_empty()
                && !file.contains(|c: char| c.is_whitespace() || c.is_control())
        });
        let Some((sha256, file)) = entry else {
            return Err(format!("has a malformed line {}", n + 1));
        };
        if file == name {
            found.push(sha256);
        }
    }
    match found[..] {
        [sha256] => Ok(sha256.to_owned()),
        [] => Err(format!("does not list {name}")),
        _ => Err(format!("lists {name} {} times", found.len())),
    }
}

/// The bytes of a hex string, two digits each.
fn unhex(hex: &str) -> Option<Vec<u8>> {
    if hex.len() % 2 != 0 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
        .collect()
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
pub(crate) mod tests {
    use super::*;

    /// The targets `here` names.
    const TARGETS: [&str; 5] = [
        "aarch64-apple-darwin",
        "x86_64-apple-darwin",
        "x86_64-unknown-linux-musl",
        "aarch64-unknown-linux-musl",
        "x86_64-pc-windows-msvc",
    ];

    /// Every archive `hyve` carries is one the templates' versions use, and
    /// every target `here` names has one.
    #[test]
    fn the_templates_wasm_bindgen_has_an_archive_for_every_target() {
        for target in TARGETS {
            assert!(
                ARCHIVES.iter().any(|(p, v, t, _)| *p == "wasm-bindgen-cli"
                    && *v == crate::templates::WASM_BINDGEN
                    && *t == target),
                "{target}"
            );
        }
        for (package, _, _, sha256) in ARCHIVES {
            assert!(
                PUBLISHERS
                    .iter()
                    .any(|p| p.package == *package && matches!(p.trust, Trust::Table)),
                "{package}"
            );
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

    /// `<package> <version> <target>` for each target `here` names that a
    /// `(package, version)` of `rows` has no archive for.
    fn incomplete(rows: &[(&str, &str, &str, &str)]) -> Vec<String> {
        let mut missing = Vec::new();
        for (package, version, _, _) in rows {
            for target in TARGETS {
                let row = format!("{package} {version} {target}");
                if !rows
                    .iter()
                    .any(|(p, v, t, _)| p == package && v == version && *t == target)
                    && !missing.contains(&row)
                {
                    missing.push(row);
                }
            }
        }
        missing
    }

    /// The tools with rows in `rows` but none for the version the
    /// templates pin. Only `wasm-bindgen-cli` is checked by the table.
    fn unpinned(rows: &[(&str, &str, &str, &str)]) -> Vec<&'static str> {
        [("wasm-bindgen-cli", crate::templates::WASM_BINDGEN)]
            .into_iter()
            .filter(|(package, pinned)| {
                rows.iter().any(|(p, ..)| p == package)
                    && !rows.iter().any(|(p, v, ..)| p == package && v == pinned)
            })
            .map(|(package, _)| package)
            .collect()
    }

    /// A version `hyve` carries any archive of has one for every target
    /// `here` names, so no machine compiles what another downloads. A tool
    /// with archives has one of the version the templates pin, so a new
    /// project downloads it; rows of older versions may stay, so that
    /// older projects still download theirs.
    #[test]
    fn every_version_with_an_archive_has_all_five_and_the_templates_one() {
        assert_eq!(incomplete(ARCHIVES), Vec::<String>::new());
        assert_eq!(unpinned(ARCHIVES), Vec::<&str>::new());

        // What the two catch, on rows made up for it.
        let sha256 = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let all = |package, version| TARGETS.map(|target| (package, version, target, sha256));
        let mut rows = all("wasm-bindgen-cli", crate::templates::WASM_BINDGEN).to_vec();
        rows.extend(all("wasm-bindgen-cli", "0.0.1"));
        assert_eq!(incomplete(&rows), Vec::<String>::new());
        assert_eq!(unpinned(&rows), Vec::<&str>::new());
        rows.retain(|&(p, v, t, _)| (p, v, t) != ("wasm-bindgen-cli", "0.0.1", TARGETS[4]));
        assert_eq!(
            incomplete(&rows),
            [format!("wasm-bindgen-cli 0.0.1 {}", TARGETS[4])]
        );
        let old = all("wasm-bindgen-cli", "0.0.1");
        assert_eq!(incomplete(&old), Vec::<String>::new());
        assert_eq!(unpinned(&old), ["wasm-bindgen-cli"]);
    }

    /// `orbic-cli` and `serge-cli` come from where their repositories'
    /// binaries workflow puts them: `<package>-<version>-<target>.tar.gz`
    /// on the GitHub release `v<version>`, holding the program in a folder
    /// of the same name, with the signed `SHA256SUMS` beside it. 0.1.4 is
    /// the first release with them.
    #[test]
    fn the_frameworks_tools_are_where_their_releases_put_them() {
        for (package, repo, program) in [
            ("orbic-cli", "orbic", "hyve-orbic"),
            ("serge-cli", "serge", "hyve-serge"),
        ] {
            let publisher = PUBLISHERS.iter().find(|p| p.package == package).unwrap();
            for target in TARGETS {
                let check = signed(publisher, "0.1.4", target, HYPERISH_KEYS).unwrap();
                let a = publisher.archive("0.1.4", target, check);
                let release =
                    format!("https://github.com/hyperish/{repo}/releases/download/v0.1.4");
                assert_eq!(a.url, format!("{release}/{package}-0.1.4-{target}.tar.gz"));
                assert_eq!(a.folder, format!("{package}-0.1.4-{target}"));
                assert_eq!(a.programs, [program]);
                let Check::Signed { sums, file, keys } = &a.check else {
                    panic!("{package} is not signed");
                };
                assert_eq!(sums, &format!("{release}/SHA256SUMS"));
                assert_eq!(file, &format!("{package}-0.1.4-{target}.tar.gz"));
                assert_eq!(*keys, HYPERISH_KEYS);
                assert_eq!(a.checked(), "signature verified");
            }
            // Before 0.1.4, a pre-release, or with no key: compiled.
            for version in ["0.1.3", "0.0.9", "0.1.4-alpha.1", "0.1.4+build", "0.1", "x"] {
                assert!(
                    signed(publisher, version, TARGETS[0], HYPERISH_KEYS).is_none(),
                    "{version}"
                );
            }
            for version in ["0.1.10", "0.2.0", "1.0.0"] {
                assert!(
                    signed(publisher, version, TARGETS[0], HYPERISH_KEYS).is_some(),
                    "{version}"
                );
            }
            assert!(signed(publisher, "0.1.4", TARGETS[0], &[]).is_none());
            if here().is_some() {
                assert!(archive(package, "0.1.4").is_some());
                assert!(archive(package, "0.1.3").is_none());
            }
        }
        let table = PUBLISHERS
            .iter()
            .find(|p| p.package == "wasm-bindgen-cli")
            .unwrap();
        assert!(signed(table, "0.2.130", TARGETS[0], HYPERISH_KEYS).is_none());
        assert!(archive("cargo-nothing", "1.0.0").is_none());
    }

    #[test]
    fn plain_versions_compare_by_number() {
        assert_eq!(plain_version("0.1.4"), Some((0, 1, 4)));
        assert_eq!(plain_version("10.20.30"), Some((10, 20, 30)));
        assert!(plain_version("0.1.10") > plain_version("0.1.9"));
        for version in [
            "",
            "0.1",
            "0.1.4.5",
            "0.1.4-rc.1",
            "0.1.4+meta",
            "0..4",
            "+0.1.4",
            "0.1.x",
        ] {
            assert_eq!(plain_version(version), None, "{version}");
        }
    }

    /// The key `hyve` carries is the one the binaries workflow signs with:
    /// this signature was made by that key when it was generated
    /// (2026-12-05), with `openssl pkeyutl -sign -rawin` as the workflow
    /// runs it (OpenSSL 4.1.1; Ed25519 signatures are deterministic, so the
    /// version does not matter).
    #[test]
    fn the_hyperish_key_verifies_what_openssl_signs() {
        for key in HYPERISH_KEYS {
            assert_eq!(key.len(), 64, "{key}");
            assert!(
                key.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
                "{key}"
            );
            assert_eq!(unhex(key).unwrap().len(), 32);
        }
        let message = b"hyperish key check\n";
        let signature = unhex(
            "ebcf605dafcbefc118bd9961aca1bfa87abe1ba48301295f956688c237b932f0\
             53d44759e150a596b00da98da5a50ed95ad73f64b0ce89c7d5be82d82d2c9603",
        )
        .unwrap();
        assert!(verified(HYPERISH_KEYS, message, &signature));
        assert!(!verified(HYPERISH_KEYS, b"hyperish key check", &signature));
        let mut flipped = signature.clone();
        flipped[0] ^= 1;
        assert!(!verified(HYPERISH_KEYS, message, &flipped));
        assert!(!verified(&[], message, &signature));
        assert!(!verified(HYPERISH_KEYS, message, &signature[..63]));
    }

    #[test]
    fn a_sha256sums_list_gives_one_file_s_checksum() {
        let a = "a".repeat(64);
        let b = "b".repeat(64);
        let list = format!("{a}  one.tar.gz\n{b}  two.tar.gz\n");
        assert_eq!(listed_sha256(list.as_bytes(), "two.tar.gz"), Ok(b.clone()));
        assert_eq!(
            listed_sha256(list.as_bytes(), "three.tar.gz"),
            Err("does not list three.tar.gz".into())
        );
        let twice = format!("{a}  one.tar.gz\n{b}  one.tar.gz\n");
        assert_eq!(
            listed_sha256(twice.as_bytes(), "one.tar.gz"),
            Err("lists one.tar.gz 2 times".into())
        );
        for (bad, why) in [
            (format!("{a}  one.tar.gz"), "does not end in a new line"),
            (String::new(), "does not end in a new line"),
            ("\n".to_owned(), "has a malformed line 1"),
            (format!("{a}  one.tar.gz\r\n"), "has a malformed line 1"),
            (format!("{a} *one.tar.gz\n"), "has a malformed line 1"),
            (
                format!("{a}  one.tar.gz\n{}  two\n", "A".repeat(64)),
                "has a malformed line 2",
            ),
            (
                format!("{a}  one.tar.gz\n{}  two\n", "a".repeat(63)),
                "has a malformed line 2",
            ),
            (format!("{a}  one two\n"), "has a malformed line 1"),
            (format!("{a}  \n"), "has a malformed line 1"),
            (format!("{a}  one.tar.gz\n\n"), "has a malformed line 2"),
        ] {
            assert_eq!(
                listed_sha256(bad.as_bytes(), "one.tar.gz"),
                Err(why.into()),
                "{bad:?}"
            );
        }
        assert_eq!(
            listed_sha256(b"\xff\n", "one.tar.gz"),
            Err("is not text".into())
        );
    }

    #[test]
    fn sha256_is_lower_case_hex() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    /// A fake publisher, for the tests of what downloads (here and
    /// `dev::tools`).
    #[cfg(unix)]
    pub(crate) mod unix {
        use super::super::*;
        use std::sync::atomic::{AtomicU32, Ordering};

        /// A new empty folder.
        pub(crate) fn temp() -> PathBuf {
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

        /// Writes an executable shell script for a test to run.
        ///
        /// Another process writes it. Linux refuses to start a file that is
        /// open for writing anywhere ("Text file busy"), and a program that
        /// another test starts at that moment holds a copy of every file
        /// open here until it has started.
        pub(crate) fn script(path: &Path, body: &str) {
            let status = Command::new("/bin/sh")
                .args(["-c", r#"printf '%s' "$1" > "$0" && chmod 755 "$0""#])
                .arg(path)
                .arg(format!("#!/bin/sh\n{body}"))
                .status()
                .unwrap();
            assert!(status.success(), "could not write {}", path.display());
        }

        /// An archive like the publisher's, a `curl` that serves it from
        /// disk (and logs what it was asked), and an archive entry for it.
        fn served(dir: &Path, programs: &'static [&'static str]) -> (Fetcher, Archive) {
            served_with(dir, programs, &|p| format!("echo {p} 1.0\n"))
        }

        /// [`served`], each program a script with `body(program)` as its
        /// text. The archive is `dir/tool.tar.gz`.
        pub(crate) fn served_with(
            dir: &Path,
            programs: &'static [&'static str],
            body: &dyn Fn(&str) -> String,
        ) -> (Fetcher, Archive) {
            let src = dir.join("src/tool-1.0-here");
            std::fs::create_dir_all(&src).unwrap();
            for p in programs {
                script(&src.join(p), &body(p));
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
            // What the publisher serves, by file name: the archive, and
            // what a test puts beside it.
            let served = dir.join("served");
            std::fs::create_dir_all(&served).unwrap();
            std::os::unix::fs::symlink(&tgz, served.join("tool-1.0-here.tar.gz")).unwrap();
            // Like curl with `--fail-early`: each address goes to the
            // `--output` before it, and the first one not served ends it.
            let curl = dir.join("curl");
            script(
                &curl,
                &format!(
                    "echo \"$@\" >> {log}\n\
                     out=; take=\n\
                     for a in \"$@\"; do\n\
                       if [ -n \"$take\" ]; then out=$a; take=; continue; fi\n\
                       case \"$a\" in\n\
                         --output) take=1 ;;\n\
                         https://*)\n\
                           f={served}/${{a##*/}}\n\
                           if [ ! -f \"$f\" ]; then\n\
                             echo 'curl: (22) The requested URL returned error: 404' >&2; exit 22\n\
                           fi\n\
                           cp \"$f\" \"$out\" ;;\n\
                       esac\n\
                     done\n",
                    log = dir.join("curl.log").display(),
                    served = served.display()
                ),
            );
            let archive = Archive {
                target: "here",
                url: "https://example.invalid/tool-1.0-here.tar.gz".into(),
                check: Check::Sha256(Box::leak(
                    sha256_hex(&std::fs::read(&tgz).unwrap()).into_boxed_str(),
                )),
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

        /// Given an archive's SHA-256, a `SHA256SUMS` list and the signature to
        /// serve beside it (none: not served).
        pub(crate) type Signs<'a> = dyn Fn(&str) -> (String, Option<Vec<u8>>) + 'a;

        /// [`served`], its archive checked against a signed `SHA256SUMS`
        /// and `keys`: `make` gets the archive's SHA-256 and gives the
        /// list's text and the signature to serve (none: not served).
        pub(crate) fn served_signed(
            dir: &Path,
            keys: &'static [&'static str],
            make: &Signs<'_>,
        ) -> (Fetcher, Archive) {
            let (fetcher, mut archive) = served(dir, &["tool"]);
            let Check::Sha256(sha256) = archive.check else {
                unreachable!()
            };
            let (list, signature) = make(sha256);
            std::fs::write(dir.join("served/SHA256SUMS"), list).unwrap();
            if let Some(signature) = signature {
                std::fs::write(dir.join("served/SHA256SUMS.sig"), signature).unwrap();
            }
            archive.check = Check::Signed {
                sums: "https://example.invalid/SHA256SUMS".into(),
                file: "tool-1.0-here.tar.gz".into(),
                keys,
            };
            (fetcher, archive)
        }

        /// A new Ed25519 key pair and its public half in hex.
        pub(crate) fn key() -> (ring::signature::Ed25519KeyPair, &'static str) {
            use ring::signature::{Ed25519KeyPair, KeyPair};
            let pkcs8 = Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).unwrap();
            let pair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
            let public: String = pair
                .public_key()
                .as_ref()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            (pair, Box::leak(public.into_boxed_str()))
        }

        /// `keys` for as long as the tests run.
        pub(crate) fn keys(keys: Vec<&'static str>) -> &'static [&'static str] {
            Box::leak(keys.into_boxed_slice())
        }

        /// [`served_with`] over a network that answers only after `secs`
        /// seconds: the `curl` waits that long before it serves.
        pub(crate) fn served_late(
            dir: &Path,
            programs: &'static [&'static str],
            body: &dyn Fn(&str) -> String,
            secs: u32,
        ) -> (Fetcher, Archive) {
            let (mut fetcher, archive) = served_with(dir, programs, body);
            let late = dir.join("late-curl");
            script(
                &late,
                &format!("sleep {secs}\nexec '{}' \"$@\"\n", fetcher.curl.display()),
            );
            fetcher.curl = late;
            (fetcher, archive)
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
            // One address: the command line of 0.1.3, which an old curl runs.
            assert!(!log.contains("--fail-early"), "{log}");
            assert!(log.contains("--proto =https --proto-redir =https"), "{log}");
            assert!(log.contains(&archive.url), "{log}");
            // A stall ends within seconds, and is not retried.
            assert!(
                log.contains("--speed-limit 1024 --speed-time 15 --retry 2 --retry-max-time 10"),
                "{log}"
            );

            // Taken out again, for a `cargo install` into the same folder.
            archive.remove_from(&root);
            assert_eq!(std::fs::read_dir(root.join("bin")).unwrap().count(), 0);
        }

        #[test]
        fn installs_the_programs_of_a_signed_archive() {
            let dir = temp();
            let (pair, public) = key();
            let (fetcher, archive) = served_signed(&dir, keys(vec![public]), &|sha256| {
                let list = format!(
                    "{sha256}  tool-1.0-here.tar.gz\n{}  tool-1.0-there.tar.gz\n",
                    "0".repeat(64)
                );
                let signature = pair.sign(list.as_bytes()).as_ref().to_vec();
                (list, Some(signature))
            });
            assert_eq!(archive.checked(), "signature verified");
            let root = dir.join("hyve-tools/tool-cli-1.0");
            fetcher.install(&archive, &root).unwrap();
            let out = Command::new(root.join("bin/tool")).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&out.stdout), "tool 1.0\n");
            let left: Vec<_> = std::fs::read_dir(dir.join("hyve-tools"))
                .unwrap()
                .map(|e| e.unwrap().file_name())
                .collect();
            assert_eq!(left, ["tool-cli-1.0"]);
            // One curl: the signature, the list, then the archive, ending at
            // the first that fails.
            let log = std::fs::read_to_string(dir.join("curl.log")).unwrap();
            assert_eq!(log.lines().count(), 1, "{log}");
            assert!(log.contains("--fail-early"), "{log}");
            let at = |url: &str| log.find(url).unwrap_or_else(|| panic!("{url}: {log}"));
            assert!(at("example.invalid/SHA256SUMS.sig") < at("example.invalid/SHA256SUMS "));
            assert!(at("example.invalid/SHA256SUMS ") < at("example.invalid/tool-1.0-here.tar.gz"));
        }

        /// Each way a signed archive can fail its check, and that nothing
        /// of it is unpacked then.
        #[test]
        fn a_signed_archive_is_unpacked_only_when_every_check_passes() {
            let (pair, public) = key();
            let (other, other_public) = key();
            let line = |sha256: &str| format!("{sha256}  tool-1.0-here.tar.gz\n");
            type Make = Box<Signs<'static>>;
            let sign = |pair: &'static ring::signature::Ed25519KeyPair, list: String| {
                let signature = pair.sign(list.as_bytes()).as_ref().to_vec();
                (list, Some(signature))
            };
            let pair: &'static _ = Box::leak(Box::new(pair));
            let other: &'static _ = Box::leak(Box::new(other));
            let cases: Vec<(&str, &'static [&'static str], Make, Option<&str>)> = vec![
                (
                    "a second key is trusted too",
                    keys(vec![other_public, public]),
                    Box::new(move |sha| sign(pair, line(sha))),
                    None,
                ),
                (
                    "signed by another key",
                    keys(vec![public]),
                    Box::new(move |sha| sign(other, line(sha))),
                    Some("is not signed by the hyperish release key"),
                ),
                (
                    "the signature of another list",
                    keys(vec![public]),
                    Box::new(move |sha| {
                        let (_, signature) = sign(pair, line(sha));
                        (format!("{}{}", line(sha), line(&"1".repeat(64))), signature)
                    }),
                    Some("is not signed by the hyperish release key"),
                ),
                (
                    "a short signature",
                    keys(vec![public]),
                    Box::new(move |sha| {
                        let (list, signature) = sign(pair, line(sha));
                        (list, signature.map(|s| s[..63].to_vec()))
                    }),
                    Some("SHA256SUMS.sig is not a 64-byte Ed25519 signature"),
                ),
                (
                    "no signature",
                    keys(vec![public]),
                    Box::new(move |sha| (line(sha), None)),
                    Some("or its signed SHA256SUMS failed"),
                ),
                (
                    "not listed",
                    keys(vec![public]),
                    Box::new(move |_| {
                        sign(pair, format!("{}  tool-1.0-there.tar.gz\n", "0".repeat(64)))
                    }),
                    Some("SHA256SUMS does not list tool-1.0-here.tar.gz"),
                ),
                (
                    "listed twice",
                    keys(vec![public]),
                    Box::new(move |sha| sign(pair, format!("{}{}", line(sha), line(sha)))),
                    Some("SHA256SUMS lists tool-1.0-here.tar.gz 2 times"),
                ),
                (
                    "another checksum",
                    keys(vec![public]),
                    Box::new(move |_| sign(pair, line(&"0".repeat(64)))),
                    Some("its signed SHA256SUMS lists"),
                ),
                (
                    "a malformed list",
                    keys(vec![public]),
                    Box::new(move |sha| sign(pair, format!("{sha} *tool-1.0-here.tar.gz\n"))),
                    Some("SHA256SUMS has a malformed line 1"),
                ),
            ];
            for (case, keys, make, wanted) in cases {
                let dir = temp();
                let (fetcher, archive) = served_signed(&dir, keys, &*make);
                let root = dir.join("hyve-tools/tool-cli-1.0");
                match (fetcher.install(&archive, &root), wanted) {
                    (Ok(()), None) => assert!(root.join("bin/tool").is_file(), "{case}"),
                    (Err(e), Some(wanted)) => {
                        assert!(e.contains(wanted), "{case}: {e}");
                        assert!(!root.exists(), "{case}");
                        assert_eq!(
                            std::fs::read_dir(dir.join("hyve-tools")).unwrap().count(),
                            0,
                            "{case}"
                        );
                    }
                    (got, _) => panic!("{case}: {got:?}"),
                }
            }
        }

        #[test]
        fn an_archive_with_another_checksum_is_not_unpacked() {
            let dir = temp();
            let (fetcher, mut archive) = served(&dir, &["tool"]);
            archive.check =
                Check::Sha256("0000000000000000000000000000000000000000000000000000000000000000");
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
