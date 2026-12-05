import { createApp } from './app.ts'

const port = Number(process.env.API_PORT ?? 4627)
const createLimit = Number(process.env.NOTES_CREATE_LIMIT ?? 30)
const dbPath = process.env.DATABASE_PATH ?? 'notes.db'

if (!Number.isInteger(createLimit) || createLimit < 0) throw new Error(`NOTES_CREATE_LIMIT must be a whole number, got ${process.env.NOTES_CREATE_LIMIT}`)

const { app } = createApp({ dbPath, createLimit, staticRoot: './dist' })

const server = Bun.serve({
  port,
  fetch: (req, srv) => app.fetch(req, { ip: srv.requestIP(req)?.address }),
})

console.log(`notes api on http://localhost:${server.port} (db ${dbPath}, ${createLimit} creates/min)`)
