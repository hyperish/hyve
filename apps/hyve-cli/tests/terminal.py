#!/usr/bin/env python3
"""Drives `hyve new`, `hyve init`, `hyve add` and `hyve remove` in a
pseudo-terminal, as a person at a keyboard does.

    python3 terminal.py <path to the hyve executable>

The Rust tests run the command without a terminal, where it asks nothing.
This checks the other half (docs/01-dx-and-dsl.md §2, "`init`이 묻는다" and
"터미널 출력"): the questions appear, keys answer them, answered questions
fold to one line, only what was chosen is written, Esc and Ctrl-C write
nothing and give the terminal back as it was, narrow windows keep no
leftovers, and colour and glyphs follow NO_COLOR and TERM.

"Start hyve dev now?" is always answered `n` here: the templates' ports
(3000, 8080) are not this test's to take.
"""
import fcntl, os, platform, re, select, shutil, struct, subprocess, sys, tempfile, termios, time

HYVE = os.path.abspath(sys.argv[1])
DOWN, LEFT, ESC, CTRL_C, CTRL_E, BACKSPACE = "\x1b[B", "\x1b[D", "\x1b", "\x03", "\x05", "\x7f"
SGR = re.compile(r"\x1b\[[0-9;]*m")


def run(cwd, args, steps, env=None, timeout=30, cols=100, rows=30):
    """Runs hyve in a terminal; `steps` are (text to wait for, keys to type).
    The keys may be a function: it is called when the text is seen (to act
    while the question is open) and gives the keys.

    Returns the exit code, everything written, and the terminal's modes
    after the run (the test holds the terminal open, so they can be read).
    """
    master, slave = os.openpty()
    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
    before = termios.tcgetattr(slave)
    full_env = dict(os.environ)
    full_env["TERM"] = "xterm-256color"
    full_env.pop("NO_COLOR", None)
    full_env.update(env or {})
    proc = subprocess.Popen(
        [HYVE] + args, cwd=cwd, stdin=slave, stdout=slave, stderr=slave,
        env=full_env, start_new_session=True,
    )
    raw, seen, steps, deadline = b"", 0, list(steps), time.time() + timeout

    def pump(seconds):
        nonlocal raw
        until = time.time() + seconds
        while time.time() < until:
            ready, _, _ = select.select([master], [], [], max(0.0, until - time.time()))
            if ready:
                try:
                    raw += os.read(master, 65536)
                except OSError:
                    return

    while proc.poll() is None:
        if time.time() > deadline:
            proc.kill()
            proc.wait()
            raise SystemExit(f"timed out; waiting for {steps[:1]}; drew:\n{screen(raw, cols)}")
        pump(0.05)
        text = raw.decode("utf-8", "replace")
        if steps and steps[0][0] in text[seen:]:
            seen = text.index(steps[0][0], seen) + len(steps[0][0])
            pump(0.2)
            keys = steps[0][1]() if callable(steps[0][1]) else steps[0][1]
            # One key at a time; an escape sequence is one key.
            for key in re.findall(r"\x1b\[.|.", keys, flags=re.S):
                os.write(master, key.encode())
                pump(0.1)
            steps.pop(0)
    pump(0.2)
    after = termios.tcgetattr(slave)
    os.close(slave)
    os.close(master)
    assert not steps, f"never saw {steps[0][0]!r}:\n{screen(raw, cols)}"
    assert before[3] & termios.ICANON, "the test terminal starts in line mode"
    return proc.returncode, raw.decode("utf-8", "replace"), after


def screen(raw, cols=100):
    """What is on the screen at the end: replays cursor moves, erasures and
    line wraps at `cols`."""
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
            if c >= cols:
                r, c = r + 1, 0
                while len(rows) <= r:
                    rows.append([])
            rows[r] += [" "] * (c - len(rows[r]))
            rows[r][c:c + 1] = [token]
            c += 1
    return "\n".join("".join(row).rstrip() for row in rows).strip("\n")


def files(root):
    return sorted(
        os.path.relpath(os.path.join(d, f), root) for d, _, fs in os.walk(root) for f in fs
    )


def tty_restored(modes):
    lflag = modes[3]
    return bool(lflag & termios.ICANON and lflag & termios.ECHO and lflag & termios.ISIG)


def cursor_shown_last(raw):
    return raw.rfind("\x1b[?25h") > raw.rfind("\x1b[?25l")


work = tempfile.mkdtemp(prefix="hyve-terminal-")
try:
    # 1. Four questions, answered with the keyboard: a typed name, the
    #    second kind (down, enter), Desktop turned on beside Web, and no to
    #    starting now.
    code, raw, _ = run(work, ["new"], [
        ("Project name", "counter\r"),
        ("What are you building?", DOWN + "\r"),
        ("Where does the UI run?", DOWN + " \r"),
        ("Start hyve dev now?", "n"),
    ])
    shown = screen(raw)
    assert code == 0, shown
    for line in [
        "Project name · counter",
        "What are you building? · UI app",
        "Where does the UI run? · Web, Desktop",
        "Start hyve dev now? · No",
        "Created counter · UI app for web, desktop",
        "cd counter",
    ]:
        assert line in shown, f"{line!r} not in:\n{shown}"
    assert any(line.strip().startswith("hyve dev ") for line in shown.splitlines()), shown
    # The open questions were redrawn into their one-line answers.
    assert "move" not in shown and "❯" not in shown and "○" not in shown, shown
    assert "\x1b[" in raw, "colour on a terminal"
    made = files(os.path.join(work, "counter"))
    assert "src/main.rs" in made and "Cargo.toml" in made, made
    assert not any(f.startswith("ios/") or f.startswith("migrations/") for f in made), made
    manifest = open(os.path.join(work, "counter", "Cargo.toml")).read()
    assert "web = true" in manifest and "desktop = true" in manifest, manifest
    assert "metadata.ios" not in manifest and "metadata.android" not in manifest, manifest
    assert 'hyve = { version = "=0.1.4"' in manifest, manifest

    # 2. Enter three times and `n` is the default: a full-stack app for the
    #    web, named my-app, and nothing of a platform nobody chose.
    code, raw, _ = run(work, ["new"], [
        ("Project name", "\r"),
        ("What are you building?", "\r"),
        ("Where does the UI run?", "\r"),
        ("Start hyve dev now?", "n"),
    ])
    shown = screen(raw)
    assert code == 0 and "Created my-app · full-stack app for web" in shown, shown
    assert "the defaults" not in shown, "the answers were given, not defaulted"
    made = files(os.path.join(work, "my-app"))
    assert "src/bin/server.rs" in made and "src/main.rs" not in made, made
    assert not any(f.startswith("ios/") for f in made), made

    # 3. A name that is taken or cannot name a project is asked again, with
    #    the typed text left to edit.
    code, raw, _ = run(work, ["new"], [
        ("Project name", "my-app\r"),
        ("already here", BACKSPACE * 6 + "1bad\r"),
        ("cannot name the project", BACKSPACE * 4 + "third\r"),
        ("What are you building?", DOWN + DOWN + "\r"),
        ("Start hyve dev now?", "n"),
    ])
    shown = screen(raw)
    assert code == 0 and "Created third · API server" in shown, shown
    assert "Project name · third" in shown and "cannot name" not in shown, shown
    assert "Where does the UI run?" not in shown, "a server has no UI to ask about"
    assert not os.path.exists(os.path.join(work, "1bad"))

    # 4. Esc writes nothing; so does unchoosing every platform until one is on.
    before = sorted(os.listdir(work))
    code, raw, _ = run(work, ["init", "gone"], [("What are you building?", ESC)])
    assert code == 1 and "nothing was written" in screen(raw), screen(raw)
    assert "error:" not in raw, "the question already said why"
    assert sorted(os.listdir(work)) == before
    code, raw, _ = run(work, ["init", "phone", "--template", "serge-app"], [
        ("Where does the UI run?", " \r"),
        ("choose at least one", DOWN + DOWN + " \r"),
    ])
    shown = screen(raw)
    assert code == 0 and "Created phone · UI app for ios" in shown, shown
    assert "hyve build --format ios-sim" in shown, shown
    assert "Start hyve dev now?" not in shown, "a phone app has nothing to start here"
    script = os.path.join(work, "phone", "ios", "build-rust.sh")
    assert os.access(script, os.X_OK), oct(os.stat(script).st_mode)

    # 5. Options answer the questions they cover, and only the rest is asked.
    code, raw, _ = run(work, ["init", "given", "--template", "fullstack", "--platforms", "web"], [])
    shown = screen(raw)
    assert code == 0 and "?" not in shown.split("Created")[0], shown
    code, raw, _ = run(work, ["init", "quick", "--yes"], [])
    assert code == 0 and "the defaults" in screen(raw), screen(raw)

    # 6. NO_COLOR: the same words, no colour.
    code, raw, _ = run(work, ["init", "plain", "--yes"], [], env={"NO_COLOR": "1"})
    assert code == 0 and "\x1b[" not in raw, repr(raw)
    assert "Created plain" in raw, raw

    # 7. Bare `hyve` and an error, in a terminal.
    code, raw, _ = run(work, [], [])
    assert code == 0 and "Commands:" in raw and "hyve new" in raw, raw
    code, raw, _ = run(work, ["inot"], [])
    assert code == 2 and "error:" in raw and "did you mean `hyve init`?" in raw, raw

    # 8. A monorepo, by keys: the tree, the members list, one profile, the
    #    pinned library and the ports; Cargo reads it as written.
    code, raw, _ = run(work, ["new"], [
        ("Project name", "mono\r"),
        ("What are you building?", DOWN * 3 + "\r"),
        ("Where does the UI run?", "\r"),
        ("Start hyve dev now?", "n"),
    ])
    shown = screen(raw)
    assert code == 0, shown
    for line in [
        "What are you building? · Monorepo",
        "Created mono · monorepo: web, api, shared",
        "apps/web",
        "http://127.0.0.1:8080/",
        "apps/api",
        "http://127.0.0.1:3000/v1",
        "crates/shared",
        "hyve add",
    ]:
        assert line in shown, f"{line!r} not in:\n{shown}"
    mono = os.path.join(work, "mono")
    assert files(mono) == sorted([
        ".gitignore", "Cargo.toml", "README.md", "hyve.toml", "migrations/0001_notes.sql",
        "apps/api/Cargo.toml", "apps/api/build.rs", "apps/api/src/main.rs", "apps/api/tests/notes.rs",
        "apps/web/Cargo.toml", "apps/web/src/lib.rs", "apps/web/src/notes.rs",
        "crates/shared/Cargo.toml", "crates/shared/src/lib.rs",
    ]), files(mono)
    root = open(os.path.join(mono, "Cargo.toml")).read()
    assert 'members = [\n    "apps/api",\n    "apps/web",\n    "crates/shared",\n]' in root, root
    assert root.count("[profile") == 1, root
    assert 'hyve = { version = "=0.1.4"' in root, root
    assert "dev-port = 8080" in open(os.path.join(mono, "apps/web/Cargo.toml")).read()
    assert "server-port = 3000" in open(os.path.join(mono, "apps/api/Cargo.toml")).read()
    meta = subprocess.run(
        ["cargo", "metadata", "--no-deps", "--offline", "--format-version", "1"],
        cwd=mono, capture_output=True, text=True,
    )
    assert meta.returncode == 0, meta.stderr

    # 9. Ctrl-C at any question writes nothing, shows the cursor again and
    #    gives the terminal back in line mode with echo and signals.
    answers = [("Project name", "c9\r"), ("What are you building?", "\r"),
               ("Where does the UI run?", "\r"), ("Start hyve dev now?", "")]
    for at in range(4):
        steps = answers[:at] + [(answers[at][0], CTRL_C)]
        before = sorted(os.listdir(work))
        code, raw, modes = run(work, ["new"], steps)
        shown = screen(raw)
        assert code == 1, (at, shown)
        assert "Cancelled; nothing was written" in shown, (at, shown)
        assert sorted(os.listdir(work)) == before, at
        assert cursor_shown_last(raw), (at, repr(raw[-80:]))
        assert tty_restored(modes), (at, modes)

    # 10. Esc at the name cancels too.
    code, raw, modes = run(work, ["new"], [("Project name", ESC)])
    assert code == 1 and "nothing was written" in screen(raw), screen(raw)
    assert tty_restored(modes) and cursor_shown_last(raw)

    # 11. The name is edited in place: arrows, then Ctrl-E (End).
    code, raw, _ = run(work, ["new"], [
        ("Project name", "ntes" + LEFT * 3 + "o" + CTRL_E + "\r"),
        ("What are you building?", ESC),
    ])
    assert code == 1 and "Project name · notes" in screen(raw), screen(raw)

    # 12. A narrow window: rows and messages are cut to fit, so redrawing
    #     leaves nothing behind.
    code, raw, _ = run(work, ["new"], [
        ("Project name", "1bad\r"),
        ("cannot name", BACKSPACE * 4 + "narrow\r"),
        ("What are you building?", DOWN * 3 + "\r"),
        ("Where does the UI run?", DOWN + " \r"),
        ("Start hyve dev now?", "n"),
    ], cols=40)
    shown = screen(raw, 40)
    assert code == 0, shown
    for line in ["Project name · narrow", "What are you building? · Monorepo",
                 "Where does the UI run? · Web, Desktop", "Start hyve dev now? · No"]:
        assert line in shown, f"{line!r} not in:\n{shown}"
    for gone in ["cannot name", "enter choose", "space toggle", "○", "◻", "my-app"]:
        assert gone not in shown, f"{gone!r} left on:\n{shown}"

    #     At 80 columns (a default window) nothing a person must read is cut:
    #     every kind's hint is whole, and why a name is refused wraps.
    code, raw, _ = run(work, ["new"], [
        ("Project name", "1bad\r"),
        ("cannot name", BACKSPACE * 4 + "eighty\r"),
        ("What are you building?", ESC),
    ], cols=80)
    flat = re.sub(r"\s+", " ", SGR.sub("", raw))
    assert code == 1, screen(raw, 80)
    assert "starting with a letter" in flat, flat
    assert "grows with hyve add" in flat and "…" not in flat, flat

    # 13. NO_COLOR while asking: no colour codes at all. The cursor is `_`
    #     at the end of the name and `|` inside it, so moving it is seen.
    code, raw, _ = run(work, ["new"], [
        ("Project name", "ntes"),
        ("ntes_", LEFT * 3),
        ("n|tes", "o"),
        ("no|tes", CTRL_E),
        ("notes_", "\r"),
        ("What are you building?", ESC),
    ], env={"NO_COLOR": "1"})
    assert code == 1 and "Project name · notes" in screen(raw), screen(raw)
    for moved in ["nte|s", "nt|es", "n|tes"]:
        assert moved in raw, f"{moved!r} never drawn: {raw!r}"
    assert not SGR.search(raw), repr(SGR.search(raw))
    assert "│  _" in raw, repr(raw[:400])

    # 14. A terminal that draws only ASCII (the Linux console) gets only
    #     ASCII, from the header to the result.
    code, raw, _ = run(work, ["new"], [
        ("Project name", "asc\r"),
        ("What are you building?", DOWN * 3 + "\r"),
        ("Where does the UI run?", "\r"),
        ("Start hyve dev now?", "n"),
    ], env={"TERM": "linux"})
    shown = screen(raw)
    assert code == 0 and "Project name - asc" in shown, shown
    beyond = sorted({ch for ch in raw if ord(ch) > 0x7F})
    assert not beyond, (beyond, shown)

    # 15. Inside another Cargo workspace it asks what the project should be;
    #     Cancel writes nothing, a separate project gets its own [workspace].
    ws = os.path.join(work, "ws")
    os.makedirs(ws)
    with open(os.path.join(ws, "Cargo.toml"), "w") as f:
        f.write("[workspace]\nmembers = []\n")
    code, raw, _ = run(ws, ["init", "tools"], [("What should it be?", DOWN * 4 + "\r")])
    shown = screen(raw)
    assert code == 1 and "would be inside the Cargo workspace ws" in shown, shown
    assert "nothing was written" in shown, shown
    assert os.listdir(ws) == ["Cargo.toml"]
    #     The options say what kind it is: only a member of that kind is
    #     offered, so Enter never makes another (a UI app for a server).
    code, raw, _ = run(ws, ["init", "billing", "--template", "orbic-service"], [
        ("What should it be?", ESC),
    ])
    assert code == 1 and "An API server in ws" in raw, screen(raw)
    assert "A UI app in" not in raw and "A library in" not in raw, screen(raw)
    code, raw, _ = run(ws, ["init", "tools", "--template", "serge-app", "--platforms", "web"], [
        ("What should it be?", DOWN + "\r"),
        ("Start hyve dev now?", "n"),
    ])
    shown = screen(raw)
    assert code == 0 and "What should it be? · A separate project" in shown, shown
    assert "An API server in" not in raw and "so Cargo keeps them apart" in raw, shown
    manifest = open(os.path.join(ws, "tools", "Cargo.toml")).read()
    assert manifest.rstrip().endswith("[workspace]"), manifest
    assert open(os.path.join(ws, "Cargo.toml")).read() == "[workspace]\nmembers = []\n"
    #     A pattern in members (`crates/*`) would take a separate project
    #     in, and Cargo would fail there on every command: the question
    #     says so, and the folder goes in the workspace's exclude.
    globbed = os.path.join(work, "globbed")
    os.makedirs(globbed)
    with open(os.path.join(globbed, "Cargo.toml"), "w") as f:
        f.write('[workspace]\nresolver = "3"\nmembers = ["crates/*"]\n')
    code, raw, _ = run(globbed, ["init", "crates/t", "--template", "serge-app", "--platforms",
                                 "web", "--no-dev"], [("What should it be?", DOWN + "\r")])
    shown = screen(raw)
    assert code == 0 and "crates/t goes in globbed's exclude" in raw, shown
    assert "Cargo.toml: crates/t added to [workspace] exclude" in shown, shown
    assert '"crates/t"' in open(os.path.join(globbed, "Cargo.toml")).read()
    for folder in [globbed, os.path.join(globbed, "crates", "t")]:
        meta = subprocess.run(
            ["cargo", "metadata", "--no-deps", "--offline", "--format-version", "1"],
            cwd=folder, capture_output=True, text=True,
        )
        assert meta.returncode == 0, (folder, meta.stderr)
    #     With the name still to be asked, the hint names the folder by
    #     `<name>`, and the name typed after it is the one left out.
    code, raw, _ = run(os.path.join(globbed, "crates"), [
        "new", "--template", "serge-app", "--platforms", "web", "--no-dev",
    ], [("What should it be?", DOWN + "\r"), ("Project name", "later\r")])
    shown = screen(raw)
    assert code == 0 and "crates/<name> goes in globbed's exclude" in raw, shown
    assert "crates/my-app" not in raw, shown
    assert "Cargo.toml: crates/later added to [workspace] exclude" in shown, shown
    for folder in [globbed, os.path.join(globbed, "crates", "later")]:
        meta = subprocess.run(
            ["cargo", "metadata", "--no-deps", "--offline", "--format-version", "1"],
            cwd=folder, capture_output=True, text=True,
        )
        assert meta.returncode == 0, (folder, meta.stderr)

    # 16. `hyve init .` and the name `.`: this folder, no `cd`, and what was
    #     already there stays.
    here = os.path.join(work, "here")
    os.makedirs(here)
    with open(os.path.join(here, "notes.txt"), "w") as f:
        f.write("mine\n")
    code, raw, _ = run(here, ["init", "."], [
        ("What are you building?", DOWN + "\r"),
        ("Where does the UI run?", "\r"),
        ("Start hyve dev now?", "n"),
    ])
    shown = screen(raw)
    assert code == 0 and "Created here · UI app for web" in shown, shown
    assert "in this folder" in shown and "kept 1 file that was here" in shown, shown
    assert not any(line.strip().startswith("cd ") for line in shown.splitlines()), shown
    assert open(os.path.join(here, "notes.txt")).read() == "mine\n"
    named = os.path.join(work, "named")
    os.makedirs(named)
    code, raw, _ = run(named, ["new"], [
        ("Project name", ".\r"),
        ("What are you building?", ESC),
    ])
    assert code == 1 and "Project name · named" in screen(raw), screen(raw)
    assert os.listdir(named) == []
    #     Bare `hyve init` is this folder: no name to ask, as `cargo init`.
    bare_init = os.path.join(work, "bare-init")
    os.makedirs(bare_init)
    code, raw, _ = run(bare_init, ["init"], [
        ("What are you building?", DOWN + "\r"),
        ("Where does the UI run?", "\r"),
        ("Start hyve dev now?", "n"),
    ])
    shown = screen(raw)
    assert code == 0 and "Created bare-init · UI app for web" in shown, shown
    assert "Project name" not in shown and "in this folder" in shown, shown
    assert os.path.isfile(os.path.join(bare_init, "Cargo.toml"))
    #     A path typed at the name question is refused there.
    code, raw, _ = run(work, ["new"], [
        ("Project name", "a/b\r"),
        ("takes a path", ESC),
    ])
    assert code == 1, screen(raw)
    assert "a name, not a path (`hyve new <path>` takes a path)" in SGR.sub("", raw), repr(raw)
    assert not os.path.exists(os.path.join(work, "a")), screen(raw)
    #     `hyve new --yes` with no name cannot ask it: nothing is written.
    yes_new = os.path.join(work, "yes-new")
    os.makedirs(yes_new)
    code, raw, _ = run(yes_new, ["new", "--yes"], [])
    assert code == 2 and "needs the name of the folder to make" in raw, screen(raw)
    assert os.listdir(yes_new) == []
    #     Bare `hyve init` where a project's files are: `hyve new` is offered
    #     before anything is asked.
    has_readme = os.path.join(work, "has-readme")
    os.makedirs(has_readme)
    with open(os.path.join(has_readme, "README.md"), "w") as f:
        f.write("mine\n")
    code, raw, _ = run(has_readme, ["init"], [])
    shown = screen(raw)
    assert code == 1 and "`hyve new <name>` makes a new folder" in shown, shown
    assert "What are you building?" not in shown, shown
    # 17. `hyve add` and `hyve remove` in a monorepo: the questions, the
    #     result on the rail, the members list kept in order, a name asked
    #     again, and a confirmation typed before deleting what git does not
    #     have. The ports they take (8081, 8082, 3001) are not the
    #     templates' own.
    code, raw, _ = run(work, ["init", "m17", "--template", "monorepo", "--platforms", "web"], [])
    assert code == 0, screen(raw)
    m17 = os.path.join(work, "m17")
    root = os.path.join(m17, "Cargo.toml")
    #     Bare `hyve init` at its root: no `--force` over the workspace's
    #     manifest; `hyve add` and `hyve new` instead.
    before = open(root).read()
    code, raw, _ = run(m17, ["init"], [])
    shown = screen(raw)
    assert code == 1 and "`hyve add` adds an app to it" in shown, shown
    assert "--force" not in shown and open(root).read() == before, shown
    code, raw, modes = run(m17, ["add"], [
        ("What are you adding?", "\r"),
        ("App name", "\r"),
        ("Where does the UI run?", "\r"),
    ])
    shown = screen(raw)
    assert code == 0, shown
    for line in [
        "add · m17 (3 members)",
        "What are you adding? · UI app",
        "App name · admin",
        "Where does the UI run? · Web",
        "Added admin · UI app for web",
        '+ "apps/admin"',
        "http://127.0.0.1:",
        "press r there",
    ]:
        assert line in shown, f"{line!r} not in:\n{shown}"
    assert "enter choose" not in shown and "○" not in shown, shown
    assert tty_restored(modes) and cursor_shown_last(raw)
    assert 'members = [\n    "apps/admin",\n    "apps/api",\n' in open(root).read()
    #     `hyve init` inside it: an app in it, under one header.
    code, raw, _ = run(m17, ["init", "tools"], [
        ("What should it be?", "\r"),
        ("Where does the UI run?", "\r"),
    ])
    shown = screen(raw)
    assert code == 0 and "Added tools · UI app for web" in shown, shown
    assert shown.count("┌") == 1, shown
    assert '"apps/tools",' in open(root).read()
    #     A library, chosen with the keys.
    code, raw, _ = run(m17, ["add"], [
        ("What are you adding?", DOWN * 2 + "\r"),
        ("Library name", "kit\r"),
    ])
    shown = screen(raw)
    assert code == 0 and "kit.workspace = true" in shown, shown
    assert 'kit = { path = "crates/kit" }' in open(root).read()
    #     A taken name is asked again, with the typed text left to edit.
    code, raw, _ = run(m17, ["add", "api"], [
        ("Server name", "web\r"),
        ("a package here already", BACKSPACE * 3 + "billing\r"),
    ])
    shown = screen(raw)
    assert code == 0 and "Server name · billing" in shown and "BILLING_ADDR" in shown, shown
    assert "a package here already" not in shown, shown
    #     Esc and Ctrl-C write nothing.
    before = open(root).read()
    for key in [ESC, CTRL_C]:
        code, raw, modes = run(m17, ["add"], [("What are you adding?", key)])
        assert code == 1 and "nothing was written" in screen(raw), screen(raw)
        assert tty_restored(modes) and cursor_shown_last(raw)
    assert open(root).read() == before
    #     Removing: chosen from the list; not in git, so the name is typed.
    code, raw, modes = run(m17, ["remove"], [
        ("What are you removing?", "\r"),
        ("Type admin", "admn\r"),
        ("type admin to go on", BACKSPACE * 4 + "admin\r"),
    ])
    shown = screen(raw)
    assert code == 0, shown
    for line in [
        "What are you removing? · admin",
        "apps/admin is not in git",
        "Type admin to delete it anyway · admin",
        "Removed admin",
        '− "apps/admin"',
    ]:
        assert line in shown, f"{line!r} not in:\n{shown}"
    #     Esc is named one way while the field is empty, while typing and
    #     after a wrong answer.
    flat = SGR.sub("", raw)
    for keys in ["type admin · esc cancels", "type admin · enter · esc cancels",
                 "type admin to go on, or press esc to cancel"]:
        assert keys in flat, f"{keys!r} never drawn: {flat!r}"
    assert "keeps it" not in flat and "keep it" not in flat, flat
    assert not os.path.exists(os.path.join(m17, "apps", "admin"))
    assert '"apps/admin"' not in open(root).read()
    #     Ctrl-C at the typed name removes nothing.
    code, raw, modes = run(m17, ["remove", "kit"], [("Type kit", CTRL_C)])
    assert code == 1 and "Cancelled; nothing was removed" in screen(raw), screen(raw)
    assert os.path.isdir(os.path.join(m17, "crates", "kit"))
    assert tty_restored(modes) and cursor_shown_last(raw)
    #     What others depend on stays. The rail closes as an error, with
    #     the failed glyph and the words, not as a warning (`▲`), which
    #     lets a command go on.
    code, raw, _ = run(m17, ["remove", "shared"], [])
    shown = screen(raw)
    assert code == 1 and "shared is used by api and web" in shown, shown
    assert "hyve remove api web shared" in shown, shown
    assert "✗  error: shared is used by" in shown and "└  help: remove those lines" in shown, shown
    assert "▲" not in shown, shown
    #     Its lines break at spaces only: a path stays whole.
    assert "apps/api/Cargo.toml" in shown and "apps/web/Cargo.toml)" in shown, shown
    code, raw, _ = run(m17, ["remove", "shared"], [], env={"NO_COLOR": "1"})
    assert code == 1 and "error: shared is used by" in raw and "help: remove" in raw, raw
    #     Committed work gets a yes or no, No by default.
    git = ["git", "-c", "user.name=hyve", "-c", "user.email=hyve@example.com",
           "-c", "commit.gpgsign=false"]
    genv = dict(os.environ, GIT_CONFIG_GLOBAL="/dev/null", GIT_CONFIG_NOSYSTEM="1")
    for args in (["init", "-q"], ["add", "-A"], ["commit", "-q", "-m", "m17"]):
        subprocess.run(git + args, cwd=m17, env=genv, check=True, capture_output=True)
    code, raw, _ = run(m17, ["remove", "tools"], [("Remove tools?", "\r")])
    shown = screen(raw)
    assert code == 1 and "Remove tools? · No" in shown and "Nothing was removed" in shown, shown
    assert os.path.isdir(os.path.join(m17, "apps", "tools"))
    #     What a yes deletes is read in full in a default window and a
    #     narrow one: under the question where its row has no room, and gone
    #     with the answer.
    for cols in (80, 40):
        code, raw, _ = run(m17, ["remove", "tools"], [("Remove tools?", "n")], cols=cols)
        asked = raw[:raw.index("\n", raw.index("y / n"))]
        frame = asked[asked.rindex("\n", 0, asked.index("Remove tools?")) + 1:]
        rows = screen(frame, cols).splitlines()
        said = re.sub(r"\s+", " ", " ".join(row.lstrip("│◆ ") for row in rows[:-2]))
        assert re.fullmatch(r"Remove tools\? deletes apps/tools \(\d+ files?, all committed\) "
                            r"and drops it from members", said), (cols, rows)
        for row in re.sub(r"\x1b\[[0-9;?]*[A-Za-z]", "", frame).split("\r\n"):
            assert len(row) < cols, (cols, row)
        shown = screen(raw, cols)
        assert code == 1 and "Remove tools? · No" in shown, shown
        assert "deletes" not in shown and "drops it" not in shown, shown
    code, raw, _ = run(m17, ["remove", "tools"], [("all committed", "y")])
    shown = screen(raw)
    assert code == 0 and "Remove tools? · Yes" in shown and "Removed tools" in shown, shown
    assert not os.path.exists(os.path.join(m17, "apps", "tools"))

    # 18. What changes while a question is open is not written over: an edit
    #     of the root stops `hyve add` and `hyve remove` with nothing
    #     written, and a file made in the folder after git was asked stops
    #     the removal that said "all committed".
    before = open(root).read()

    def then(change, keys):
        def act():
            change()
            return keys
        return act

    def edit_root():
        with open(root, "a") as f:
            f.write("\n[workspace.metadata.mine]\nkeep = true\n")

    code, raw, _ = run(m17, ["add", "ui"], [
        ("App name", then(edit_root, "late\r")),
        ("Where does the UI run?", "\r"),
        ("Which API server does late call?", "\r"),
    ])
    shown = screen(raw)
    assert code == 1 and "error: Cargo.toml changed while hyve was working on it" in shown, shown
    assert "help: nothing was written; run `hyve add ui late` again" in shown, shown
    assert "keep = true" in open(root).read(), "the edit stays"
    assert not os.path.exists(os.path.join(m17, "apps", "late"))
    with open(root, "w") as f:
        f.write(before)
    code, raw, _ = run(m17, ["remove", "kit"], [("all committed", then(edit_root, "y"))])
    shown = screen(raw)
    assert code == 1 and "Cargo.toml changed while hyve was working on it" in shown, shown
    assert "help: nothing was removed; run `hyve remove kit` again" in shown, shown
    assert "keep = true" in open(root).read() and os.path.isdir(os.path.join(m17, "crates", "kit"))
    with open(root, "w") as f:
        f.write(before)
    new_work = os.path.join(m17, "crates", "kit", "src", "new_work.rs")

    def make_new_work():
        with open(new_work, "w") as f:
            f.write("// mine\n")

    code, raw, _ = run(m17, ["remove", "kit"], [("all committed", then(make_new_work, "y"))])
    shown = screen(raw)
    assert code == 1 and "crates/kit changed while hyve was asking" in shown, shown
    assert "src/new_work.rs (new)" in shown and os.path.exists(new_work), shown
    assert open(root).read() == before

    # 19. The result fits the window, when it is narrow and when every
    #     tool is still to be built (a new machine): nothing wraps through
    #     the rail, and no command is broken in two.
    bare = os.path.join(work, "bare-cargo-home")
    os.makedirs(bare)
    new_machine = {"CARGO_HOME": bare, "PATH": "/usr/bin:/bin"}
    for cols, name, kind in [(40, "n40", DOWN * 3), (80, "n80", "")]:
        code, raw, _ = run(work, ["new"], [
            ("Project name", name + "\r"),
            ("What are you building?", kind + "\r"),
            ("Where does the UI run?", "\r"),
            ("Start hyve dev now?", "n"),
        ], cols=cols, env=new_machine)
        shown = screen(raw, cols)
        assert code == 0, shown
        result = SGR.sub("", raw[raw.index("Created"):])
        for row in re.sub(r"\x1b\[[0-9;?]*[A-Za-z]", "", result).split("\r\n"):
            assert len(row) < cols, (cols, row, shown)
        rows = shown[shown.index("Created"):].splitlines()
        for row in rows[1:]:
            assert row == "" or row[0] in "│└ ", (cols, row, shown)
        said = re.sub(r"\s+", " ", " ".join(rows))
        # On the machines src/prebuilt.rs `here` names, wasm-bindgen-cli is
        # downloaded (hyve carries its archive), and so are orbic-cli and
        # serge-cli from 0.1.4 on (signed releases), even before the
        # release's archives are attached. Elsewhere all three are built.
        downloads = (platform.system(), platform.machine()) in {
            ("Darwin", "arm64"), ("Darwin", "x86_64"), ("Linux", "x86_64"),
            ("Linux", "aarch64"), ("Windows", "AMD64")}
        templates = open(os.path.join(
            os.path.dirname(os.path.abspath(__file__)), "..", "src", "templates.rs")).read()
        def signed(tool):
            pin = re.search(rf'const {tool}: &str = "(\d+)\.(\d+)\.(\d+)";', templates)
            return tuple(map(int, pin.groups())) >= (0, 1, 4)
        built = 3 if not downloads else sum(not signed(t) for t in ("ORBIC", "SERGE"))
        if built:
            assert f"The first hyve dev builds the {built} tool" in said, shown
            assert "hyve dev --no-install" in said, shown
        else:
            assert "The first hyve dev builds" not in said, shown
        assert all("hyve de" not in row or "hyve dev" in row for row in rows), shown
        if cols == 40:
            assert "monorepo: web, api, shared" in said, shown
    #     At 30 columns a command moves left to stay whole on its line.
    code, raw, _ = run(work, ["init", "p30", "--template", "serge-app"], [
        ("Where does the UI run?", " " + DOWN * 2 + " \r"),
    ], cols=30, env=new_machine)
    assert code == 0, screen(raw, 30)
    result = SGR.sub("", raw[raw.index("Created"):])
    rows = re.sub(r"\x1b\[[0-9;?]*[A-Za-z]", "", result).split("\r\n")
    assert all(len(row) < 30 for row in rows), rows
    assert sum("hyve build --format ios-sim" in row for row in rows) == 2, rows

    # 20. A refusal after the questions closes their rail as an error.
    os.makedirs(os.path.join(work, "half", "src"))
    with open(os.path.join(work, "half", "src", "lib.rs"), "w") as f:
        f.write("// mine\n")
    code, raw, _ = run(work, ["init", "half"], [
        ("What are you building?", "\r"),
        ("Where does the UI run?", "\r"),
        ("Start hyve dev now?", "n"),
    ])
    shown = screen(raw)
    assert code == 1, shown
    assert "✗  error: a file already exists in ./half: src/lib.rs" in shown, shown
    assert "└  help: nothing was written; `--force` overwrites them" in shown, shown
    assert open(os.path.join(work, "half", "src", "lib.rs")).read() == "// mine\n"

    # 21. A project already there, or a file where the folder would be, is
    #     said before the first question, not after the last.
    for args, said in [(["init", "half/src/lib.rs"], "./half/src/lib.rs is a file, not a folder"),
                       (["init", "mono"],
                        "files already exist in ./mono: Cargo.toml, README.md, .gitignore")]:
        code, raw, _ = run(work, args, [])
        shown = screen(raw)
        assert code == 1 and said in shown, shown
        assert "What are you building?" not in raw, shown
    #     At the name question, `.` there is asked again.
    taken = os.path.join(work, "taken")
    os.makedirs(taken)
    with open(os.path.join(taken, "README.md"), "w") as f:
        f.write("mine\n")
    code, raw, _ = run(taken, ["new"], [
        ("Project name", ".\r"),
        ("has a README.md already", ESC),
    ])
    assert code == 1 and "nothing was written" in screen(raw), screen(raw)

    # 22. `--dev` for an app that runs only on a phone: written, and why
    #     nothing starts.
    code, raw, _ = run(work, ["init", "ph22", "--dev"], [
        ("What are you building?", DOWN + "\r"),
        ("Where does the UI run?", " " + DOWN * 2 + " \r"),
    ])
    shown = screen(raw)
    assert code == 0 and "Created ph22 · UI app for ios" in shown, shown
    assert "Not starting hyve dev: ph22 runs only on a phone" in shown, shown
    assert "starting hyve dev in" not in shown and "next time" not in shown, shown

    # 23. A name only a monorepo takes (`MyCo`: a package name is
    #     lowercase) waits for what to build. Given as the path, it is said
    #     before the first question; a monorepo takes it, and any other
    #     answer writes nothing.
    code, raw, _ = run(work, ["init", "MyCoX"], [
        ("What are you building?", DOWN * 3 + "\r"),
        ("Where does the UI run?", "\r"),
        ("Start hyve dev now?", "n"),
    ])
    shown = screen(raw)
    assert code == 0 and "Created MyCoX · monorepo" in shown, shown
    warned = shown.index("`MyCoX` can name a monorepo, not a package")
    assert warned < shown.index("What are you building?"), shown
    meta = subprocess.run(
        ["cargo", "metadata", "--no-deps", "--offline", "--format-version", "1"],
        cwd=os.path.join(work, "MyCoX"), capture_output=True, text=True,
    )
    assert meta.returncode == 0, meta.stderr
    code, raw, _ = run(work, ["init", "MyCoY"], [("What are you building?", "\r")])
    shown = screen(raw)
    assert code == 1, shown
    assert "✗  error: `MyCoY` cannot be a package name: package names are lowercase" in shown, shown
    assert "nothing was written; the folder's name names the package: `hyve init my-co-y`" in shown
    assert not os.path.exists(os.path.join(work, "MyCoY"))
    #     Typed at the name question, a monorepo takes it too; another
    #     answer asks for the name again, offering its lowercase form.
    code, raw, _ = run(work, ["new"], [
        ("Project name", "MyCo\r"),
        ("What are you building?", DOWN * 3 + "\r"),
        ("Where does the UI run?", "\r"),
        ("Start hyve dev now?", "n"),
    ])
    shown = screen(raw)
    assert code == 0 and "Created MyCo · monorepo" in shown, shown
    code, raw, _ = run(work, ["new"], [
        ("Project name", "MyCoTwo\r"),
        ("What are you building?", DOWN + "\r"),
        ("lowercase, like `my-co-two`", "\r"),
        ("Where does the UI run?", "\r"),
        ("Start hyve dev now?", "n"),
    ])
    shown = screen(raw)
    assert code == 0 and "Project name · my-co-two" in shown, shown
    assert "Created my-co-two · UI app for web" in shown, shown
    assert not os.path.exists(os.path.join(work, "MyCoTwo"))
    #     At 80 columns the warnings and the refusal wrap onto the rail, not
    #     through it, and the command to type stays whole.
    for args, steps, said in [
        (["init", "MyCoEighty"], [("What are you building?", "\r")],
         "`hyve init my-co-eighty`"),
        (["new"], [("Project name", "MyCoEighty\r"), ("What are you building?", "\r"),
                    ("lowercase, like", ESC)], "`my-co-eighty`"),
    ]:
        code, raw, _ = run(work, args, steps, cols=80)
        shown = screen(raw, 80)
        assert code == 1 and said in shown, shown
        for row in shown.splitlines():
            assert row == "" or row[0] in "┌│◇◆▲■└✗ ", (row, shown)
    #     Inside a monorepo, an app of it is a package: `hyve add` asks
    #     its name.
    code, raw, _ = run(work, ["init", "m23", "--template", "monorepo", "--platforms", "web"], [])
    assert code == 0, screen(raw)
    m23 = os.path.join(work, "m23")
    code, raw, _ = run(m23, ["init", "MyCoZ"], [
        ("What should it be?", "\r"),
        ("App name", "zed\r"),
        ("Where does the UI run?", "\r"),
    ])
    shown = screen(raw)
    assert code == 0 and "hyve add ui · apps/<name> listed in members" in raw, shown
    assert sorted(os.listdir(os.path.join(m23, "apps"))) == ["api", "web", "zed"], shown
    print("terminal: ok")
finally:
    shutil.rmtree(work, ignore_errors=True)
