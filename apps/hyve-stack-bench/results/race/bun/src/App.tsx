import { useEffect, useState, type FormEvent } from 'react'

type Note = { id: string; title: string }
type ApiError = { code: string; message: string }

async function api<T>(path: string, init?: RequestInit): Promise<T> {
  const res = await fetch(path, init)
  const body = await res.json().catch(() => null)
  if (!res.ok || !body || !('data' in body)) {
    throw (body?.error as ApiError | undefined) ?? { code: 'network', message: `Request failed (${res.status}).` }
  }
  return body.data as T
}

export default function App() {
  const [notes, setNotes] = useState<Note[] | null>(null)
  const [title, setTitle] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)

  useEffect(() => {
    let live = true
    api<Note[]>('/v1/notes').then(
      (rows) => live && setNotes(rows),
      (e: ApiError) => live && setError(e.message),
    )
    return () => {
      live = false
    }
  }, [])

  async function add(event: FormEvent) {
    event.preventDefault()
    if (busy) return
    setBusy(true)
    setError(null)
    try {
      const note = await api<Note>('/v1/notes', {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ title }),
      })
      setNotes((rows) => [...(rows ?? []), note])
      setTitle('')
    } catch (e) {
      setError((e as ApiError).message ?? String(e))
    } finally {
      setBusy(false)
    }
  }

  return (
    <main>
      <h1>Notes</h1>
      <form onSubmit={add} aria-describedby="form-error">
        <input
          aria-label="Title"
          placeholder="Title"
          value={title}
          onChange={(e) => setTitle(e.target.value)}
          autoFocus
        />
        <button type="submit">Add</button>
      </form>
      <p id="form-error" className="error" role="alert">
        {error}
      </p>
      {notes === null ? (
        <p className="muted">Loading…</p>
      ) : notes.length === 0 ? (
        <p className="muted">No notes yet.</p>
      ) : (
        <ul>
          {notes.map((n) => (
            <li key={n.id}>{n.title}</li>
          ))}
        </ul>
      )}
    </main>
  )
}
