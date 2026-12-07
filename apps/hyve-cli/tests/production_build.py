#!/usr/bin/env python3
"""`hyve build` on each kind of project `hyve init` makes, as a new user
types it (docs/01-dx-and-dsl.md §2: `hyve build` builds the orbic server
binary and the serge web bundle).

    python3 production_build.py <path to the hyve executable> [<project>...]

The projects are the keys of PROJECTS; all of them without any. Each is
created with `hyve init` in a new temporary folder and built with `hyve
build`, which must succeed and leave what ships: the page bundle when the UI
runs on the web, the server executable, and the app's executable when it
runs on the desktop. The framework tools must already be where `hyve` finds
them: `hyve dev` installs them, `hyve build` does not. With
CARGO_TARGET_DIR set the builds share it (the projects' names differ).
"""
import json, os, shutil, subprocess, sys, tempfile, time

HYVE = os.path.abspath(sys.argv[1])
EXE = ".exe" if os.name == "nt" else ""

# project: (name, `hyve init` options, files `hyve build` leaves in the
# target directory)
PROJECTS = {
    # What bare `hyve init` makes: a full-stack app for the web.
    "fullstack": ("notes", [], ["serge/notes/serge-bundle.json", "release/notes-server"]),
    "fullstack-desktop": (
        "desk-notes",
        ["--platforms", "web,desktop"],
        [
            "serge/desk-notes/serge-bundle.json",
            "release/desk-notes-server",
            "release/desk-notes",
        ],
    ),
    "serge-app": ("counter", ["--template", "serge-app"], ["serge/counter/serge-bundle.json"]),
    "orbic-service": ("api", ["--template", "orbic-service"], ["release/api"]),
}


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


def build(key):
    name, options, ships = PROJECTS[key]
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
