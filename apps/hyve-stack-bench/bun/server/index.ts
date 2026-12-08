// The API server. In production (`NODE_ENV=production`) it also serves the
// built page from dist/.
import { Database } from "bun:sqlite";
import { serveStatic } from "hono/bun";
import { createApp, migrate } from "./app";

const db = new Database(process.env.DATABASE_PATH ?? "notes.sqlite", { create: true });
migrate(db);

const app = createApp(db, Number(process.env.NOTES_CREATE_LIMIT ?? 30));
if (process.env.NODE_ENV === "production") {
  app.use("/*", serveStatic({ root: process.env.DIST_DIR ?? "./dist" }));
  app.get("*", serveStatic({ path: `${process.env.DIST_DIR ?? "./dist"}/index.html` }));
}

const server = Bun.serve({
  hostname: "127.0.0.1",
  port: Number(process.env.API_PORT ?? 3000),
  fetch: app.fetch,
});
console.log(`notes api on ${server.url}v1`);
