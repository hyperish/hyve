// `bun dev`: the API server (restarted on save) and the vite page server
// (hot reload), stopped together.
const procs = [
  Bun.spawn(["bun", "--watch", "server/index.ts"], { stdio: ["inherit", "inherit", "inherit"] }),
  Bun.spawn(["bun", "run", "vite"], { stdio: ["inherit", "inherit", "inherit"] }),
];
const stop = () => {
  for (const p of procs) p.kill();
  process.exit(0);
};
process.on("SIGINT", stop);
process.on("SIGTERM", stop);
await Promise.race(procs.map((p) => p.exited));
stop();
