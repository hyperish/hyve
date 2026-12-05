import { Database } from 'bun:sqlite'
import { Hono, type Context } from 'hono'
import { serveStatic } from 'hono/bun'

export type Note = { id: string; title: string }

type Env = { Bindings: { ip?: string }; Variables: { requestId: string } }

export type AppOptions = {
  /** SQLite file path, or ":memory:". */
  dbPath: string
  /** Most POST /v1/notes per client address per minute. */
  createLimit: number
  /** Directory of the built page, served at `/`. */
  staticRoot?: string
}

const WINDOW_MS = 60_000
const MAX_TITLE = 120

export function openDb(path: string): Database {
  const db = new Database(path, { create: true, strict: true })
  db.run('PRAGMA journal_mode = WAL')
  db.run(`CREATE TABLE IF NOT EXISTS notes (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT NOT NULL UNIQUE,
    title TEXT NOT NULL
  )`)
  return db
}

function fail(c: Context<Env>, status: 400 | 404 | 429 | 500, code: string, message: string, details: Record<string, unknown> = {}) {
  return c.json({ error: { code, message, details, requestId: c.get('requestId') ?? crypto.randomUUID() } }, status)
}

/** Sliding-window counter: timestamps of the requests in the last minute, per key. */
function rateLimiter(limit: number) {
  const hits = new Map<string, number[]>()
  const sweep = setInterval(() => {
    const cutoff = Date.now() - WINDOW_MS
    for (const [key, times] of hits) if (times[times.length - 1] <= cutoff) hits.delete(key)
  }, WINDOW_MS)
  sweep.unref?.()
  return (key: string) => {
    const now = Date.now()
    const times = (hits.get(key) ?? []).filter((t) => t > now - WINDOW_MS)
    const allowed = times.length < limit
    if (allowed) times.push(now)
    hits.set(key, times)
    const retryAfter = Math.max(1, Math.ceil((times[0] + WINDOW_MS - now) / 1000))
    return { allowed, remaining: Math.max(0, limit - times.length), retryAfter }
  }
}

export function createApp({ dbPath, createLimit, staticRoot }: AppOptions) {
  const db = openDb(dbPath)
  const listNotes = db.query<Note, []>('SELECT id, title FROM notes ORDER BY seq')
  const insertNote = db.query<null, { id: string; title: string }>('INSERT INTO notes (id, title) VALUES ($id, $title)')
  const limitCreate = rateLimiter(createLimit)

  const app = new Hono<Env>()

  app.use(async (c, next) => {
    c.set('requestId', crypto.randomUUID())
    await next()
    c.header('X-Request-Id', c.get('requestId'))
  })

  app.get('/v1/info', (c) => c.json({ data: { message: 'notes api v1' } }))

  app.get('/v1/notes', (c) => c.json({ data: listNotes.all() }))

  app.post('/v1/notes', async (c) => {
    const verdict = limitCreate(c.env?.ip ?? 'local')
    c.header('RateLimit-Limit', String(createLimit))
    c.header('RateLimit-Remaining', String(verdict.remaining))
    if (!verdict.allowed) {
      c.header('Retry-After', String(verdict.retryAfter))
      return fail(c, 429, 'rate_limited', `Too many notes created; at most ${createLimit} per minute. Try again in ${verdict.retryAfter} s.`, {
        limit: createLimit,
        retryAfterSeconds: verdict.retryAfter,
      })
    }

    const body: unknown = await c.req.json().catch(() => undefined)
    const title = body !== null && typeof body === 'object' && !Array.isArray(body) ? (body as { title?: unknown }).title : undefined
    if (typeof title !== 'string') {
      return fail(c, 400, 'invalid_request', 'The body must be a JSON object with a string title of 1 to 120 characters.', { field: 'title' })
    }
    const length = [...title].length
    if (length < 1 || length > MAX_TITLE) {
      return fail(c, 400, 'invalid_request', `The title must be 1 to ${MAX_TITLE} characters long (got ${length}).`, {
        field: 'title',
        min: 1,
        max: MAX_TITLE,
        length,
      })
    }

    const note: Note = { id: crypto.randomUUID(), title }
    insertNote.run(note)
    return c.json({ data: note })
  })

  app.all('/v1/*', (c) => fail(c, 404, 'not_found', `No route for ${c.req.method} ${c.req.path}.`))

  if (staticRoot) app.use('*', serveStatic({ root: staticRoot }))

  app.notFound((c) => fail(c, 404, 'not_found', `Not found: ${c.req.path}`))
  app.onError((err, c) => {
    console.error(err)
    return fail(c, 500, 'internal', 'Internal server error.')
  })

  return { app, db }
}
