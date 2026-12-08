# hyve-stack-bench

A rerunnable head-to-head between the hyperish stack (`hyve` + `orbic` +
`serge`) and the bun stack (bun + vite + react + hono) on the same small
app. Not a member of the hyve workspace, like `apps/hyve-bench`.

The question it answers (2026-12-03): is building, running and the edit
loop faster than in the bun/node world, and is what ships prettier, faster,
lighter and smaller? Results: [`results/2026-12-03-m5pro.md`](results/2026-12-03-m5pro.md).

## What is compared

| | hyperish | bun |
|---|---|---|
| start | `hyve init notes --template fullstack` (`--platforms web` on `main`, `--platforms web --no-dev` for the latest release) | `bun create vite notes --template react-ts` |
| UI | serge, compiled to WebAssembly | React 19, bundled by vite |
| API | orbic `#[server]` functions | hono on `Bun.serve` |
| storage | SQLite through orbic (sqlx) | `bun:sqlite` |
| dev | `hyve dev --web` | `bun run dev` (`bun --watch` + vite) |
| production | `hyve build`, plus `cargo build --release --features server --bin notes-server` in hyve 0.1.2 and at `main` `485f5888`, whose `hyve build` does not build the server | `bun run build` (`tsc -b`, `vite build`, `bun build --compile`) |

Both implement [`spec.md`](spec.md): a page listing notes with a form to add
one (title 1–120 characters, refusal shown inline), `GET`/`POST /v1/notes`
in SQLite, a per-client rate limit on creating, and `GET /v1/info` (the
string the edit test changes). [`harness/accept.mjs`](harness/accept.mjs)
checks the spec's rules against a running app in headless Chromium; both
reference apps pass it.

hyperish is measured by version, as three stacks:

- `hyperish-0.1.2`: hyve 0.1.2 from crates.io (`cargo install hyve
  --version =0.1.2`), the published release when the dated results were
  taken (2026-12-03).
- `hyperish-main`: `main` at `485f5888` (2026-12-02), or the revision in
  `HYVE_MAIN_REV` (`cargo install --git`). At `485f5888` it uses the same
  orbic and serge as 0.1.2 and changes the CLI and the template (web only by
  default). `HYVE_MAIN_REV=<commit>` measures a newer `main`.
- `hyperish-latest`: the newest hyve on crates.io when the run starts
  (`cargo install hyve`; 0.1.4 on 2026-12-08). Each cold run records the
  version it got. The dated results predate this stack.

Newer hyve needs two changes on top of `hyperish/`, which
[`harness/overlay.mjs`](harness/overlay.mjs) makes after `hyve init`. When
the generated `Cargo.toml` puts serge behind a `ui` feature (hyve 0.1.4 and
later, whose server is built without it), the serge import and the `Notes`
screen get `#[cfg(feature = "ui")]`. When `hyve --version` is 0.1.3 or
later, `[package.metadata.hyve]` gets the harness's ports. The files in
`hyperish/` carry no cfg themselves: 0.1.2's template has no `ui` feature,
and its screen would disappear.

## Layout

- `spec.md`: the app, as numbered rules. Also the race brief's requirement.
- `hyperish/`: files laid over what `hyve init --template fullstack` makes
  (by `harness/overlay.mjs`).
- `bun/`: files laid over what `bun create vite --template react-ts` makes.
- `harness/bench.mjs`: the runner (phases below). `harness/report.mjs`
  turns its JSON into tables. `harness/accept.mjs`: the acceptance check.
  `harness/overlay.mjs`: lays `hyperish/` over a new project.
- `race/`: the two-agent race: the brief, and the `x` wrapper that logs
  every command the agents run.
- `results/`: dated results, with the raw JSON in `results/raw/`.

## Phases

| phase | what is timed |
|---|---|
| `cold` | From an empty Cargo home (`CARGO_HOME`, and a `PATH` without `~/.cargo/bin`) or an empty bun cache and temp dir: install (hyve only), create the project, lay the files over it, install dependencies (bun), and start dev until the page shows `Notes` in Chromium and `/v1/notes` answers through the page's server. Rustup's toolchain and the bun binary are installed beforehand on both sides. |
| `accept` | `accept.mjs` against the dev server, with the rate limit at 20. |
| `warm` | Stop dev and start it again, unchanged, to the same ready point; the idle memory of the whole dev process tree 5 s later. |
| `edit` | With dev running and the page open: change the heading and wait until the open page shows it (no manual reload); change the `/v1/info` message and poll until the API returns it. Each round waits for every rebuild to finish first. |
| `build` | The first release build (dependencies installed or downloaded, but for hyperish their release builds not yet compiled), then a rebuild after a one-line UI change, the cost of each later deploy; the shipped page (raw, gzip -9, brotli 11), the server, and the dependency footprint. |
| `load` | The production API server on a fresh database with 100 notes: start time, idle memory, and `oha` for list and create at 1 and 64 connections, every response checked to be 2xx. |

## Rerun

```sh
./run.sh                          # all stacks and phases, 3 runs each
STACKS=bun ./run.sh --runs 1      # one stack, one run
STACKS=hyperish-latest ./run.sh   # the newest hyve on crates.io
HYVE_MAIN_REV=<commit> STACKS=hyperish-main ./run.sh   # a newer main
node harness/bench.mjs --stack hyperish-main --phases warm,edit --work /tmp/b
```

Needs rustup (stable, with the `wasm32-unknown-unknown` target), bun, node,
`oha` (`cargo install oha`), git, `sqlite3`, and Chrome or Playwright's
headless shell (`CHROME=` to choose). Ports 4517 (API) and 4518 (the page)
by default (`--api-port`, `--page-port`). hyperish gets the API port through
`APP_ADDR` and `[serge] api_proxy`; with hyve 0.1.3 and later the harness
also writes both ports as `server-port` and `dev-port` under
`[package.metadata.hyve]`. In hyve 0.1.2 and at `485f5888` the page port
cannot be chosen: serge's page server takes 8080 or the next free port. A
hyperish cold run of 0.1.2 or `485f5888` downloads about 0.9 GB and needs
about 6 GB of disk while it runs.

The race (`race/brief.md`) is run by hand: give two agents the brief at the
same moment, then measure each finished project with
`node harness/bench.mjs --stack <stack> --project <folder>/notes --phases accept,warm,edit,build,load`.
