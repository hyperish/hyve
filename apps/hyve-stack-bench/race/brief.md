# The race brief

Both agents get the text below with `{…}` filled in from their stack's
column. They start in the same message, on the same machine, with the same
model and tools. The user's normal environment is theirs: hyve 0.1.2 and its
tools already installed in `~/.cargo`, bun's cache warm. (The cost of a first
install is measured separately by `bench.mjs --phases cold`.)

| | hyperish | bun |
|---|---|---|
| stack | hyperish: `hyve` (CLI and core), `orbic` (backend), `serge` (UI, compiled to WebAssembly for the page). `hyve` 0.1.2 is installed from crates.io (`~/.cargo/bin/hyve`) with its tools. | bun + vite + react + hono. bun 1.4.5 and node 26 are installed. |
| start | `hyve init notes --template fullstack` in your folder, then change the scaffold to meet the spec. Only the web page is required (`hyve dev --web`); no desktop or mobile. | `bun create vite notes --template react-ts` in your folder, then add hono for the API (run by bun) and `bun:sqlite` for storage. |
| references | `hyve --help`, `hyve <command> --help`, the generated README, the framework sources in `~/.cargo/registry/src/*/` (`hyve*`, `orbic*`, `serge*` 0.1.2; read only), the specs in `{hyperish}/docs` and the docs in `{hyperish}/{hyve,orbic,serge}/README.md` and `docs/` (read only), the web. | `bun --help`, the packages' own files in `node_modules`, the web. |
| ports | The API listens on `APP_ADDR=127.0.0.1:{api}`; `hyve.toml` `[serge] api_proxy` must point at it. The page server takes 8080 or the next free port and prints which. | `API_PORT={api}` for the API, `PAGE_PORT={page}` for vite; read both from the environment. |
| dev command | `hyve dev --web` | `bun run dev` (starts the API, restarted on save, and vite) |
| production | `target/release/notes-server` is the API server after your production build. It is started from the project folder with `APP_ADDR` and `HYPERISH_ORBIC_DATABASE_URL=sqlite:<file>?mode=rwc`. The page's files are where `hyve build` puts them. | `bun run build` writes the page to `dist/` and the API server, compiled with `bun build --compile`, to `build/notes-server`; its entry is `server/index.ts`. It is started from the project folder with `NODE_ENV=production`, `API_PORT` and `DATABASE_PATH=<file>`. |
| tests | `hyve test` | `bun test` |

---

You are building a small web app from a written spec, as fast as you can
while getting it right. Another agent builds the same app with a different
stack at the same time, and both of you are timed.

Your folder is `{folder}`. Everything you create goes in it, and the app
itself in `{folder}/notes`. The requirements are in `{folder}/spec.md`; read
it first. It is the whole requirement.

Stack: {stack}

Start: {start}

References you may read: {references}

Ports: {ports} Other programs on this machine use 3000, 3300 and 5173,
so keep to these.

Rules:

- Run every install, build, run and test command through the logging
  wrapper `{folder}/x`, for example `{folder}/x {dev command}`. It records
  each command's exit code and duration. Reading commands (`ls`, `cat`,
  `grep`, `curl`) do not need it.
- Start long-running servers in the background, and stop them before you
  finish.
- Do not read or change anything outside your folder except the references
  above. Never change `{hyperish}/hyve` or
  `{hyperish}/serge`: another session has uncommitted work
  there. Do not look at other folders next to yours. Do not commit, push or
  publish anything.

You are done when all three hold:

1. With `{dev command}` started with `NOTES_CREATE_LIMIT=20` in its
   environment, `node {folder}/harness/accept.mjs <page URL> --limit 20`
   prints `ACCEPTED`. Restart the dev command before each acceptance run,
   so the rate limit's counters start fresh.
2. Production: {production}
3. `{tests}` passes.

Then write the time (`date -u +%Y-%m-%dT%H:%M:%SZ`) to `{folder}/DONE`,
stop your servers, and report: what you built and the commands to run it,
what in the stack cost you time (errors, missing or wrong docs, surprises),
and how many build or run attempts failed.
