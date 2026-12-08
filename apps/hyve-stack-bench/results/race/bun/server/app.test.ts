import { describe, expect, test } from 'bun:test'
import { mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { createApp } from './app.ts'

const setup = (createLimit = 100) => createApp({ dbPath: ':memory:', createLimit }).app
const post = (app: ReturnType<typeof setup>, body: unknown) =>
  app.request('/v1/notes', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: typeof body === 'string' ? body : JSON.stringify(body),
  })
// Response bodies are checked field by field, so read them untyped.
const json = (res: Response): Promise<any> => res.json()
const list = async (app: ReturnType<typeof setup>) => (await json(await app.request('/v1/notes'))).data

describe('notes api', () => {
  test('create stores a note and answers it', async () => {
    const app = setup()
    const res = await post(app, { title: 'first' })
    expect(res.status).toBe(200)
    const { data } = await json(res)
    expect(typeof data.id).toBe('string')
    expect(data.title).toBe('first')
  })

  test('list answers every note in creation order', async () => {
    const app = setup()
    expect(await list(app)).toEqual([])
    const a = (await json(await post(app, { title: 'a' }))).data
    const b = (await json(await post(app, { title: 'b' }))).data
    const res = await app.request('/v1/notes')
    expect(res.status).toBe(200)
    expect((await json(res)).data).toEqual([a, b])
    expect(a.id).not.toBe(b.id)
  })

  test('title length counts code points: 120 emoji pass', async () => {
    const app = setup()
    expect((await post(app, { title: '😀'.repeat(120) })).status).toBe(200)
  })

  test.each([
    ['empty title', { title: '' }],
    ['121 chars', { title: 'x'.repeat(121) }],
    ['121 emoji', { title: '😀'.repeat(121) }],
    ['number title', { title: 7 }],
    ['no title', {}],
    ['array body', [{ title: 'x' }]],
    ['null body', 'null'],
    ['not JSON', 'garbage'],
  ])('refuses %s with 400 invalid_request and stores nothing', async (_, body) => {
    const app = setup()
    const res = await post(app, body)
    expect(res.status).toBe(400)
    const { error } = await json(res)
    expect(error.code).toBe('invalid_request')
    expect(typeof error.message).toBe('string')
    expect(typeof error.requestId).toBe('string')
    expect(error.details).toBeDefined()
    expect(await list(app)).toEqual([])
  })

  test('the length refusal names the title and the 120 limit', async () => {
    const { error } = await json(await post(setup(), { title: '' }))
    expect(error.message).toMatch(/title/i)
    expect(error.message).toContain('120')
  })

  test('creates past the limit get 429 rate_limited and store nothing; GET is not limited', async () => {
    const app = setup(3)
    for (let i = 0; i < 3; i++) expect((await post(app, { title: `n${i}` })).status).toBe(200)
    const res = await post(app, { title: 'over' })
    expect(res.status).toBe(429)
    expect((await json(res)).error.code).toBe('rate_limited')
    const get = await app.request('/v1/notes')
    expect(get.status).toBe(200)
    expect((await json(get)).data.map((n: { title: string }) => n.title)).toEqual(['n0', 'n1', 'n2'])
  })

  test('info answers the api message', async () => {
    const res = await setup().request('/v1/info')
    expect(res.status).toBe(200)
    expect(await json(res)).toEqual({ data: { message: 'notes api v1' } })
  })

  test('unknown /v1 route answers a 404 error body', async () => {
    const res = await setup().request('/v1/nope')
    expect(res.status).toBe(404)
    expect((await json(res)).error.code).toBe('not_found')
  })

  test('notes survive a restart on the same database file', async () => {
    const dir = mkdtempSync(join(tmpdir(), 'notes-test-'))
    try {
      const dbPath = join(dir, 'notes.db')
      const first = createApp({ dbPath, createLimit: 10 })
      await post(first.app, { title: 'kept' })
      first.db.close()
      const second = createApp({ dbPath, createLimit: 10 })
      expect((await list(second.app)).map((n: { title: string }) => n.title)).toEqual(['kept'])
      second.db.close()
    } finally {
      rmSync(dir, { recursive: true, force: true })
    }
  })
})
