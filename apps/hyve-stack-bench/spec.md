# Notes: the app both stacks build

This is the whole requirement. The hyperish reference starts from
`hyve init --template fullstack`; the bun reference starts from
`bun create vite --template react-ts` with hono and `bun:sqlite`. The race
agents get this file and nothing else about the app.

`accept.mjs` checks every numbered rule below against a running app. An app
is "working" when it passes.

## Data

1. A note has an `id` (a string the server assigns, unique) and a `title`
   (a string).
2. Notes are stored in SQLite, in a file, so they survive a server restart.
   The table is created at server start if it does not exist.

## API

All routes are under `/v1` and speak JSON. Success bodies are
`{"data": …}`. Failure bodies are
`{"error": {"code": "…", "message": "…", "details": {…}, "requestId": "…"}}`.

3. `GET /v1/notes` answers `200` with `{"data": [note, …]}`: every note, in
   the order they were created.
4. `POST /v1/notes` with `{"title": "…"}` stores a note and answers `200`
   with `{"data": note}`.
5. The title must be 1 to 120 characters long (counted as Unicode code
   points, not trimmed). Otherwise, or when the body is not a JSON object with
   a string `title`, the answer is `400` with `error.code` `invalid_request`,
   and nothing is stored.
6. Guard: `POST /v1/notes` accepts at most `NOTES_CREATE_LIMIT` requests per
   minute from one client address (default 30, read from the environment at
   server start). Past that it answers `429` with `error.code`
   `rate_limited` and stores nothing. `GET` routes are not limited.
7. `GET /v1/info` answers `200` with `{"data": {"message": "notes api v1"}}`.
   (The benchmark edits this string to time the server's reload.)

## Page

8. The page is served at `/` and calls the API on its own origin (`/v1/…`);
   in development the page's server forwards `/v1` to the API server.
9. It shows the heading text `Notes`.
10. It shows every note's title, in creation order, once loaded.
11. It has one text field with the placeholder `Title` and a button labelled
    `Add`. Clicking `Add`, or pressing Enter in the field, creates a note from
    the field's text.
12. After a successful create the new title appears in the list and the field
    is emptied.
13. When the create is refused, a message appears on the page next to the
    form, and no note is added to the list. For a title that is empty or too
    long, the message contains the word `title` and the number `120`.

## Running it

14. One command starts development: the API server and the page, rebuilt and
    reloaded when a source file is saved. The page reloads itself (or swaps
    in the change) without the user pressing reload.
15. The API port and page port can be chosen (bun: `API_PORT` and
    `PAGE_PORT`; hyperish from hyve 0.1.3: `server-port` and `dev-port`
    under `[package.metadata.hyve]` in `Cargo.toml`, with `[serge]
    api_proxy` in `hyve.toml` naming the API). hyve 0.1.2, which the
    2026-12-03 race used, chooses only the API port (`APP_ADDR` and
    `[serge] api_proxy`); its page server takes 8080 or the next free
    port.
16. One command makes the production build: the page's static files and the
    API server, both optimized.
17. Server tests cover create, list, and the validation refusal, and pass.
