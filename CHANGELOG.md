# Changelog

This file records the notable changes to the crates published from this repository and to the `hyve` command, newest first, in the style of [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). The Hyperish family is a 0.x preview: APIs, CLI behaviour and the files `hyve init` writes change between releases, and releases so far have shipped breaking changes in patch versions (0.1.x). Entries that break existing users start with **Breaking:**. hyve, orbic and serge are released together at the same version and pin each other exactly (for example `=0.1.4`), so upgrade all three together. Dates are UTC, the day the crates were published on crates.io.

## [Unreleased]

### Added

- The server of the full-stack app, and of the monorepo's `api`, serves the page `hyve build` writes at `/`, next to `/v1`, when the UI runs on the web, so the built server is the whole app. It takes the page from `APP_SITE_DIR`, or else from `target/serge/<name>` beside the built executable; an empty `APP_SITE_DIR` serves `/v1` only. This changes only new projects. ([#31](https://github.com/hyperish/hyve/pull/31))
- Generated servers stop on SIGTERM as on Ctrl-C: they finish running requests (30 s at most) and exit 0. They read `APP_TRUSTED_PROXY`, the address ranges of a TLS proxy on another machine. The `fullstack`, `monorepo` and `orbic-service` READMEs have a "Deploying" section. This changes only new projects. ([#31](https://github.com/hyperish/hyve/pull/31))
- `hyve new [<name>]` makes a project in a new folder. In a terminal it asks for the name; in a script it needs the name, and `hyve new` or `hyve new --yes` without one writes nothing and exits 2. `hyve create` does the same as `hyve new` and is not in the command list. ([#30](https://github.com/hyperish/hyve/pull/30))
- `apps/hyve-stack-bench`: a rerunnable head-to-head of hyperish against bun, vite, react and hono on the same notes app, with the 2026-12-03 results for hyperish 0.1.2. It is not a published crate. ([#19](https://github.com/hyperish/hyve/pull/19))

### Changed

- Every generated server (`fullstack`, the monorepo's `api`, `orbic-service` and `hyve add api`) compiles the `.sql` files of its `migrations/` in with a `build.rs` and applies them when it starts, so the built executable runs from any folder. Through 0.1.4 it read `migrations/` from its working folder and, where there was none, applied nothing without an error. This changes only new projects. ([#31](https://github.com/hyperish/hyve/pull/31))
- `hyve add api` makes an empty `migrations/` (holding a `.gitkeep`) at the workspace's root when there is none. ([#31](https://github.com/hyperish/hyve/pull/31))
- CI: the first-run job starts each server `hyve build` leaves from an empty folder and checks the page, `/v1` and the exit on SIGTERM. ([#31](https://github.com/hyperish/hyve/pull/31))
- **Breaking:** bare `hyve init` in a terminal makes the project in the current folder, like `cargo init`. It asks only what to build, where the UI runs and whether to start `hyve dev`. In 0.1.3 and 0.1.4 it asked for a name and made a new folder; that is now `hyve new`. `hyve init <path>` and `hyve init` in a script are unchanged. ([#30](https://github.com/hyperish/hyve/pull/30))
- Hints that tell you to make a new folder now say `hyve new`. `hyve creat` and `hyve crate` suggest `hyve new`. When bare `hyve init` finds a project in the folder, it also offers `hyve new <name>`; at a Cargo workspace's root it no longer offers `--force`, and at a monorepo's root it offers `hyve add`. ([#30](https://github.com/hyperish/hyve/pull/30))
- The starter apps have a new first screen: a centred column with the project's name, a one-line description, the content and a line naming the file to edit. The notes app (`fullstack`, `monorepo`) shows each note as a card and a "No notes yet" card for an empty list; the counter (`serge-app`, `hyve add ui`) has − and + buttons. This changes only new projects. ([#29](https://github.com/hyperish/hyve/pull/29))
- CI: the first-run job fails when `hyve dev` compiles `orbic-cli` or `serge-cli` although their release carries a signed archive for the runner. ([#28](https://github.com/hyperish/hyve/pull/28))

## [0.1.5] - 2026-12-24

A hotfix on 0.1.4 for new projects, released from its own branch: nothing under Unreleased is in it.

### Fixed

- A project made by `hyve init` resolves its dependencies again. serge 0.1.4 requires `serde = "=1.0.229"`, which crates.io has yanked, so a project without a `Cargo.lock` failed with "failed to select a version for the requirement". `hyve init` now writes `=0.1.5` for hyve, orbic and serge. In a project made with 0.1.4, change all three to `=0.1.5` together.

## [0.1.4] - 2026-12-06

### Added

- The first `hyve dev` downloads prebuilt `orbic-cli` and `serge-cli` from the frameworks' GitHub release `v<version>` instead of compiling them, for macOS (arm64, x86_64), Linux (x86_64, arm64) and Windows (x86_64). It checks the Ed25519 signature on the release's `SHA256SUMS`, then the archive's SHA-256 against its line there, before unpacking. It needs `hyve` 0.1.4 or later and a project on orbic and serge 0.1.4 or later. With a project on a version before 0.1.4 or a pre-release, or on any other machine, it compiles the tool as before. When a download or a check fails, it says so once and compiles the tool. A stalled download ends after 15 s below 1 KB/s. ([#25](https://github.com/hyperish/hyve/pull/25))

### Changed

- **Breaking:** the full-stack template puts serge behind a default `ui` feature and declares its server with `default-features = false`; `hyve build` builds such a server with `--no-default-features`. Code in a new full-stack project that uses serge must be behind `#[cfg(feature = "ui")]`, or the server does not build; the stack bench's code, written for an earlier template, hit this ([#19](https://github.com/hyperish/hyve/pull/19)). Existing projects are not changed. ([#25](https://github.com/hyperish/hyve/pull/25))
- A serge stage that builds only a page uses its own target folder (`<target>/ui`), so it no longer waits behind the server for Cargo's build-folder lock. ([#25](https://github.com/hyperish/hyve/pull/25))
- **Breaking:** `hyve` rejects a non-boolean `default-features` value, and the `default_features` spelling, in a server declaration before starting any stage. 0.1.3 ignored both keys. ([#25](https://github.com/hyperish/hyve/pull/25))
- `hyve init` writes `=0.1.4` for hyve, orbic and serge. ([#27](https://github.com/hyperish/hyve/pull/27))

## [0.1.3] - 2026-12-05

### Added

- `hyve init` asks what to build (a full-stack app, a UI app, an API server or a monorepo) and where the UI runs (web, desktop, iOS, Android). The options `--template`, `--platforms`, `--yes` and `--dev`/`--no-dev` give the same answers in scripts. ([#14](https://github.com/hyperish/hyve/pull/14), [#22](https://github.com/hyperish/hyve/pull/22))
- `hyve add ui|api|lib <name>` and `hyve remove <name>...` change a workspace's apps and libraries. New templates: `monorepo`, `member-ui`, `member-api`, `member-lib`. ([#22](https://github.com/hyperish/hyve/pull/22))
- The first `hyve dev` downloads prebuilt `wasm-bindgen-cli` 0.2.130 instead of compiling it, checked against a SHA-256 that `hyve` carries. ([#21](https://github.com/hyperish/hyve/pull/21))

### Changed

- **Breaking:** inside another Cargo workspace, `hyve init` offers to add an app to it or to make a separate project (`--standalone`). Without a terminal, or with `--yes`, `hyve init` there (with or without a path) writes nothing and exits 1 unless `--standalone` is given; 0.1.2 wrote the project. ([#22](https://github.com/hyperish/hyve/pull/22))
- **Breaking:** bare `hyve init` in a terminal asks for a project name and makes a new folder. In 0.1.2 it wrote into the current folder. ([#14](https://github.com/hyperish/hyve/pull/14), [#22](https://github.com/hyperish/hyve/pull/22))
- **Breaking:** `hyve init` writes only what was chosen. Without a terminal and without options it makes a full-stack app for the web only; in 0.1.2 it wrote the full-stack template with an `ios/` Xcode project. ([#14](https://github.com/hyperish/hyve/pull/14))
- **Breaking:** a release `hyve build` compiles the page with `-C opt-level=z -C codegen-units=1 -C strip=symbols` (through `CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS`), so browser stack traces show `wasm-function[N]` instead of function names unless the project sets `strip` or `debug` in `[profile.release]`. Nothing is set when `RUSTFLAGS`, `CARGO_ENCODED_RUSTFLAGS` or `build.rustflags` is present. On the stack bench's notes app (serge 0.1.2) the page went from 197.6 to 151.2 KiB gzip. ([#23](https://github.com/hyperish/hyve/pull/23))
- `hyve dev` draws one screen for every stage on a terminal instead of Cargo's raw output; `hyve dev --verbose` and output that is not a terminal get every line. It exits with 130 on Ctrl-C, 143 on SIGTERM and 129 on a hangup. ([#15](https://github.com/hyperish/hyve/pull/15), [#22](https://github.com/hyperish/hyve/pull/22))
- Colour goes only to a terminal and never with `NO_COLOR`. Errors read `error:` and `help:`. Bare `hyve` prints the command list and exits 0. ([#14](https://github.com/hyperish/hyve/pull/14))
- Install hints read `cargo install <tool> --version <v>`; with `--version =<v>`, zsh expands the `=`. ([#22](https://github.com/hyperish/hyve/pull/22))
- hyve-state checks the callable closure layout at compile time, so a mismatch fails the build instead of panicking at the first call. ([#16](https://github.com/hyperish/hyve/pull/16))
- `hyve init` writes `=0.1.3` for hyve, orbic and serge. ([#24](https://github.com/hyperish/hyve/pull/24))

### Fixed

- `hyve build` builds each server a package declares, with the features it declares. Up to 0.1.2 it never built the full-stack app's API server. ([#20](https://github.com/hyperish/hyve/pull/20))
- Every published crate ships the MIT `LICENSE` file. Up to 0.1.2, most packages had none. ([#24](https://github.com/hyperish/hyve/pull/24))

## [0.1.2] - 2026-12-01

### Added

- The first `hyve dev` installs a missing `orbic-cli` or `serge-cli` at the version in the workspace's `Cargo.lock`, and with serge 0.1.2 also `wasm-bindgen-cli` and the `wasm32-unknown-unknown` target. The tools are compiled from source into `~/.cargo/hyve-tools/<package>-<version>/`, not onto `PATH`; the target is added to the Rust toolchain with `rustup target add`. `hyve dev --no-install` installs nothing and says what is missing. Only `hyve dev` installs; `build`, `codegen` and `test` say how to install. ([#12](https://github.com/hyperish/hyve/pull/12))

### Changed

- **Breaking:** the `hyve` executable moved from the `hyve-cli` package to `hyve`, so `cargo install hyve` installs it. `hyve-cli` is now a library with no executable. If you installed 0.1.1 with `cargo install hyve-cli`, run `cargo uninstall hyve-cli` first. ([#10](https://github.com/hyperish/hyve/pull/10))
- **Breaking:** the `hyve` crate has a default feature `cli` that builds the command. A library that depends on `hyve` with default features compiles the command's dependencies (26 more packages); use `default-features = false` (`cargo add hyve --no-default-features`). `hyve init` writes this. ([#10](https://github.com/hyperish/hyve/pull/10))
- `hyve init` writes `=0.1.2` for hyve, orbic and serge. ([#13](https://github.com/hyperish/hyve/pull/13))

## [0.1.1] - 2026-11-30

### Changed

- `#[model]` JSON decoding reads compact field names in any order, scans unescaped strings eight bytes at a time and converts short non-negative decimal numbers in one pass. Other input takes the general reader. ([#6](https://github.com/hyperish/hyve/pull/6))
- `hyve init` writes `=0.1.1` for hyve, orbic and serge. ([#7](https://github.com/hyperish/hyve/pull/7))

### Fixed

- Shared signals: reading another shared signal while holding one no longer panics when a second thread holds it; the read waits. Two threads that borrow two shared signals in opposite orders fail one of them with a message instead of hanging. Updating a signal you are already reading or updating still panics. ([#7](https://github.com/hyperish/hyve/pull/7))
- Windows IPC: a failed pipe instance creation after a connection no longer wedges the listener; the next `accept` creates it again. ([#7](https://github.com/hyperish/hyve/pull/7))

## [0.1.0] - 2026-11-27

### Added

- `hyve build --format app,dmg,wix,nsis,deb,appimage,apk,aab,ios-sim,ipa` packages the app. ([#2](https://github.com/hyperish/hyve/pull/2))
- `hyve update keygen|create|apply` signs and applies desktop artifact deltas, with the new `hyve-update` crate. The `hyve-trace` crate is published too. ([#2](https://github.com/hyperish/hyve/pull/2))
- `hyve lint` checks formatting, Clippy, the framework stages and configured API compatibility; `hyve lint --schema` compares two OpenAPI documents and `hyve lint --expand` prints expanded Rust. ([#2](https://github.com/hyperish/hyve/pull/2))
- `shared_signal(value)` makes a `Signal` whose value worker threads can read and update; it is in the prelude. Its observers run on their own thread when that thread's event loop calls `drain_shared_updates()`, and `on_shared_wake` registers the callback that schedules that call. ([#2](https://github.com/hyperish/hyve/pull/2))
- The `ipc` feature of the `hyve` crate adds `hyve::ipc`: local byte streams between processes of the same user, over Unix sockets in a private directory the app supplies or Windows named pipes. ([#2](https://github.com/hyperish/hyve/pull/2))
- The `shm` feature of the `hyve` crate adds `hyve::MappedRing`, a fixed-size ring of plain-data samples in shared memory that another local process can attach (macOS, iOS, Linux, Android and Windows). The `update` feature exposes the `hyve-update` crate as `hyve::update` on native targets. ([#2](https://github.com/hyperish/hyve/pull/2))
- `asset!("path")` embeds a file from the declaring package at compile time as an `Asset`; a leading slash means the package root, and a missing file is a compile error. It is in the prelude. ([#2](https://github.com/hyperish/hyve/pull/2))

### Changed

- **Breaking:** `hyve preview` is renamed to `hyve dev` (`--web`, `--native`; Ctrl-C stops every stage). `hyve preview` now exits with a usage error that names `hyve dev`. ([#2](https://github.com/hyperish/hyve/pull/2))
- `hyve test` runs the workspace's tests with the declared server features. ([#2](https://github.com/hyperish/hyve/pull/2))

### Fixed

- Android release packaging moves the effective `android:debuggable` value into the Gradle build type, so a release with widgets no longer fails the `HardcodedDebugMode` lint check. ([#4](https://github.com/hyperish/hyve/pull/4))

## [0.1.0-alpha.1] - 2026-11-25

This entry covers the Phase 1 prereleases 0.1.0-alpha.0 and 0.1.0-alpha.1, both published on 2026-11-25. They have no GitHub release; the source is the tags and their commits.

### Added

- 0.1.0-alpha.0: the first 0.1.0 prerelease, 11 crates on crates.io: `hyve`, `hyve-api`, `hyve-cli`, `hyve-config`, `hyve-core`, `hyve-diagnostics`, `hyve-macros`, `hyve-parser`, `hyve-serde`, `hyve-state` and `hyve-validate`. They hold `#[model]`, `#[validate]`, `#[server]`/`#[server_ctx]` and `#[hyve::test]`; binary and JSON codecs; validation and schema metadata; the reactive state graph; server function contracts; layered startup configuration; and the `hyve` command with `test`, `build`, `codegen` and `preview`. In 0.1.0-alpha.0, `init` and `lint` answered "not implemented" (exit 3).
- 0.1.0-alpha.1: `hyve init` writes the `fullstack`, `serge-app` and `orbic-service` templates.

### Changed

- The licence changed from `MIT OR Apache-2.0` to `MIT` alone.

### Fixed

- 0.1.0-alpha.1: the help no longer calls `init` and `preview` unimplemented.

## [0.0.1-alpha.0] - 2026-11-19

### Added

- The `hyve` crate as an initial pre-release with the shared error classification and cooperative cancellation contracts, licensed `MIT OR Apache-2.0`.

[Unreleased]: https://github.com/hyperish/hyve/compare/v0.1.5...HEAD
[0.1.5]: https://github.com/hyperish/hyve/compare/v0.1.4...v0.1.5
[0.1.4]: https://github.com/hyperish/hyve/compare/v0.1.3...v0.1.4
[0.1.3]: https://github.com/hyperish/hyve/compare/v0.1.2...v0.1.3
[0.1.2]: https://github.com/hyperish/hyve/compare/v0.1.1...v0.1.2
[0.1.1]: https://github.com/hyperish/hyve/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/hyperish/hyve/compare/v0.1.0-alpha.1...v0.1.0
[0.1.0-alpha.1]: https://github.com/hyperish/hyve/compare/v0.0.1-alpha.0...v0.1.0-alpha.1
[0.0.1-alpha.0]: https://github.com/hyperish/hyve/tree/v0.0.1-alpha.0
