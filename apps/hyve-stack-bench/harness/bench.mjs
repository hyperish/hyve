// The measurement runner. One stack per invocation:
//
//   node harness/bench.mjs --stack <bun|hyperish-0.1.2|hyperish-main|hyperish-latest> \
//     [--phases cold,warm,edit,build,load] [--runs 3] [--work <dir>] [--out <file>]
//
// Everything is built under --work (default $TMPDIR/hyve-stack-bench), never
// inside a repository. Each cold run gets an empty Cargo home (hyperish) or
// an empty bun cache and temp dir (bun); the last cold run's project is kept
// for the later phases. Raw numbers go to --out as JSON; report.mjs turns
// them into tables.
import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import zlib from "node:zlib";
import { chromium } from "playwright-core";
import { accept } from "./accept.mjs";
import { chromePath } from "./chrome.mjs";
import { layHyperish } from "./overlay.mjs";

const { values: opt } = parseArgs({
  options: {
    stack: { type: "string" },
    phases: { type: "string", default: "cold,warm,edit,build,load" },
    runs: { type: "string", default: "3" },
    "edit-runs": { type: "string", default: "5" },
    work: { type: "string", default: path.join(os.tmpdir(), "hyve-stack-bench") },
    out: { type: "string" },
    "api-port": { type: "string", default: "4517" },
    "page-port": { type: "string", default: "4518" },
    "dev-flag": { type: "string", default: "--web" },
    // Measure an existing project folder named `notes` (the race's), in the
    // user's own Cargo home and bun cache, instead of the cold runs' project.
    project: { type: "string" },
    "shot-out": { type: "string" },
  },
});

const HERE = path.dirname(fileURLToPath(import.meta.url));
const BENCH = path.resolve(HERE, "..");
const RUNS = Number(opt.runs);
const EDIT_RUNS = Number(opt["edit-runs"]);
const API_PORT = Number(opt["api-port"]);
const PAGE_PORT = Number(opt["page-port"]);
const HYVE_MAIN_REV = process.env.HYVE_MAIN_REV ?? "485f5888b6cb96c27b00c7b60267eaf6b084b61d";
const HOME = os.homedir();
const RUSTUP = process.env.RUSTUP_BIN ?? path.join(HOME, ".cargo/bin/rustup");
const BUN = process.env.BUN_BIN ?? which("bun");
const NODE = process.execPath;
const OHA = process.env.OHA ?? which("oha");

const STACKS = {
  "hyperish-0.1.2": {
    kind: "hyperish",
    install: ["cargo", "install", "hyve", "--version", "=0.1.2"],
    init: ["hyve", "init", "notes", "--template", "fullstack"],
  },
  "hyperish-main": {
    kind: "hyperish",
    install: ["cargo", "install", "--git", "https://github.com/hyperish/hyve", "--rev", HYVE_MAIN_REV, "--features", "cli", "hyve"],
    init: ["hyve", "init", "notes", "--template", "fullstack", "--platforms", "web"],
  },
  // The newest hyve on crates.io when the run starts (each cold run records
  // which, from `hyve --version`).
  "hyperish-latest": {
    kind: "hyperish",
    install: ["cargo", "install", "hyve"],
    init: ["hyve", "init", "notes", "--template", "fullstack", "--platforms", "web", "--no-dev"],
  },
  bun: { kind: "bun" },
};
const stack = STACKS[opt.stack];
if (!stack) throw new Error(`--stack must be one of ${Object.keys(STACKS).join(", ")}`);
const ROOT = path.join(path.resolve(opt.work), opt.stack);
fs.mkdirSync(ROOT, { recursive: true });
const OUT = opt.out ?? path.join(ROOT, "results.json");
const result = fs.existsSync(OUT) ? JSON.parse(fs.readFileSync(OUT, "utf8")) : {};
Object.assign(result, { stack: opt.stack, machine: machine(), ports: { api: API_PORT, page: PAGE_PORT } });
const save = () => fs.writeFileSync(OUT, JSON.stringify(result, null, 2));

// ---------------------------------------------------------------- helpers

function which(cmd) {
  const r = spawnSync("/bin/sh", ["-c", `command -v ${cmd}`], { encoding: "utf8" });
  return r.stdout.trim() || cmd;
}
function machine() {
  const sh = (c) => spawnSync("/bin/sh", ["-c", c], { encoding: "utf8" }).stdout.trim();
  return {
    cpu: sh("sysctl -n machdep.cpu.brand_string 2>/dev/null || uname -m"),
    cores: os.cpus().length,
    memGB: Math.round(os.totalmem() / 2 ** 30),
    os: `${os.type()} ${os.release()}`,
    rustc: sh(`${RUSTUP} run stable rustc --version`),
    bun: sh(`${BUN} --version`),
    node: process.version,
    loadavg: os.loadavg().map((x) => +x.toFixed(2)),
  };
}
const now = () => performance.now();
const secs = (ms) => +(ms / 1000).toFixed(3);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
function log(...a) {
  console.log(`[${new Date().toISOString().slice(11, 19)}] ${opt.stack}:`, ...a);
}
function du(p) {
  if (!fs.existsSync(p)) return 0;
  const r = spawnSync("du", ["-sk", p], { encoding: "utf8" });
  return Number(r.stdout.split(/\s/)[0]) * 1024;
}
function rmrf(p) {
  fs.rmSync(p, { recursive: true, force: true });
}
function copyDir(from, to) {
  fs.cpSync(from, to, { recursive: true });
}
function netBytesIn() {
  // Bytes received on every non-loopback interface (approximate: the whole
  // machine's traffic, not only this run's).
  const r = spawnSync("netstat", ["-ib"], { encoding: "utf8" });
  const seen = new Set();
  let total = 0;
  for (const line of r.stdout.split("\n").slice(1)) {
    const f = line.trim().split(/\s+/);
    if (f.length < 7 || f[0].startsWith("lo") || seen.has(f[0]) || !f[2]?.startsWith("<Link")) continue;
    seen.add(f[0]);
    total += Number(f[6]) || 0;
  }
  return total;
}
function portFree(port) {
  return spawnSync("lsof", ["-nP", `-iTCP:${port}`, "-sTCP:LISTEN"]).status !== 0;
}

/** Runs a command to completion; returns { ms, code, out }. */
function run(argv, { cwd, env, logFile }) {
  const t = now();
  const r = spawnSync(argv[0], argv.slice(1), { cwd, env, encoding: "utf8", maxBuffer: 1 << 28 });
  const ms = now() - t;
  const out = (r.stdout ?? "") + (r.stderr ?? "");
  if (logFile) fs.appendFileSync(logFile, `\n$ ${argv.join(" ")}\n${out}\n(exit ${r.status}, ${secs(ms)} s)\n`);
  if (r.status !== 0) throw new Error(`${argv.join(" ")} failed (${r.status}):\n${out.slice(-3000)}`);
  return { ms, out };
}

/** A long-running process in its own process group, with its output kept. */
function start(argv, { cwd, env, logFile }) {
  const child = spawn(argv[0], argv.slice(1), { cwd, env, detached: true, stdio: ["ignore", "pipe", "pipe"] });
  const proc = { child, out: "", lastOutput: now(), exited: false };
  const sink = logFile ? fs.createWriteStream(logFile, { flags: "a" }) : null;
  const t0 = now();
  sink?.write(`\n$ ${argv.join(" ")}   (lines prefixed with seconds since start)\n`);
  for (const s of [child.stdout, child.stderr]) {
    let partial = "";
    s.on("data", (d) => {
      proc.out += d;
      if (proc.out.length > 1 << 22) proc.out = proc.out.slice(-(1 << 21));
      proc.lastOutput = now();
      const lines = (partial + d).split("\n");
      partial = lines.pop();
      const stamp = `[${secs(now() - t0).toFixed(1).padStart(6)}] `;
      for (const line of lines) sink?.write(stamp + line + "\n");
    });
  }
  child.on("exit", (code) => {
    proc.exited = true;
    proc.code = code;
  });
  return proc;
}

function tree(pid) {
  const r = spawnSync("ps", ["-axo", "pid=,ppid=,rss=,comm="], { encoding: "utf8" });
  const rows = r.stdout.trim().split("\n").map((l) => {
    const [p, pp, rss, ...comm] = l.trim().split(/\s+/);
    return { pid: +p, ppid: +pp, rss: +rss * 1024, comm: path.basename(comm.join(" ")) };
  });
  const out = [];
  const walk = (p) => {
    for (const row of rows.filter((x) => x.ppid === p)) {
      out.push(row);
      walk(row.pid);
    }
  };
  const self = rows.find((x) => x.pid === pid);
  if (self) out.push(self);
  walk(pid);
  return out;
}
function rss(pid) {
  const procs = tree(pid);
  return { total: procs.reduce((a, p) => a + p.rss, 0), procs: procs.map((p) => ({ comm: p.comm, rss: p.rss })) };
}

async function stop(proc) {
  if (proc.exited) return;
  const pids = tree(proc.child.pid).map((p) => p.pid);
  try {
    process.kill(-proc.child.pid, "SIGINT");
  } catch {}
  for (let i = 0; i < 100 && !proc.exited; i++) await sleep(100);
  for (const sig of ["SIGTERM", "SIGKILL"]) {
    for (const p of pids) {
      try {
        process.kill(p, sig);
      } catch {}
    }
    await sleep(300);
  }
}

async function waitFor(what, fn, { timeout = 900_000, every = 50, proc } = {}) {
  const t = now();
  for (;;) {
    const v = await fn().catch(() => null);
    if (v) return v;
    if (proc?.exited) throw new Error(`${what}: the process exited (${proc.code})\n${proc.out.slice(-3000)}`);
    if (now() - t > timeout) throw new Error(`${what}: timed out after ${secs(now() - t)} s\n${proc?.out.slice(-3000) ?? ""}`);
    await sleep(every);
  }
}
const ok = async (url) => {
  const r = await fetch(url, { signal: AbortSignal.timeout(2000) });
  await r.arrayBuffer();
  return r.status === 200;
};

const stats = (xs) => {
  const s = [...xs].sort((a, b) => a - b);
  const mid = s.length >> 1;
  return { n: s.length, median: s.length % 2 ? s[mid] : (s[mid - 1] + s[mid]) / 2, min: s[0], max: s.at(-1) };
};

// ---------------------------------------------------------------- stacks

function rustBin(dir) {
  // cargo, rustc and rustup from rustup, without ~/.cargo/bin's other tools
  // (an installed hyve or wasm-bindgen would hide the first-run installs).
  fs.mkdirSync(dir, { recursive: true });
  for (const n of ["cargo", "rustc", "rustup", "rustdoc", "rustfmt", "cargo-fmt", "cargo-clippy", "clippy-driver"]) {
    const p = path.join(dir, n);
    if (!fs.existsSync(p)) fs.symlinkSync(RUSTUP, p);
  }
  return dir;
}

function envFor(runDir) {
  const tmp = path.join(runDir, "tmp");
  fs.mkdirSync(tmp, { recursive: true });
  if (opt.project) {
    const e = { ...process.env, TMPDIR: tmp, TERM: "dumb", NOTES_CREATE_LIMIT: "1000000000" };
    if (stack.kind === "bun") return { ...e, API_PORT: String(API_PORT), PAGE_PORT: String(PAGE_PORT) };
    const toml = path.join(app(runDir), "hyve.toml");
    fs.writeFileSync(toml, fs.readFileSync(toml, "utf8").replace(/(api_proxy\s*=\s*"http:\/\/127\.0\.0\.1:)\d+/, `$1${API_PORT}`));
    return { ...e, APP_ADDR: `127.0.0.1:${API_PORT}` };
  }
  const base = {
    HOME,
    USER: process.env.USER,
    LANG: process.env.LANG ?? "en_US.UTF-8",
    TERM: "dumb",
    TMPDIR: tmp,
    NOTES_CREATE_LIMIT: "1000000000",
  };
  if (stack.kind === "hyperish") {
    const cargoHome = path.join(runDir, "cargo-home");
    return {
      ...base,
      CARGO_HOME: cargoHome,
      RUSTUP_HOME: process.env.RUSTUP_HOME ?? path.join(HOME, ".rustup"),
      PATH: `${cargoHome}/bin:${rustBin(path.join(path.resolve(opt.work), "rust-bin"))}:/usr/bin:/bin:/usr/sbin:/sbin`,
      APP_ADDR: `127.0.0.1:${API_PORT}`,
    };
  }
  return {
    ...base,
    BUN_INSTALL_CACHE_DIR: path.join(runDir, "bun-cache"),
    PATH: `${path.dirname(BUN)}:${path.dirname(NODE)}:/usr/bin:/bin:/usr/sbin:/sbin`,
    API_PORT: String(API_PORT),
    PAGE_PORT: String(PAGE_PORT),
  };
}

const app = (runDir) => path.join(runDir, "notes");

/** Creates the project in runDir; returns the timed steps and, for hyperish, the hyve it used. */
function scaffold(runDir, env, logFile) {
  const steps = {};
  if (stack.kind === "hyperish") {
    steps.install = secs(run(stack.install, { cwd: runDir, env, logFile }).ms);
    steps.init = secs(run(stack.init, { cwd: runDir, env, logFile }).ms);
    const version = run(["hyve", "--version"], { cwd: runDir, env, logFile }).out.trim();
    // The reference files, the API port, and what this hyve's template
    // needs on top (harness/overlay.mjs).
    return { steps, hyve: { version, ...layHyperish(app(runDir), { apiPort: API_PORT, pagePort: PAGE_PORT, hyve: version }) } };
  } else {
    steps.create = secs(run([BUN, "create", "vite", "notes", "--template", "react-ts", "--no-interactive"], { cwd: runDir, env, logFile }).ms);
    for (const p of ["src/App.css", "src/assets", "public/icons.svg"]) rmrf(path.join(app(runDir), p));
    copyDir(path.join(BENCH, "bun"), app(runDir));
    steps.install = secs(run([BUN, "install"], { cwd: app(runDir), env, logFile }).ms);
  }
  return { steps };
}

function devCommand() {
  return stack.kind === "hyperish" ? ["hyve", "dev", ...(opt["dev-flag"] ? [opt["dev-flag"]] : [])] : [BUN, "run", "dev"];
}

/** Starts dev; resolves when the page renders "Notes" and /v1/notes answers through it. */
async function devUntilReady(runDir, env, browser, logFile) {
  // hyperish chooses its page port only where scaffold() declared it
  // (hyve 0.1.3 and later); otherwise serge takes 8080 or the next free one.
  const pagePort = stack.kind === "bun"
    || new RegExp(`^dev-port = ${PAGE_PORT}$`, "m").test(fs.readFileSync(path.join(app(runDir), "Cargo.toml"), "utf8"));
  for (const p of [API_PORT, ...(pagePort ? [PAGE_PORT] : [])]) {
    if (!portFree(p)) throw new Error(`port ${p} is taken; pass --api-port/--page-port`);
  }
  const t0 = now();
  const proc = start(devCommand(), { cwd: app(runDir), env, logFile });
  const pageUrl = await waitFor("page URL", async () => {
    // vite prints where it listens (`localhost` may be IPv6 only).
    if (stack.kind === "bun") return proc.out.replace(/\x1b\[[0-9;]*m/g, "").match(/Local:\s+(http:\/\/[^\s/]+\/)/)?.[1];
    return proc.out.match(/serving \S+ at (http:\/\/127\.0\.0\.1:\d+\/)/)?.[1];
  }, { proc });
  const tPage = await waitFor("page answers", async () => (await ok(pageUrl)) && now(), { proc });
  await waitFor("API answers through the page", async () => ok(new URL("/v1/notes", pageUrl).href), { proc });
  const tApi = now();
  const page = await browser.newPage();
  await page.goto(pageUrl);
  await page.getByText("Notes", { exact: true }).first().waitFor({ timeout: 60_000 });
  const tReady = now();
  return { proc, page, pageUrl, ms: tReady - t0, pageMs: tPage - t0, apiMs: tApi - t0 };
}

// ---------------------------------------------------------------- phases

async function cold(browser) {
  result.cold = [];
  for (let i = 1; i <= RUNS; i++) {
    const runDir = path.join(ROOT, `cold-${i}`);
    rmrf(runDir);
    for (let j = 1; j < i; j++) rmrf(path.join(ROOT, `cold-${j}`)); // disk: keep only the newest
    fs.mkdirSync(runDir, { recursive: true });
    const env = envFor(runDir);
    const logFile = path.join(runDir, "log.txt");
    log(`cold run ${i}/${RUNS}`);
    const net0 = netBytesIn();
    const t0 = now();
    const { steps, hyve } = scaffold(runDir, env, logFile);
    const dev = await devUntilReady(runDir, env, browser, logFile);
    const total = now() - t0;
    const r = {
      steps: { ...steps, dev: secs(dev.ms), devPage: secs(dev.pageMs), devApi: secs(dev.apiMs) },
      total: secs(total),
      netInBytes: netBytesIn() - net0,
      loadavg: os.loadavg().map((x) => +x.toFixed(2)),
      ...(hyve && { hyve }),
    };
    await dev.page.close();
    await stop(dev.proc);
    r.footprint = footprint(runDir);
    if (stack.kind === "hyperish") {
      const tools = path.join(env.CARGO_HOME, "hyve-tools");
      r.toolsInstalled = fs.existsSync(tools) ? fs.readdirSync(tools) : [];
      r.binInstalled = fs.readdirSync(path.join(env.CARGO_HOME, "bin"));
    }
    const lock = path.join(app(runDir), stack.kind === "hyperish" ? "Cargo.lock" : "bun.lock");
    if (fs.existsSync(lock)) fs.copyFileSync(lock, path.join(ROOT, `cold-${i}.${path.basename(lock)}`));
    result.cold.push(r);
    log(`cold ${i}: ${r.total} s`, JSON.stringify(r.steps));
    save();
  }
  result.lastRun = path.join(ROOT, `cold-${RUNS}`);
  save();
}

function footprint(runDir) {
  if (stack.kind === "hyperish") {
    const home = path.join(runDir, "cargo-home");
    return {
      target: du(path.join(app(runDir), "target")),
      cargoHome: du(home),
      registryCache: du(path.join(home, "registry/cache")),
      registrySrc: du(path.join(home, "registry/src")),
      git: du(path.join(home, "git")),
      tools: du(path.join(home, "hyve-tools")) + du(path.join(home, "bin")),
    };
  }
  return {
    nodeModules: du(path.join(app(runDir), "node_modules")),
    bunCache: du(path.join(runDir, "bun-cache")),
    tmp: du(path.join(runDir, "tmp")),
  };
}

function lastRun() {
  if (opt.project) {
    const p = path.resolve(opt.project);
    if (path.basename(p) !== "notes") throw new Error("--project must be a folder named notes");
    return path.dirname(p);
  }
  const d = result.lastRun ?? path.join(ROOT, `cold-${RUNS}`);
  if (!fs.existsSync(app(d))) throw new Error(`no project at ${app(d)}: run the cold phase first`);
  return d;
}

async function warm(browser) {
  const runDir = lastRun();
  const env = envFor(runDir);
  const logFile = path.join(runDir, "log.txt");
  result.warm = [];
  for (let i = 1; i <= RUNS + 2; i++) {
    const dev = await devUntilReady(runDir, env, browser, logFile);
    await sleep(5000);
    const mem = rss(dev.proc.child.pid);
    result.warm.push({ ready: secs(dev.ms), page: secs(dev.pageMs), api: secs(dev.apiMs), devRss: mem.total, devProcs: mem.procs });
    log(`warm ${i}: ${secs(dev.ms)} s, dev RSS ${(mem.total / 2 ** 20).toFixed(0)} MiB`);
    await dev.page.close();
    await stop(dev.proc);
    save();
  }
}

// Where the edit phases change text: the page heading and the /v1/info
// message (spec rules 7 and 9), found in the project's own sources.
const NEEDLES = { ui: [">Notes<", '"Notes"'], api: ["notes api v1"] };
function sourceFiles(dir) {
  const out = [];
  const walk = (d) => {
    for (const e of fs.readdirSync(d, { withFileTypes: true })) {
      if (e.name.startsWith(".") || ["node_modules", "target", "dist", "build", "tests", "migrations"].includes(e.name)) continue;
      const p = path.join(d, e.name);
      if (e.isDirectory()) walk(p);
      else if (/\.(rs|[cm]?[jt]sx?)$/.test(e.name) && !/\.(test|spec)\./.test(e.name)) out.push(p);
    }
  };
  walk(dir);
  return out.sort();
}
function sourceFor(kind, dir) {
  const files = sourceFiles(dir);
  for (const from of NEEDLES[kind]) {
    const file = files.find((f) => fs.readFileSync(f, "utf8").includes(from));
    if (file) return { file, from, to: (k) => (kind === "ui" ? from.replace("Notes", `Notes ${k}`) : from.replace("v1", `v${k}`)) };
  }
  throw new Error(`no source in ${dir} contains ${NEEDLES[kind].join(" or ")}`);
}

async function quiet(proc, ms) {
  await waitFor("quiet", async () => now() - proc.lastOutput > ms, { proc, every: 100 });
}

async function edit(browser) {
  const runDir = lastRun();
  const env = envFor(runDir);
  const logFile = path.join(runDir, "log.txt");
  const dev = await devUntilReady(runDir, env, browser, logFile);
  await quiet(dev.proc, 3000);
  const original = {};
  const write = (kind, k) => {
    const { file, from, to } = sourceFor(kind, app(runDir));
    const current = fs.readFileSync(file, "utf8");
    original[file] ??= current;
    // On top of the current text: in hyperish both edits are in one file.
    fs.writeFileSync(file, current.replace(from, to(k)));
  };
  const settle = async (heading, message) => {
    await waitFor("settled page", async () => (await dev.page.getByText(heading, { exact: true }).count()) > 0, { proc: dev.proc });
    await waitFor("settled API", async () => {
      const r = await fetch(new URL("/v1/info", dev.pageUrl), { signal: AbortSignal.timeout(2000) });
      return (await r.json())?.data?.message === message;
    }, { proc: dev.proc });
    await quiet(dev.proc, 3000);
  };
  result.editUi = [];
  result.editApi = [];
  try {
    for (let i = 0; i < EDIT_RUNS; i++) {
      const k = 100 + i;
      // UI: the heading text, seen in the open page (no manual reload).
      let t = now();
      write("ui", k);
      await waitFor("UI edit visible", async () => (await dev.page.getByText(`Notes ${k}`, { exact: true }).count()) > 0, { proc: dev.proc, every: 20 });
      const ui = now() - t;
      await settle(`Notes ${k}`, "notes api v1");
      // API: the /v1/info message, polled through the page server.
      t = now();
      write("api", k);
      await waitFor("API edit visible", async () => {
        const r = await fetch(new URL("/v1/info", dev.pageUrl), { signal: AbortSignal.timeout(2000) });
        return (await r.json())?.data?.message === `notes api v${k}`;
      }, { proc: dev.proc, every: 20 });
      const api = now() - t;
      result.editUi.push(secs(ui));
      result.editApi.push(secs(api));
      log(`edit ${i + 1}: ui ${secs(ui)} s, api ${secs(api)} s`);
      save();
      // Back to the original before the next round (and let it rebuild).
      for (const f of Object.keys(original)) fs.writeFileSync(f, original[f]);
      await settle("Notes", "notes api v1");
    }
  } finally {
    for (const f of Object.keys(original)) fs.writeFileSync(f, original[f]);
    await dev.page.close();
    await stop(dev.proc);
  }
}

// In hyve 0.1.2 and at 485f5888, `hyve build` does not build the server
// binary (it needs the `server` feature), so production needs this as well.
// Later `hyve build` builds it itself, with the features the package
// declares, at the path load() starts it from; there build() leaves this
// step out instead of building it again with the default features.
const SERVER_BUILD = ["cargo", "build", "--release", "--features", "server", "--bin", "notes-server"];

function buildSteps() {
  if (stack.kind === "hyperish") return [["hyve", "build"], SERVER_BUILD];
  return [[BUN, "run", "build"], [BUN, "build", "--minify", "--target", "bun", "server/index.ts", "--outfile", "build/server.js"]];
}

async function build() {
  const runDir = lastRun();
  const env = envFor(runDir);
  const dir = app(runDir);
  const logFile = path.join(runDir, "log.txt");
  // A failing step is recorded (its time is null) and the others still run.
  result.buildErrors = [];
  const time = (argv) => {
    try {
      return secs(run(argv, { cwd: dir, env, logFile }).ms);
    } catch (e) {
      const message = String(e.message).split("\n").filter((l) => /error/i.test(l)).slice(0, 3).join(" / ");
      if (!result.buildErrors.some((x) => x.command === argv.join(" "))) result.buildErrors.push({ command: argv.join(" "), message });
      log(`FAILED: ${argv.join(" ")}: ${message}`);
      return null;
    }
  };
  // Whether `hyve build` leaves the server binary itself: seen once, after
  // the first `hyve build` that succeeds on a clean target/release, and kept
  // for the rebuilds, where an earlier binary is still there.
  delete result.hyveBuildsServer;
  const steps = (clean = false) => {
    const times = [];
    for (const argv of buildSteps()) {
      if (argv === SERVER_BUILD && result.hyveBuildsServer) continue;
      times.push(time(argv));
      if (clean && argv[0] === "hyve" && result.hyveBuildsServer === undefined && times.at(-1) !== null) {
        result.hyveBuildsServer = fs.existsSync(path.join(dir, "target/release/notes-server"));
      }
    }
    return times;
  };
  const total = (xs) => (xs.every((x) => x !== null) ? +xs.reduce((a, b) => a + b, 0).toFixed(3) : null);
  result.build = [];
  for (let i = 1; i <= RUNS; i++) {
    for (const p of stack.kind === "hyperish"
      ? ["target/release", "target/wasm32-unknown-unknown/release", "target/serge"]
      : ["dist", "build", "node_modules/.tmp", "node_modules/.vite"]) rmrf(path.join(dir, p));
    const s = steps(true);
    result.build.push({ steps: s, total: total(s) });
    log(`build ${i}: ${JSON.stringify(s)}`);
    save();
  }
  // Incremental: one-line UI change, then build again.
  const s = sourceFor("ui", dir);
  const original = fs.readFileSync(s.file, "utf8");
  result.buildIncremental = [];
  try {
    for (let i = 1; i <= RUNS; i++) {
      fs.writeFileSync(s.file, original.replace(s.from, s.to(200 + i)));
      const t = steps();
      result.buildIncremental.push({ steps: t, total: total(t) });
      log(`incremental build ${i}: ${JSON.stringify(t)}`);
    }
  } finally {
    fs.writeFileSync(s.file, original);
  }
  // Leave the original built, alone: the page's output folder keeps the
  // hashed assets of every earlier build.
  result.footprintBeforeFinalBuild = footprint(runDir);
  rmrf(path.join(dir, stack.kind === "hyperish" ? "target/serge" : "dist"));
  steps();
  result.sizes = sizes(runDir);
  save();
}

function filesUnder(dir) {
  const out = [];
  const walk = (d) => {
    for (const e of fs.readdirSync(d, { withFileTypes: true })) {
      const p = path.join(d, e.name);
      if (e.isDirectory()) walk(p);
      else out.push(p);
    }
  };
  if (fs.existsSync(dir)) walk(dir);
  return out;
}

function sizes(runDir) {
  const dir = app(runDir);
  const pageDir = stack.kind === "hyperish" ? path.join(dir, "target/serge/notes") : path.join(dir, "dist");
  const page = { files: [], raw: 0, gzip: 0, brotli: 0, codeRaw: 0, codeGzip: 0, codeBrotli: 0 };
  for (const f of filesUnder(pageDir)) {
    const b = fs.readFileSync(f);
    const gz = zlib.gzipSync(b, { level: 9 }).length;
    const br = zlib.brotliCompressSync(b, { params: { [zlib.constants.BROTLI_PARAM_QUALITY]: 11 } }).length;
    const rel = path.relative(pageDir, f);
    page.files.push({ file: rel, raw: b.length, gzip: gz, brotli: br });
    page.raw += b.length;
    page.gzip += gz;
    page.brotli += br;
    if (/\.(m?js|wasm|css|html)$/.test(f) && !/serge-bundle\.json|pages\//.test(rel)) {
      page.codeRaw += b.length;
      page.codeGzip += gz;
      page.codeBrotli += br;
    }
  }
  const size = (p) => (fs.existsSync(path.join(dir, p)) ? fs.statSync(path.join(dir, p)).size : null);
  const server = stack.kind === "hyperish"
    ? { binary: size("target/release/notes-server") }
    : { compiledBinary: size("build/notes-server"), bundle: size("build/server.js") };
  return { page, server, footprint: footprint(runDir) };
}

async function load() {
  const runDir = lastRun();
  const dir = app(runDir);
  const env = envFor(runDir);
  const dbFile = path.join(runDir, "load.sqlite");
  const base = `http://127.0.0.1:${API_PORT}`;
  const serverArgv = stack.kind === "hyperish" ? [path.join(dir, "target/release/notes-server")] : [path.join(dir, "build/notes-server")];
  const serverEnv = stack.kind === "hyperish"
    ? { ...env, HYPERISH_ORBIC_DATABASE_URL: `sqlite:${dbFile}?mode=rwc` }
    : { ...env, NODE_ENV: "production", DATABASE_PATH: dbFile };
  const oha = (args) => {
    const r = spawnSync(OHA, ["--no-tui", "--output-format", "json", ...args], { encoding: "utf8", maxBuffer: 1 << 26 });
    if (r.status !== 0) throw new Error(`oha ${args.join(" ")}: ${r.stderr}`);
    const j = JSON.parse(r.stdout);
    const codes = j.statusCodeDistribution ?? {};
    const non2xx = Object.entries(codes).filter(([c]) => !c.startsWith("2")).reduce((a, [, n]) => a + n, 0);
    return {
      rps: +j.summary.requestsPerSec.toFixed(0),
      p50ms: +(j.latencyPercentiles.p50 * 1000).toFixed(3),
      p99ms: +(j.latencyPercentiles.p99 * 1000).toFixed(3),
      codes,
      non2xx,
      errors: j.errorDistribution ?? {},
    };
  };
  const post = ["-m", "POST", "-H", "content-type: application/json", "-d", '{"title":"load test note"}'];
  result.load = [];
  for (let i = 1; i <= RUNS; i++) {
    for (const f of [dbFile, `${dbFile}-wal`, `${dbFile}-shm`, `${dbFile}-journal`]) rmrf(f);
    const t0 = now();
    const proc = start(serverArgv, { cwd: dir, env: serverEnv, logFile: path.join(runDir, "load-server.log") });
    await waitFor("prod server", () => ok(`${base}/v1/notes`), { proc, every: 5 });
    const startMs = now() - t0;
    for (let n = 0; n < 100; n++) {
      await fetch(`${base}/v1/notes`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ title: `seed ${n}` }) });
    }
    await sleep(3000);
    const idle = rss(proc.child.pid).total;
    const r = {
      startMs: +startMs.toFixed(1),
      idleRss: idle,
      list1: oha(["-c", "1", "-n", "3000", `${base}/v1/notes`]),
      list64: oha(["-c", "64", "-z", "5s", `${base}/v1/notes`]),
      // No database: what the HTTP layer and framework cost on their own.
      info1: oha(["-c", "1", "-n", "3000", `${base}/v1/info`]),
      info64: oha(["-c", "64", "-z", "5s", `${base}/v1/info`]),
      create1: oha(["-c", "1", "-n", "1000", ...post, `${base}/v1/notes`]),
      create64: oha(["-c", "64", "-z", "5s", ...post, `${base}/v1/notes`]),
    };
    r.loadedRss = rss(proc.child.pid).total;
    await stop(proc);
    const jm = spawnSync("sqlite3", [dbFile, "PRAGMA journal_mode;"], { encoding: "utf8" });
    r.journalMode = jm.stdout.trim();
    result.load.push(r);
    log(`load ${i}: list c1 p50 ${r.list1.p50ms} ms, list c64 ${r.list64.rps} rps, create c1 p50 ${r.create1.p50ms} ms, create c64 ${r.create64.rps} rps, idle ${(idle / 2 ** 20).toFixed(1)} MiB`);
    save();
  }
}

/** A screenshot of the dev page with three notes and a refusal showing. */
async function shot(browser) {
  const runDir = lastRun();
  const env = envFor(runDir);
  const dev = await devUntilReady(runDir, env, browser, path.join(runDir, "log.txt"));
  try {
    const page = await browser.newPage({ viewport: { width: 640, height: 400 }, deviceScaleFactor: 2 });
    const have = (await (await fetch(new URL("/v1/notes", dev.pageUrl))).json()).data.map((n) => n.title);
    for (const title of ["Buy oat milk", "Call the plumber about the kitchen sink", "Ideas: a notes app in two stacks"]) {
      if (!have.includes(title)) {
        await fetch(new URL("/v1/notes", dev.pageUrl), { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ title }) });
      }
    }
    await page.goto(dev.pageUrl);
    await page.getByText("Ideas: a notes app in two stacks").first().waitFor({ timeout: 30_000 });
    await page.getByRole("button", { name: "Add" }).click();
    await page.getByText(/title/i).filter({ hasText: /120/ }).first().waitFor({ timeout: 10_000 });
    const file = path.resolve(opt["shot-out"] ?? path.join(ROOT, `${opt.stack}.png`));
    await page.screenshot({ path: file, fullPage: true });
    result.screenshot = file;
    log(`screenshot ${file}`);
    await page.close();
  } finally {
    await dev.page.close();
    await stop(dev.proc);
  }
}

// ---------------------------------------------------------------- main

const browser = await chromium.launch({ executablePath: chromePath() });
try {
  for (const phase of opt.phases.split(",")) {
    log(`phase ${phase}`);
    if (phase === "cold") await cold(browser);
    else if (phase === "warm") await warm(browser);
    else if (phase === "edit") await edit(browser);
    else if (phase === "build") await build();
    else if (phase === "load") await load();
    else if (phase === "shot") await shot(browser);
    else if (phase === "accept") {
      const runDir = lastRun();
      const env = { ...envFor(runDir), NOTES_CREATE_LIMIT: "20" };
      const dev = await devUntilReady(runDir, env, browser, path.join(runDir, "log.txt"));
      try {
        result.accept = await accept(browser, dev.pageUrl, { limit: 20 });
        log(`accept: ${result.accept.ok ? "ACCEPTED" : "REJECTED"}`);
        for (const r of result.accept.results.filter((x) => !x.ok)) log(`  FAIL rule ${r.rule}: ${r.detail}`);
      } finally {
        await dev.page.close();
        await stop(dev.proc);
      }
      save();
    } else throw new Error(`unknown phase ${phase}`);
  }
} finally {
  await browser.close();
  save();
  log(`results in ${OUT}`);
}
