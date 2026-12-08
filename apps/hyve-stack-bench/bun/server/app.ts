// The API: list and create notes, plus /v1/info. Creating is limited per
// client address (spec rule 6).
import type { Database } from "bun:sqlite";
import { Hono, type Context } from "hono";
import { getConnInfo } from "hono/bun";

export type Note = { id: string; title: string };

export function migrate(db: Database) {
  db.run(
    "CREATE TABLE IF NOT EXISTS notes (id TEXT PRIMARY KEY NOT NULL, title TEXT NOT NULL)",
  );
}

function fail(
  c: Context,
  status: 400 | 429,
  code: string,
  message: string,
  details: Record<string, unknown> = {},
) {
  return c.json(
    { error: { code, message, details, requestId: Bun.randomUUIDv7() } },
    status,
  );
}

function clientAddress(c: Context): string {
  try {
    return getConnInfo(c).remote.address ?? "unknown";
  } catch {
    return "unknown"; // app.request() in tests has no socket
  }
}

export function createApp(db: Database, createLimit = 30) {
  const all = db.query<Note, []>("SELECT id, title FROM notes ORDER BY rowid");
  const insert = db.query<Note, [string, string]>(
    "INSERT INTO notes (id, title) VALUES (?, ?) RETURNING id, title",
  );
  const windows = new Map<string, { count: number; resetAt: number }>();

  const api = new Hono();
  api.get("/notes", (c) => c.json({ data: all.all() }));
  api.get("/info", (c) => c.json({ data: { message: "notes api v1" } }));
  api.post("/notes", async (c) => {
    const now = Date.now();
    const key = clientAddress(c);
    let w = windows.get(key);
    if (!w || now >= w.resetAt) {
      w = { count: 0, resetAt: now + 60_000 };
      windows.set(key, w);
    }
    if (++w.count > createLimit) {
      return fail(c, 429, "rate_limited", "too many requests; try again later", {
        retryAfter: Math.ceil((w.resetAt - now) / 1000),
      });
    }

    let body: unknown;
    try {
      body = await c.req.json();
    } catch {
      return fail(c, 400, "invalid_request", "malformed request body: not JSON", { path: "$" });
    }
    const title = (body as { title?: unknown } | null)?.title;
    if (typeof title !== "string") {
      return fail(c, 400, "invalid_request", "malformed request body: $.title must be a string", {
        path: "$.title",
      });
    }
    const length = [...title].length;
    if (length < 1 || length > 120) {
      const message = `must be 1 to 120 characters long (got ${length})`;
      return fail(c, 400, "invalid_request", `validation failed: $.title: ${message}`, {
        fields: [{ path: "$.title", rule: "len", message, min: 1, max: 120 }],
      });
    }
    return c.json({ data: insert.get(Bun.randomUUIDv7(), title)! });
  });

  return new Hono().route("/v1", api);
}
