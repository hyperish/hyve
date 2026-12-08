// `bun run dev`: the API (restarted on save by `bun --watch`) and the vite page
// server (hot module replacement), side by side. Ctrl-C, or a signal sent to
// this process alone, stops both; if either exits, the other is stopped too.
const env = { ...process.env, API_PORT: process.env.API_PORT ?? '4627', PAGE_PORT: process.env.PAGE_PORT ?? '4628' }
const children = [
  Bun.spawn(['bun', '--watch', '--no-clear-screen', 'server/index.ts'], { env, stdio: ['inherit', 'inherit', 'inherit'] }),
  Bun.spawn(['./node_modules/.bin/vite'], { env, stdio: ['inherit', 'inherit', 'inherit'] }),
]

let stopping = false
function stop(code: number) {
  if (stopping) return
  stopping = true
  for (const child of children) if (child.exitCode === null) child.kill('SIGTERM')
  Promise.all(children.map((c) => c.exited)).then(() => process.exit(code))
}
for (const signal of ['SIGINT', 'SIGTERM', 'SIGHUP'] as const) process.on(signal, () => stop(0))
for (const child of children) child.exited.then((code) => stop(code ?? 1))
