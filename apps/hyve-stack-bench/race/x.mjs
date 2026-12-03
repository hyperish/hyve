// `./x <command> [args…]`: runs the command as if typed, and appends one
// line to race-log.jsonl next to this file: when it started, the command,
// its exit code (or the signal that stopped it), and how long it ran.
import { spawn } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const logFile = path.join(path.dirname(fileURLToPath(import.meta.url)), "race-log.jsonl");
const [cmd, ...args] = process.argv.slice(2);
if (!cmd) {
  console.error("usage: ./x <command> [args…]");
  process.exit(2);
}
const started = new Date();
const t0 = performance.now();
const child = spawn(cmd, args, { stdio: "inherit" });
const forward = (sig) => () => child.kill(sig);
for (const sig of ["SIGINT", "SIGTERM", "SIGHUP"]) process.on(sig, forward(sig));
const done = (code, signal) => {
  fs.appendFileSync(logFile, JSON.stringify({
    at: started.toISOString(), cwd: process.cwd(), command: [cmd, ...args].join(" "),
    exit: code, signal, seconds: +((performance.now() - t0) / 1000).toFixed(3),
  }) + "\n");
  process.exit(code ?? 1);
};
child.on("exit", done);
child.on("error", (e) => {
  console.error(String(e));
  done(127, null);
});
