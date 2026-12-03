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
| start | `hyve init notes --template fullstack` | `bun create vite notes --template react-ts` |
| UI | serge, compiled to WebAssembly | React 19, bundled by vite |
| API | orbic `#[server]` functions | hono on `Bun.serve` |
| storage | SQLite through orbic (sqlx) | `bun:sqlite` |
| dev | `hyve dev --web` | `bun run dev` (`bun --watch` + vite) |
| production | `hyve build` + `cargo build --release --features server --bin notes-server` | `bun run build` (`tsc -b`, `vite build`, `bun build --compile`) |

Both implement [`spec.md`](spec.md): a page listing notes with a form to add
one (title 1–120 characters, refusal shown inline), `GET`/`POST /v1/notes`
in SQLite, a per-client rate limit on creating, and `GET /v1/info` (the
string the edit test changes). [`harness/accept.mjs`](harness/accept.mjs)
checks the spec's rules against a running app in headless Chromium; both
reference apps pass it.

hyperish is measured twice: as a new user gets it (`cargo install hyve`,
0.1.2 from crates.io) and from `main` at the revision in `HYVE_MAIN_REV`
(`cargo install --git`). Both use the same orbic and serge (0.1.2); `main`
changes the CLI and the template (web only by default).

## Layout

- `spec.md`: the app, as numbered rules. Also the race brief's requirement.
- `hyperish/`: files laid over what `hyve init --template fullstack` makes.
- `bun/`: files laid over what `bun create vite --template react-ts` makes.
- `harness/bench.mjs`: the runner (phases below). `harness/report.mjs`
  turns its JSON into tables. `harness/accept.mjs`: the acceptance check.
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
node harness/bench.mjs --stack hyperish-main --phases warm,edit --work /tmp/b
```

Needs rustup (stable, with the `wasm32-unknown-unknown` target), bun, node,
`oha` (`cargo install oha`), git, `sqlite3`, and Chrome or Playwright's
headless shell (`CHROME=` to choose). Ports 4517 (API) and 4518 (bun's
page) by default (`--api-port`, `--page-port`); serge's page server takes
8080 or the next free port. A hyperish cold run downloads about 0.9 GB and
needs about 6 GB of disk while it runs.

The race (`race/brief.md`) is run by hand: give two agents the brief at the
same moment, then measure each finished project with
`node harness/bench.mjs --stack <stack> --project <folder>/notes --phases accept,warm,edit,build,load`.
