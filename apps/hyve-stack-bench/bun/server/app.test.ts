import { Database } from "bun:sqlite";
import { expect, test } from "bun:test";
import { createApp, migrate, type Note } from "./app";

function fixture() {
  const db = new Database(":memory:");
  migrate(db);
  return { db, app: createApp(db) };
}

const post = (title: unknown) => ({
  method: "POST",
  headers: { "content-type": "application/json" },
  body: JSON.stringify({ title }),
});

test("creating a note persists its id and title", async () => {
  const { db, app } = fixture();
  const res = await app.request("/v1/notes", post("first"));
  expect(res.status).toBe(200);
  const { data } = (await res.json()) as { data: Note };
  expect(data.title).toBe("first");
  expect(db.query("SELECT id, title FROM notes").all()).toEqual([data]);
});

test("invalid notes are rejected without writing a row", async () => {
  const { db, app } = fixture();
  for (const title of ["", "x".repeat(121), 7]) {
    const res = await app.request("/v1/notes", post(title));
    expect(res.status).toBe(400);
    const body = (await res.json()) as { error: { code: string } };
    expect(body.error.code).toBe("invalid_request");
  }
  expect(db.query("SELECT * FROM notes").all()).toEqual([]);
});

test("notes are created and listed in order", async () => {
  const { app } = fixture();
  const initial = await app.request("/v1/notes");
  expect(await initial.json()).toEqual({ data: [] });
  const created: Note[] = [];
  for (const title of ["first", "second"]) {
    created.push(((await (await app.request("/v1/notes", post(title))).json()) as { data: Note }).data);
  }
  expect(await (await app.request("/v1/notes")).json()).toEqual({ data: created });
});
