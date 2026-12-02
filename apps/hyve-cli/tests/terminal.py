#!/usr/bin/env python3
"""Drives `hyve init` in a pseudo-terminal, as a person at a keyboard does.

    python3 terminal.py <path to the hyve executable>

The Rust tests run the command without a terminal, where it asks nothing.
This checks the other half (docs/01-dx-and-dsl.md §2, "`init`이 묻는다" and
"터미널 출력"): the questions appear, keys answer them, only what was chosen
is written, Esc writes nothing, and colour follows NO_COLOR.
"""
import fcntl, os, pty, re, select, shutil, signal, struct, sys, tempfile, termios, time

HYVE = os.path.abspath(sys.argv[1])
DOWN, ESC = "\x1b[B", "\x1b"


def run(cwd, args, steps, env=None, timeout=30):
    """Runs hyve in a terminal; `steps` are (text to wait for, keys to type)."""
    pid, fd = pty.fork()
    if pid == 0:
        os.chdir(cwd)
        os.environ["TERM"] = "xterm-256color"
        os.environ.pop("NO_COLOR", None)
        os.environ.update(env or {})
        os.execv(HYVE, [HYVE] + args)
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 30, 100, 0, 0))
    raw, seen, steps, deadline = b"", 0, list(steps), time.time() + timeout

    def pump(seconds):
        nonlocal raw
        until = time.time() + seconds
        while time.time() < until:
            ready, _, _ = select.select([fd], [], [], max(0.0, until - time.time()))
            if ready:
                try:
                    chunk = os.read(fd, 65536)
                except OSError:
                    return False
                if not chunk:
                    return False
                raw += chunk
        return True

    alive = True
    while alive:
        if time.time() > deadline:
            os.kill(pid, signal.SIGKILL)
            os.waitpid(pid, 0)
            raise SystemExit(f"timed out; waiting for {steps[:1]}; drew:\n{screen(raw)}")
        alive = pump(0.05)
        text = raw.decode("utf-8", "replace")
        if steps and steps[0][0] in text[seen:]:
            seen = text.index(steps[0][0], seen) + len(steps[0][0])
            pump(0.2)
            # One key at a time; an escape sequence is one key.
            for key in re.findall(r"\x1b\[.|.", steps[0][1], flags=re.S):
                os.write(fd, key.encode())
                pump(0.1)
            steps.pop(0)
    _, status = os.waitpid(pid, 0)
    assert not steps, f"never saw {steps[0][0]!r}:\n{screen(raw)}"
    return os.waitstatus_to_exitcode(status), raw.decode("utf-8", "replace")


def screen(raw):
    """What is on the screen at the end: replays cursor moves and erasures."""
    if isinstance(raw, bytes):
        raw = raw.decode("utf-8", "replace")
    rows, r, c = [[]], 0, 0
    for m in re.finditer(r"\x1b\[([0-9;?]*)([A-Za-z])|\r|\n|[^\x1b\r\n]", raw):
        token = m.group(0)
        while len(rows) <= r:
            rows.append([])
        if m.group(2):
            n = int(m.group(1)) if m.group(1).isdigit() else 1
            if m.group(2) == "A":
                r = max(0, r - n)
            elif m.group(2) == "B":
                r += n
            elif m.group(2) == "K":
                rows[r] = [] if m.group(1) == "2" else rows[r][:c]
        elif token == "\r":
            c = 0
        elif token == "\n":
            r += 1
        else:
            rows[r] += [" "] * (c - len(rows[r]))
            rows[r][c:c + 1] = [token]
            c += 1
    return "\n".join("".join(row).rstrip() for row in rows).strip("\n")


def files(root):
    return sorted(
        os.path.relpath(os.path.join(d, f), root) for d, _, fs in os.walk(root) for f in fs
    )


work = tempfile.mkdtemp(prefix="hyve-terminal-")
try:
    # 1. Three questions, answered with the keyboard: a typed name, the
    #    second kind (down, enter), and Desktop turned on beside Web.
    code, raw = run(work, ["init"], [
        ("Project name", "counter\r"),
        ("What are you building?", DOWN + "\r"),
        ("Where does the UI run?", DOWN + " \r"),
    ])
    shown = screen(raw)
    assert code == 0, shown
    for line in [
        "Project name · counter",
        "What are you building? · UI app",
        "Where does the UI run? · Web, Desktop",
        "Created counter · UI app for web, desktop",
        "cd counter",
    ]:
        assert line in shown, f"{line!r} not in:\n{shown}"
    assert any(line.strip().startswith("hyve dev ") for line in shown.splitlines()), shown
    # The open questions were redrawn into their one-line answers.
    assert "move" not in shown and "❯" not in shown, shown
    assert "\x1b[" in raw, "colour on a terminal"
    made = files(os.path.join(work, "counter"))
    assert "src/main.rs" in made and "Cargo.toml" in made, made
    assert not any(f.startswith("ios/") or f.startswith("migrations/") for f in made), made
    manifest = open(os.path.join(work, "counter", "Cargo.toml")).read()
    assert "web = true" in manifest and "desktop = true" in manifest, manifest
    assert "metadata.ios" not in manifest and "metadata.android" not in manifest, manifest

    # 2. Enter three times is the default: a full-stack app for the web,
    #    named my-app, and nothing of a platform nobody chose.
    code, raw = run(work, ["init"], [
        ("Project name", "\r"),
        ("What are you building?", "\r"),
        ("Where does the UI run?", "\r"),
    ])
    shown = screen(raw)
    assert code == 0 and "Created my-app · full-stack app for web" in shown, shown
    assert "the defaults" not in shown, "the answers were given, not defaulted"
    made = files(os.path.join(work, "my-app"))
    assert "src/bin/server.rs" in made and "src/main.rs" not in made, made
    assert not any(f.startswith("ios/") for f in made), made

    # 3. A name that is taken or cannot name a package is asked again.
    code, raw = run(work, ["init"], [
        ("Project name", "my-app\r"),
        ("already here", "1bad\r"),
        ("cannot be a package name", "third\r"),
        ("What are you building?", "3"),
        ("API server", "\r"),
    ])
    shown = screen(raw)
    assert code == 0 and "Created third · API server" in shown, shown
    assert "Where does the UI run?" not in shown, "a server has no UI to ask about"
    assert not os.path.exists(os.path.join(work, "1bad"))

    # 4. Esc writes nothing; so does unchoosing every platform until one is on.
    before = sorted(os.listdir(work))
    code, raw = run(work, ["init", "gone"], [("What are you building?", ESC)])
    assert code == 1 and "nothing was written" in screen(raw), screen(raw)
    assert sorted(os.listdir(work)) == before
    code, raw = run(work, ["init", "phone", "--template", "serge-app"], [
        ("Where does the UI run?", " \r"),
        ("choose at least one", DOWN + DOWN + " \r"),
    ])
    shown = screen(raw)
    assert code == 0 and "Created phone · UI app for ios" in shown, shown
    assert "hyve build --format ios-sim" in shown, shown
    assert "ios/build-rust.sh" in files(os.path.join(work, "phone"))

    # 5. Options answer the questions they cover, and only the rest is asked.
    code, raw = run(work, ["init", "given", "--template", "fullstack", "--platforms", "web"], [])
    shown = screen(raw)
    assert code == 0 and "?" not in shown.split("Created")[0], shown
    code, raw = run(work, ["init", "quick", "--yes"], [])
    assert code == 0 and "the defaults" in screen(raw), screen(raw)

    # 6. NO_COLOR: the same words, no colour.
    code, raw = run(work, ["init", "plain", "--yes"], [], env={"NO_COLOR": "1"})
    assert code == 0 and "\x1b[" not in raw, repr(raw)
    assert "Created plain" in raw, raw

    # 7. Bare `hyve` and an error, in a terminal.
    code, raw = run(work, [], [])
    assert code == 0 and "Commands:" in raw and "hyve init" in raw, raw
    code, raw = run(work, ["inot"], [])
    assert code == 2 and "error:" in raw and "did you mean `hyve init`?" in raw, raw
    print("terminal: ok")
finally:
    shutil.rmtree(work, ignore_errors=True)
