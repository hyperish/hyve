# Notes

A notes app: React page (vite) + JSON API (hono on bun) + SQLite (`bun:sqlite`).

```sh
bun install
bun run dev      # API on $API_PORT (4627, restarts on save) + page on $PAGE_PORT (4628, HMR; proxies /v1)
bun test         # server tests
bun run build    # dist/ (page) + build/notes-server (compiled API that also serves dist/)
NODE_ENV=production API_PORT=4627 DATABASE_PATH=notes.db ./build/notes-server
```

Environment: `API_PORT`, `PAGE_PORT`, `DATABASE_PATH` (default `notes.db`),
`NOTES_CREATE_LIMIT` (creates per minute per client address, default 30).
