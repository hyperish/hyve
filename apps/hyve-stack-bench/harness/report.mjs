// Turns the runner's JSON files into Markdown tables (median, and min–max
// when there is more than one run).
//
//   node harness/report.mjs results/raw/*.json > tables.md
import fs from "node:fs";

// `<stack>.rerun.json` (a later `--phases build,load` run) replaces the
// build, page, server and load numbers of `<stack>.json`; the footprint
// after dev and builds stays the first run's.
const files = process.argv.slice(2).map((f) => ({ f, j: JSON.parse(fs.readFileSync(f, "utf8")) }));
// race.json (times from the race) and race-<stack>.json (the runner on each
// agent's project, no cold runs) make the race section at the end.
const race = files.find((x) => x.f.endsWith("/race.json") || x.f === "race.json")?.j;
const raced = files.filter((x) => /(^|\/)race-[^/]+\.json$/.test(x.f)).map((x) => x.j);
const runs = files.filter((x) => !x.f.endsWith(".rerun.json") && x.j.cold).map(({ j }) => {
  const re = files.find((x) => x.f.endsWith(".rerun.json") && x.j.stack === j.stack)?.j;
  if (!re) return j;
  return {
    ...j,
    build: re.build, buildIncremental: re.buildIncremental, buildErrors: re.buildErrors, load: re.load,
    sizes: { page: re.sizes.page, server: re.sizes.server, footprint: j.sizes?.footprint },
  };
});
const order = ["hyperish-0.1.2", "hyperish-main", "bun"];
runs.sort((a, b) => order.indexOf(a.stack) - order.indexOf(b.stack));

const stats = (xs) => {
  xs = xs.filter((x) => typeof x === "number" && !Number.isNaN(x));
  if (!xs.length) return null;
  const s = [...xs].sort((a, b) => a - b);
  const m = s.length >> 1;
  return { n: s.length, med: s.length % 2 ? s[m] : (s[m - 1] + s[m]) / 2, min: s[0], max: s.at(-1) };
};
const num = (x, d) => (x >= 100 ? x.toFixed(0) : x >= 10 ? x.toFixed(Math.min(d, 1)) : x.toFixed(d));
const fmt = (xs, unit = "s", d = 2, scale = 1) => {
  if (xs.some((x) => x === null)) return "failed";
  const s = stats(xs.filter((x) => typeof x === "number").map((x) => x / scale));
  if (!s) return "—";
  const r = s.n > 1 ? ` (${num(s.min, d)}–${num(s.max, d)})` : "";
  return `${num(s.med, d)} ${unit}${r}`;
};
const MiB = 2 ** 20;
const KiB = 1024;
const bytes = (b) => (b == null || b === 0 ? "—" : b >= 2 ** 30 ? `${(b / 2 ** 30).toFixed(2)} GiB` : b >= MiB ? `${(b / MiB).toFixed(1)} MiB` : `${(b / KiB).toFixed(1)} KiB`);
const table = (head, rows) =>
  [`| ${head.join(" | ")} |`, `| ${head.map((_, i) => (i ? "---:" : "---")).join(" | ")} |`, ...rows.map((r) => `| ${r.join(" | ")} |`)].join("\n");
const col = (f) => runs.map((r) => {
  try {
    return f(r) ?? "—";
  } catch {
    return "—";
  }
});
const row = (label, f) => [label, ...col(f)];
const head = ["", ...runs.map((r) => r.stack)];
const out = [];

const m = runs[0].machine;
out.push(`Machine: ${m.cpu}, ${m.cores} cores, ${m.memGB} GB, ${m.os}; ${m.rustc}; bun ${m.bun}; node ${m.node}.`);
out.push("");

out.push("### First run from an empty cache (to page rendered and API answering through it)\n");
out.push(table(head, [
  row("`cargo install hyve`", (r) => (r.cold[0].steps.install != null && r.stack !== "bun" ? fmt(r.cold.map((c) => c.steps.install)) : "—")),
  row("`hyve init` / `bun create vite`", (r) => fmt(r.cold.map((c) => c.steps.init ?? c.steps.create))),
  row("`bun install`", (r) => (r.stack === "bun" ? fmt(r.cold.map((c) => c.steps.install)) : "— (in dev)")),
  row("dev command to ready", (r) => fmt(r.cold.map((c) => c.steps.dev))),
  row("  of which: page answers", (r) => fmt(r.cold.map((c) => c.steps.devPage))),
  row("  of which: API answers", (r) => fmt(r.cold.map((c) => c.steps.devApi))),
  row("**total**", (r) => `**${fmt(r.cold.map((c) => c.total))}**`),
  row("total without `cargo install hyve`", (r) => fmt(r.cold.map((c) => c.total - (r.stack === "bun" ? 0 : c.steps.install)))),
  row("network received (whole machine)", (r) => fmt(r.cold.map((c) => c.netInBytes), "MiB", 0, MiB)),
  row("runs", (r) => String(r.cold.length)),
]));
out.push("");

out.push("### Daily loop\n");
out.push(table(head, [
  row("warm restart to ready", (r) => fmt(r.warm.map((w) => w.ready))),
  row("UI edit → visible in the open page", (r) => fmt(r.editUi, "s", 3)),
  row("server edit → visible in the API", (r) => fmt(r.editApi, "s", 3)),
  row("runs (restart / edit)", (r) => `${r.warm.length} / ${r.editUi.length}`),
]));
out.push("");

out.push("### Production build\n");
out.push(table(head, [
  row("clean build (deps compiled)", (r) => fmt(r.build.map((b) => b.total))),
  row("  steps", (r) => r.build.at(-1).steps.map((s) => (s === null ? "failed" : `${s.toFixed(1)} s`)).join(" + ")),
  row("after a one-line UI change", (r) => fmt(r.buildIncremental.map((b) => b.total))),
]));
out.push("");

for (const r of runs) for (const e of r.buildErrors ?? []) out.push(`${r.stack}: \`${e.command}\` failed: ${e.message}\n`);
out.push("### What ships\n");
out.push(table(head, [
  row("page code (js, wasm, css, html) raw", (r) => bytes(r.sizes.page.codeRaw)),
  row("page code gzip -9", (r) => bytes(r.sizes.page.codeGzip)),
  row("page code brotli 11", (r) => bytes(r.sizes.page.codeBrotli)),
  row("server binary", (r) => bytes(r.sizes.server.binary ?? r.sizes.server.compiledBinary)),
  row("server bundle (needs the bun runtime)", (r) => (r.sizes.server.bundle ? bytes(r.sizes.server.bundle) : "—")),
]));
out.push("");

out.push("### Dependency footprint\n");
const fp = (r) => r.cold.at(-1).footprint;
out.push(table(head, [
  row("`target/` / `node_modules` after the first dev run", (r) => bytes(fp(r).target ?? fp(r).nodeModules)),
  row("`target/` / `node_modules` after dev and the builds", (r) => bytes(r.sizes.footprint?.target ?? r.sizes.footprint?.nodeModules)),
  row("Cargo home / bun cache", (r) => bytes(fp(r).cargoHome ?? fp(r).bunCache)),
  row("  of which downloaded crates (.crate files)", (r) => (fp(r).registryCache != null ? bytes(fp(r).registryCache) : "—")),
  row("  of which unpacked crate sources", (r) => (fp(r).registrySrc != null ? bytes(fp(r).registrySrc) : "—")),
  row("  of which installed tools", (r) => (fp(r).tools != null ? bytes(fp(r).tools) : "—")),
]));
out.push("");

out.push("### Memory (resident, whole process tree)\n");
out.push(table(head, [
  row("dev, idle after ready", (r) => fmt(r.warm.map((w) => w.devRss), "MiB", 0, MiB)),
  row("production API server, idle (100 notes)", (r) => fmt(r.load.map((l) => l.idleRss), "MiB", 1, MiB)),
  row("production API server, after load", (r) => fmt(r.load.map((l) => l.loadedRss), "MiB", 1, MiB)),
  row("production server start to first answer", (r) => fmt(r.load.map((l) => l.startMs), "ms", 0)),
]));
out.push("");
out.push("Dev processes (last warm run):\n");
for (const r of runs) {
  const procs = r.warm.at(-1).devProcs.filter((p) => p.rss > 2 * MiB).map((p) => `${p.comm} ${bytes(p.rss)}`).join(", ");
  out.push(`- ${r.stack}: ${procs}`);
}
out.push("");

out.push("### Production API, `oha` on loopback (100 notes seeded; every response checked 2xx)\n");
const non2xx = (r) => r.load.reduce((a, l) => a + l.list1.non2xx + l.list64.non2xx + (l.info1?.non2xx ?? 0) + (l.info64?.non2xx ?? 0) + l.create1.non2xx + l.create64.non2xx, 0);
out.push(table(head, [
  row("list, 1 connection, p50", (r) => fmt(r.load.map((l) => l.list1.p50ms), "ms", 3)),
  row("list, 1 connection, p99", (r) => fmt(r.load.map((l) => l.list1.p99ms), "ms", 3)),
  row("list, 64 connections, req/s", (r) => fmt(r.load.map((l) => l.list64.rps), "", 0)),
  row("`/v1/info` (no database), 1 connection, p50", (r) => fmt(r.load.map((l) => l.info1?.p50ms), "ms", 3)),
  row("`/v1/info` (no database), 64 connections, req/s", (r) => fmt(r.load.map((l) => l.info64?.rps), "", 0)),
  row("create, 1 connection, p50", (r) => fmt(r.load.map((l) => l.create1.p50ms), "ms", 3)),
  row("create, 1 connection, p99", (r) => fmt(r.load.map((l) => l.create1.p99ms), "ms", 3)),
  row("create, 64 connections, req/s", (r) => fmt(r.load.map((l) => l.create64.rps), "", 0)),
  row("create, 64 connections, p99", (r) => fmt(r.load.map((l) => l.create64.p99ms), "ms", 2)),
  row("SQLite journal mode", (r) => r.load[0].journalMode || "—"),
  row("non-2xx responses", (r) => String(non2xx(r))),
]));
out.push("");
if (runs.some((r) => r.accept)) {
  out.push(`Acceptance (spec rules 3–13, guard at 20/min): ${runs.map((r) => `${r.stack} ${r.accept ? (r.accept.ok ? "passed" : "FAILED") : "not run"}`).join(", ")}.`);
}
if (race && raced.length) {
  const who = (r) => (r.stack.startsWith("hyperish") ? "hyperish" : "bun");
  raced.sort((a, b) => (who(a) === "hyperish" ? -1 : 1));
  const a = (r) => race.agents[who(r)];
  const mmss = (s) => `${Math.floor(s / 60)} min ${String(s % 60).padStart(2, "0")} s`;
  const rr = (label, f) => [label, ...raced.map((r) => {
    try {
      return f(r) ?? "—";
    } catch {
      return "—";
    }
  })];
  out.push("");
  out.push(`### The race (started ${race.start})\n`);
  out.push(table(["", ...raced.map(who)], [
    rr("first `ACCEPTED` (working dev app)", (r) => mmss(a(r).firstAcceptedSeconds)),
    rr("**done** (dev, production build and tests)", (r) => `**${mmss(a(r).wallSeconds)}**`),
    rr("commands run through the logger", (r) => String(a(r).commands)),
    rr("of which failed", (r) => `${a(r).nonZeroExit.length}: ${a(r).nonZeroExit.map((x) => `\`${x}\``).join(", ")}`),
    rr("acceptance, rerun by the runner", (r) => (r.accept?.ok ? "passed" : "FAILED")),
    rr("warm restart → ready", (r) => fmt(r.warm.map((w) => w.ready))),
    rr("UI edit → visible", (r) => fmt(r.editUi, "s", 3)),
    rr("server edit → visible", (r) => fmt(r.editApi, "s", 3)),
    rr("production build, clean", (r) => fmt(r.build.map((b) => b.total))),
    rr("production build after a one-line change", (r) => fmt(r.buildIncremental.map((b) => b.total))),
    rr("page code gzip -9", (r) => bytes(r.sizes.page.codeGzip)),
    rr("server binary", (r) => bytes(r.sizes.server.binary ?? r.sizes.server.compiledBinary)),
    rr("dev processes, memory", (r) => fmt(r.warm.map((w) => w.devRss), "MiB", 0, MiB)),
    rr("production server memory, idle / after load", (r) => `${fmt(r.load.map((l) => l.idleRss), "MiB", 1, MiB)} / ${fmt(r.load.map((l) => l.loadedRss), "MiB", 1, MiB)}`),
    rr("list, 1 connection p50", (r) => fmt(r.load.map((l) => l.list1.p50ms), "ms", 3)),
    rr("list, 64 connections", (r) => fmt(r.load.map((l) => l.list64.rps), "req/s", 0)),
    rr("create, 1 connection p50", (r) => fmt(r.load.map((l) => l.create1.p50ms), "ms", 3)),
    rr("create, 64 connections", (r) => fmt(r.load.map((l) => l.create64.rps), "req/s", 0)),
    rr("SQLite journal mode", (r) => r.load[0].journalMode),
    rr("non-2xx responses under load", (r) => String(r.load.reduce((n, l) => n + ["list1", "list64", "info1", "info64", "create1", "create64"].reduce((m, k) => m + (l[k]?.non2xx ?? 0), 0), 0))),
  ]));
}
console.log(out.join("\n"));
