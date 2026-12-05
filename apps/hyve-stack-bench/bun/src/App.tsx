import { useEffect, useState, type FormEvent } from "react";

type Note = { id: string; title: string };
type Failure = { error: { code: string; message: string } };

export default function App() {
  const [notes, setNotes] = useState<Note[]>([]);
  const [draft, setDraft] = useState("");
  const [status, setStatus] = useState("Loading…");

  useEffect(() => {
    fetch("/v1/notes")
      .then((r) => r.json() as Promise<{ data: Note[] } | Failure>)
      .then((body) => {
        if ("data" in body) {
          setNotes(body.data);
          setStatus("");
        } else setStatus(`Could not load the notes: ${body.error.message}`);
      })
      .catch((e: Error) => setStatus(`Could not load the notes: ${e.message}`));
  }, []);

  async function save(event: FormEvent) {
    event.preventDefault();
    try {
      const res = await fetch("/v1/notes", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ title: draft }),
      });
      const body = (await res.json()) as { data: Note } | Failure;
      if ("data" in body) {
        setNotes((v) => [...v, body.data]);
        setDraft("");
        setStatus("");
      } else setStatus(`The server refused: ${body.error.message}`);
    } catch (e) {
      setStatus(`The server refused: ${(e as Error).message}`);
    }
  }

  return (
    <main className="card">
      <h1>Notes</h1>
      <form onSubmit={save}>
        <input
          value={draft}
          placeholder="Title"
          onChange={(e) => setDraft(e.target.value)}
        />
        <button type="submit">Add</button>
      </form>
      {status && <p role="status">{status}</p>}
      <ul>
        {notes.map((note) => (
          <li key={note.id}>{note.title}</li>
        ))}
      </ul>
    </main>
  );
}
