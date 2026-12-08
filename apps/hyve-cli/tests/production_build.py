#!/usr/bin/env python3
"""`hyve build` on each kind of project `hyve init` makes, as a new user
types it (docs/01-dx-and-dsl.md §2: `hyve build` builds the orbic server
binary and the serge web bundle), and the built server run as a deployment
runs it (§2, 배포).

    python3 production_build.py <path to the hyve executable> [<project>...]

The projects are the keys of PROJECTS; all of them without any. Each is
created with `hyve init` in a new temporary folder and built with `hyve
build`, which must succeed and leave what ships: the page bundle when the UI
runs on the web, the server executable, and the app's executable when it
runs on the desktop. The framework tools must already be where `hyve` finds
them: `hyve dev` installs them, `hyve build` does not. With
CARGO_TARGET_DIR set the builds share it (the projects' names differ).

Each server is then started twice from an empty folder, so without the
project's hyve.toml and migrations/: as built, and copied elsewhere. A
server that serves a page finds it itself as built, and is given a copy of
it with APP_SITE_DIR when copied. Each time it listens on a free loopback
port the system picks (APP_ADDR=127.0.0.1:0, never 3000 or 8080) and gets
a new SQLite file. It must answer the page at `/` and every asset of the
bundle's manifest when it has a page, and `/v1/notes` (which needs its
compiled-in migrations), and exit 0 on SIGTERM.

The monorepo's server is also started in apps/api, inside the project,
with a relative APP_SITE_DIR naming a copy of the page beside it: it moves
to the project's root when it starts, and must still find that page.

`added-api` is a server `hyve add api` adds to a Cargo workspace that has
no hyve.toml and no migrations/. `hyve add` makes an empty migrations/;
the server built then must start from an empty folder and answer
`/v1/health`. With a migration added and the server built again, the copy
run elsewhere must have created its table.
"""
import json, os, queue, re, shutil, signal, subprocess, sys, tempfile, threading, time
import urllib.error, urllib.request

HYVE = os.path.abspath(sys.argv[1])
EXE = ".exe" if os.name == "nt" else ""

# project: (name, `hyve init` options, files `hyve build` leaves in the
# target directory, and the server with the folder of the page it serves
# (None without one), both in the target directory, or None)
PROJECTS = {
    # What bare `hyve init` makes: a full-stack app for the web.
    "fullstack": (
        "notes",
        [],
        ["serge/notes/serge-bundle.json", "release/notes-server"],
        ("release/notes-server", "serge/notes"),
    ),
    "fullstack-desktop": (
        "desk-notes",
        ["--platforms", "web,desktop"],
        [
            "serge/desk-notes/serge-bundle.json",
            "release/desk-notes-server",
            "release/desk-notes",
        ],
        ("release/desk-notes-server", "serge/desk-notes"),
    ),
    "serge-app": ("counter", ["--template", "serge-app"], ["serge/counter/serge-bundle.json"], None),
    "orbic-service": (
        "notes-api",
        ["--template", "orbic-service"],
        ["release/notes-api"],
        ("release/notes-api", None),
    ),
    # Its packages are always `web` and `api`.
    "monorepo": (
        "stack",
        ["--template", "monorepo"],
        ["serge/web/serge-bundle.json", "release/api"],
        ("release/api", "serge/web"),
    ),
    # Made by `hyve add api`, not `hyve init` (see the top).
    "added-api": None,
}

# Seconds the server may take to say where it listens, and to stop.
STARTS = 60
STOPS = 15


def run(args, cwd):
    started = time.monotonic()
    done = subprocess.run(args, cwd=cwd, stdin=subprocess.DEVNULL)
    return done.returncode, time.monotonic() - started


def target_dir(project):
    meta = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--no-deps"],
        cwd=project,
        capture_output=True,
        check=True,
        text=True,
    )
    return json.loads(meta.stdout)["target_directory"]


# No proxy from the environment: the server is on loopback.
HTTP = urllib.request.build_opener(urllib.request.ProxyHandler({}))


def fetch(url, body=None):
    """(status, content type, body bytes) of a GET, or a POST of `body` as
    JSON."""
    request = urllib.request.Request(url)
    if body is not None:
        request.data = json.dumps(body).encode()
        request.add_header("Content-Type", "application/json")
    try:
        with HTTP.open(request, timeout=30) as response:
            return response.status, response.headers.get("Content-Type", ""), response.read()
    except urllib.error.HTTPError as e:
        return e.code, e.headers.get("Content-Type", ""), e.read()


def serve(exe, page, cwd, env_extra, health=False):
    """Starts `exe` in `cwd`, checks what it answers against the bundle in
    `page` (when it serves one) and on /v1/notes (or /v1/health), and stops
    it with SIGTERM. Returns a problem or None."""
    env = {
        k: v
        for k, v in os.environ.items()
        if not k.startswith(("HYPERISH_", "APP_", "API_"))
    }
    env.update(env_extra)
    env["APP_ADDR"] = "127.0.0.1:0"
    env["HYPERISH_ORBIC_DATABASE_URL"] = "sqlite:" + os.path.join(cwd, "app.sqlite") + "?mode=rwc"
    server = subprocess.Popen(
        [exe],
        cwd=cwd,
        env=env,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
    )
    lines = queue.Queue()
    output = []

    def read():
        for line in server.stdout:
            output.append(line)
            lines.put(line)
        lines.put(None)

    threading.Thread(target=read, daemon=True).start()
    said = lambda: "".join(output).strip() or "(nothing)"
    try:
        addr = None
        deadline = time.monotonic() + STARTS
        while addr is None and time.monotonic() < deadline:
            try:
                line = lines.get(timeout=max(0.1, deadline - time.monotonic()))
            except queue.Empty:
                break
            if line is None:
                return f"{exe} exited {server.wait()} before listening: {said()}"
            found = re.search(r"http://(127\.0\.0\.1:\d+)/", line)
            addr = found and found.group(1)
        if addr is None:
            return f"{exe} did not say where it listens in {STARTS} s: {said()}"
        base = f"http://{addr}"
        if page:
            with open(os.path.join(page, "serge-bundle.json")) as f:
                manifest = json.load(f)
            status, kind, body = fetch(base + "/")
            build = f'<meta name="serge-build" content="{manifest["buildId"]}">'
            if status != 200 or not kind.startswith("text/html") or build not in body.decode():
                return f"GET / answered {status} {kind}: {body[:300]!r}"
            for asset in manifest["assets"]:
                status, kind, body = fetch(base + asset["url"])
                with open(os.path.join(page, asset["file"]), "rb") as f:
                    expected = f.read()
                if status != 200 or kind != asset["mediaType"] or body != expected:
                    return f"GET {asset['url']} answered {status} {kind}, {len(body)} bytes"
        if health:
            status, _, body = fetch(base + "/v1/health")
            if status != 200 or json.loads(body) != {"data": {"ok": True}}:
                return f"GET /v1/health answered {status}: {body[:300]!r}"
        else:
            # The table exists only if the compiled-in migrations ran.
            status, _, body = fetch(base + "/v1/notes")
            if status != 200 or json.loads(body) != {"data": []}:
                return f"GET /v1/notes answered {status}: {body[:300]!r}"
            status, _, body = fetch(base + "/v1/notes", {"body": "deployed"})
            if status not in (200, 201):
                return f"POST /v1/notes answered {status}: {body[:300]!r}"
            status, _, body = fetch(base + "/v1/notes")
            if status != 200 or [n["body"] for n in json.loads(body)["data"]] != ["deployed"]:
                return f"GET /v1/notes after the POST answered {status}: {body[:300]!r}"

        if os.name == "nt":
            # Windows has no SIGTERM; the server stops on Ctrl-C there.
            return None
        server.send_signal(signal.SIGTERM)
        try:
            code = server.wait(timeout=STOPS)
        except subprocess.TimeoutExpired:
            return f"{exe} still ran {STOPS} s after SIGTERM: {said()}"
        if code != 0:
            return f"{exe} exited {code} on SIGTERM, not 0: {said()}"
        return None
    finally:
        if server.poll() is None:
            server.kill()
            server.wait()


def deploy(target, folder, server, page):
    """The built server, run as built and copied away (see the top)."""
    exe = os.path.join(target, server + EXE)
    page = page and os.path.join(target, page)
    built = os.path.join(folder, "run-as-built")
    os.mkdir(built)
    problem = serve(exe, page, built, {})
    if problem:
        return f"as built: {problem}"
    elsewhere = os.path.join(folder, "deployed")
    copy = copy_away(exe, elsewhere)
    if not page:
        problem = serve(copy, None, elsewhere, {})
        return problem and f"copied: {problem}"
    shutil.copytree(page, os.path.join(elsewhere, "page"))
    problem = serve(copy, os.path.join(elsewhere, "page"), elsewhere, {"APP_SITE_DIR": "page"})
    if problem:
        return f"copied with APP_SITE_DIR: {problem}"
    return None


def from_inside(target, project, server, page):
    """The monorepo's server moves to the folder that holds hyve.toml when
    it starts, so a relative APP_SITE_DIR must be read from the folder it
    was started in before that: here apps/api, with the page copied
    beside it."""
    exe = os.path.join(target, server + EXE)
    inside = os.path.join(project, "apps", "api")
    copy = os.path.join(inside, "page-copy")
    shutil.copytree(os.path.join(target, page), copy)
    try:
        problem = serve(exe, copy, inside, {"APP_SITE_DIR": "page-copy"})
    finally:
        shutil.rmtree(copy, ignore_errors=True)
    return problem and f"started in apps/api with APP_SITE_DIR=page-copy: {problem}"


def copy_away(exe, elsewhere):
    """A copy of `exe` in `elsewhere`/bin."""
    os.makedirs(os.path.join(elsewhere, "bin"))
    copy = os.path.join(elsewhere, "bin", os.path.basename(exe))
    shutil.copy2(exe, copy)
    return copy


def tables(folder):
    """The tables of the SQLite file `serve` gave the server in `folder`."""
    import sqlite3

    db = sqlite3.connect(os.path.join(folder, "app.sqlite"))
    try:
        return {row[0] for row in db.execute("SELECT name FROM sqlite_master WHERE type = 'table'")}
    finally:
        db.close()


def build_added_api():
    """`added-api` (see the top)."""
    folder = tempfile.mkdtemp(prefix="hyve-build-added-api-")
    ws = os.path.join(folder, "ws")
    os.mkdir(ws)
    with open(os.path.join(ws, "Cargo.toml"), "w") as f:
        f.write('[workspace]\nresolver = "3"\nmembers = []\n')
    code, _ = run([HYVE, "add", "api", "pings", "--port", "13105"], ws)
    if code != 0:
        return f"`hyve add api pings` exited {code} in {ws}"
    if not os.path.isfile(os.path.join(ws, "migrations", ".gitkeep")):
        return f"`hyve add api pings` made no migrations/.gitkeep in {ws}"
    code, took = run([HYVE, "build"], ws)
    print(f"added-api: `hyve build` exited {code} after {took:.1f} s", flush=True)
    if code != 0:
        return f"`hyve build` exited {code} in {ws}"
    exe = os.path.join(target_dir(ws), "release", "pings" + EXE)
    if not os.path.isfile(exe):
        return f"`hyve build` in {ws} left no {exe}"
    built = os.path.join(folder, "run-as-built")
    os.mkdir(built)
    problem = serve(exe, None, built, {}, health=True)
    if problem:
        return f"added-api: the server with no migrations, as built: {problem} (in {folder})"
    with open(os.path.join(ws, "migrations", "0001_pings.sql"), "w") as f:
        f.write("CREATE TABLE pings (id INTEGER PRIMARY KEY);\n")
    code, took = run([HYVE, "build"], ws)
    print(f"added-api: `hyve build` with a migration exited {code} after {took:.1f} s", flush=True)
    if code != 0:
        return f"`hyve build` with a migration exited {code} in {ws}"
    elsewhere = os.path.join(folder, "deployed")
    problem = serve(copy_away(exe, elsewhere), None, elsewhere, {}, health=True)
    if problem:
        return f"added-api: the server with a migration, copied: {problem} (in {folder})"
    if "pings" not in tables(elsewhere):
        return f"added-api: the copied server did not create its table: {tables(elsewhere)} (in {folder})"
    print("added-api: the built server answered /v1/health, applied its migration, and stopped on SIGTERM", flush=True)
    shutil.rmtree(folder, ignore_errors=True)
    return None


def build(key):
    if key == "added-api":
        return build_added_api()
    name, options, ships, serves = PROJECTS[key]
    folder = tempfile.mkdtemp(prefix=f"hyve-build-{key}-")
    project = os.path.join(folder, name)
    code, _ = run([HYVE, "init", name] + options, folder)
    if code != 0:
        return f"`hyve init {name} {' '.join(options)}` exited {code}"
    code, took = run([HYVE, "build"], project)
    print(f"{key}: `hyve build` exited {code} after {took:.1f} s", flush=True)
    if code != 0:
        return f"`hyve build` exited {code} in {project}"
    target = target_dir(project)
    missing = []
    for path in ships:
        path = os.path.join(target, path + (EXE if path.startswith("release/") else ""))
        if not os.path.isfile(path):
            missing.append(path)
        elif path.endswith(".json"):
            # The bundle's manifest names its routes.
            with open(path) as f:
                if not json.load(f).get("routes"):
                    missing.append(f"{path} (no routes)")
    if missing:
        return f"`hyve build` in {project} left no " + ", ".join(missing)
    if serves:
        problem = deploy(target, folder, *serves)
        if not problem and key == "monorepo":
            problem = from_inside(target, project, *serves)
        if problem:
            return f"{key}: the server {problem} (in {folder})"
        what = "the page and /v1" if serves[1] else "/v1"
        print(f"{key}: the built server served {what}, and stopped on SIGTERM", flush=True)
    # Kept when something is wrong, to look at.
    shutil.rmtree(folder, ignore_errors=True)
    return None


def main():
    keys = sys.argv[2:] or list(PROJECTS)
    unknown = [k for k in keys if k not in PROJECTS]
    if unknown:
        sys.exit(f"unknown project {unknown}; known: {', '.join(PROJECTS)}")
    failures = [f for f in map(build, keys) if f]
    for failure in failures:
        print(f"FAIL: {failure}", file=sys.stderr)
    sys.exit(1 if failures else 0)


if __name__ == "__main__":
    main()
