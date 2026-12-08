#!/bin/sh
# Reruns the head-to-head and prints the tables.
#
#   ./run.sh                          # every stack, every phase, 3 runs
#   STACKS=bun ./run.sh --runs 1      # one stack; extra options go to bench.mjs
#
# Needs rustup (stable, with wasm32-unknown-unknown), bun, node, oha
# (`cargo install oha`), git, sqlite3, and Chrome or Playwright's headless
# shell (or CHROME=/path/to/chrome). Builds happen under $TMPDIR, not here.
# The hyperish cold runs download about 0.9 GB each and need about 6 GB of
# free disk while they run.
set -e
cd "$(dirname "$0")"
[ -d harness/node_modules ] || (cd harness && bun install --frozen-lockfile)
# A new folder per run, so the dated results next to it stay as measured.
out=${OUT:-results/run-$(date +%Y-%m-%d-%H%M)}
mkdir -p "$out/raw"
# A stack that fails (hyperish-latest is whatever crates.io serves today)
# does not stop the others or the tables; the run still exits 1.
failed=
for stack in ${STACKS:-bun hyperish-0.1.2 hyperish-main hyperish-latest}; do
  node harness/bench.mjs --stack "$stack" --out "$out/raw/$stack.json" "$@" || failed="$failed $stack"
done
node harness/report.mjs "$out"/raw/*.json | tee "$out/tables.md"
if [ -n "$failed" ]; then
  echo "failed:$failed" >&2
  exit 1
fi
