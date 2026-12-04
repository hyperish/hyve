#!/usr/bin/env python3
"""Drives `hyve dev` in a pseudo-terminal with stand-in stage tools.

    python3 dev_screen.py <path to the hyve executable>
    python3 dev_screen.py <hyve> --fixture <dir>   # only write the fixture

The stand-ins `hyve-orbic` and `hyve-serge` print the exact lines of the
0.1.2 tools, listen where `hyve` tells them (`--port`, `<PKG>_ADDR`), read
their standard input to its end (the lifeline), and act on trigger files in
`.fake/`. This checks the screen of docs/01-dx-and-dsl.md §2 ("`hyve dev`의
화면", "단축키와 Ctrl-C"): ready lines after the bind and not before, badges
and labels, the reload line with the saved file, folded errors, port moves,
the keys, `q` and Ctrl-C, a stage that comes back after a save, and the
lines a pipe gets; rows that fit 80 columns, ASCII where the terminal draws
no more, a server on `0.0.0.0` (and one someone else holds until the user
frees it), `--timings`, a slow lockfile step that warns, and a stage that
floods the screen. Ports are picked by the system; 3000 and 8080 are never
touched.
"""
import fcntl, json, os, pty, re, select, shutil, signal, socket, struct, subprocess, sys
import tempfile, termios, time

FAKE = r'''#!/usr/bin/env python3
# A stand-in for hyve-orbic / hyve-serge 0.1.2 (their lines are verbatim).
import os, socket, sys, threading, time

framework = os.path.basename(sys.argv[0]).replace("hyve-", "")
args = sys.argv[1:]
root = os.getcwd()
fake = os.path.join(root, ".fake")


def say(text):
    sys.stderr.write(text + "\n")
    sys.stderr.flush()


def flag(name):
    return os.path.exists(os.path.join(fake, name))


def log(text):
    with open(os.path.join(fake, "log"), "a") as f:
        f.write(text + "\n")


def lifeline():
    # hyve closes the pipe to stop us.
    while sys.stdin.buffer.read(256):
        pass
    log(framework + " saw EOF")
    if flag(framework + "-stubborn"):
        # A stage that does not stop when asked.
        return
    os._exit(0)


def serve(port):
    s = socket.socket()
    s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    s.bind(("127.0.0.1", port))
    s.listen(16)

    def accept():
        while True:
            try:
                c, _ = s.accept()
                c.close()
            except OSError:
                return

    threading.Thread(target=accept, daemon=True).start()
    return s


def stamp(dirs):
    newest = 0
    for d in dirs:
        for base, _, files in os.walk(d):
            for f in files:
                newest = max(newest, os.stat(os.path.join(base, f)).st_mtime)
    return newest


def compile_lines(name, secs):
    for dep in ["proc-macro2 v1.0.95", "serde v1.0.228", name + " v0.1.0 (" + root + ")"]:
        say("   Compiling " + dep)
        time.sleep(0.12)
    say("    Finished `dev` profile [unoptimized + debuginfo] target(s) in " + secs + "s")


if args == ["stages"]:
    print({"orbic": "0.1.0", "serge": "0.2.0"}[framework])
    print("codegen" if framework == "orbic" else "build\nwidgets")
    print("dev")
    sys.exit(0)

threading.Thread(target=lifeline, daemon=True).start()
srcs = [os.path.join(root, "apps", d, "src") for d in os.listdir(os.path.join(root, "apps"))]
log(framework + " " + " ".join(args))

if framework == "serge":
    app = args[args.index("-p") + 1]
    port = int(args[args.index("--port") + 1])
    proxy = args[args.index("--api-proxy") + 1] if "--api-proxy" in args else None
    compile_lines(app, "0.31")
    if flag("serge-fails"):
        say("\x1b[1m\x1b[91merror[E0308]\x1b[0m\x1b[1m: mismatched types\x1b[0m")
        say("  \x1b[1m\x1b[94m-->\x1b[0m apps/web/src/lib.rs:3:5")
        say("error: the web build failed")
        sys.stdout.flush()
        os._exit(1)
    say("hyve-serge: built " + app + " in 0.4s")
    serve(port)
    if flag("serge-reworded"):
        say("hyve-serge: listening for " + app + " on port " + str(port))
    else:
        say("hyve-serge: serving " + app + " at http://127.0.0.1:" + str(port) + "/")
    if proxy is None and os.path.exists(os.path.join(root, "hyve.toml")):
        for line in open(os.path.join(root, "hyve.toml")):
            if line.startswith("api_proxy"):
                proxy = line.split("=", 1)[1].strip().strip('"')
    target = proxy or "http://127.0.0.1:3000/v1"
    prefix = "/" + target.split("/", 3)[3] if target.count("/") >= 3 else "/v1"
    say("hyve-serge: " + prefix + "/* → http://" + target.split("/")[2])
    say("hyve-serge: watching sources; saving a file rebuilds and reloads the page (Ctrl-C stops)")
    if flag("serge-flood"):
        # A request log at 20000 lines a second, for at most 10 s.
        def flood():
            n, started = 0, time.time()
            while time.time() - started < 10:
                batch = "".join("GET /v1/notes 200 0.4ms request #%d\n" % (n + i) for i in range(200))
                sys.stdout.write(batch)
                sys.stdout.flush()
                n += 200
                time.sleep(max(0.0, started + n / 20000 - time.time()))

        threading.Thread(target=flood, daemon=True).start()
    last = stamp(srcs)
    while True:
        time.sleep(0.2)
        now = stamp(srcs)
        if now != last:
            last = now
            time.sleep(0.15)
            if flag("serge-rebuild-fails"):
                say("\x1b[1m\x1b[91merror[E0425]\x1b[0m\x1b[1m: cannot find value `x` in this scope\x1b[0m")
                say("hyve-serge: rebuild failed (the page keeps the last build): the web build failed")
            else:
                say("hyve-serge: rebuilt in 0.3s, reloading 1 page(s)")
else:
    servers = sorted(
        (k[:-5].lower().replace("_", "-"), v)
        for k, v in os.environ.items()
        # Only what hyve gives a server: a host and a port.
        if k.endswith("_ADDR") and k != "APP_ADDR" and v.rsplit(":", 1)[-1].isdigit()
    )
    say("hyve-orbic: codegen: 1 checked, 0 written")
    compile_lines("api", "0.52")
    sockets = {}

    def start(bin, addr):
        port = int(addr.rsplit(":", 1)[1])
        say("hyve-orbic: `" + bin + "` is running")
        if flag("orbic-addrinuse"):
            time.sleep(0.1)
            # A server's `main` returns the error: Rust writes it on standard
            # error, which orbic shares with the server. orbic notices the
            # exit on its next look (every 400 ms).
            say('Error: Os { code: 48, kind: AddrInUse, message: "Address already in use" }')
            time.sleep(0.2)
            say("hyve-orbic: `" + bin + "` exited (exit status: 1); it starts again after the next source change")
            return
        time.sleep(0.3)  # orbic says "is running" before the server binds
        sockets[bin] = serve(port)
        print(root.split("/")[-1] + " " + bin + " on http://" + addr + "/v1", flush=True)

    for bin, addr in servers:
        start(bin, addr)
    say("hyve-orbic: watching sources; saving a file rebuilds and restarts the server (Ctrl-C stops)")
    last = stamp(srcs)
    while True:
        time.sleep(0.2)
        now = stamp(srcs)
        if now != last:
            last = now
            time.sleep(0.15)
            say("   Compiling api v0.1.0 (" + root + ")")
            time.sleep(0.3)
            say("    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.30s")
            for bin, addr in servers:
                s = sockets.pop(bin, None)
                if s:
                    s.close()
                start(bin, addr)
'''


def free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    return port


def fixture(root, web_port, api_port):
    """A workspace like the monorepo template: apps/web (serge) and apps/api
    (orbic), with local stand-ins for the frameworks."""
    files = {
        "Cargo.toml": '[workspace]\nresolver = "3"\nmembers = ["apps/api", "apps/web"]\n',
        "hyve.toml": '[serge]\napi_proxy = "http://127.0.0.1:%d/v1"\n' % api_port,
        "orbic/Cargo.toml": '[package]\nname = "orbic"\nversion = "0.1.0"\nedition = "2024"\n',
        "orbic/src/lib.rs": "",
        "serge/Cargo.toml": '[package]\nname = "serge"\nversion = "0.2.0"\nedition = "2024"\n',
        "serge/src/lib.rs": "",
        "apps/web/Cargo.toml": '[package]\nname = "web"\nversion = "0.1.0"\nedition = "2024"\n'
        '[dependencies]\nserge = { path = "../../serge" }\n'
        "[package.metadata.serge]\nweb = true\ndesktop = false\n"
        "[package.metadata.hyve]\ndev-port = %d\n" % web_port,
        "apps/web/src/lib.rs": "",
        "apps/api/Cargo.toml": '[package]\nname = "api"\nversion = "0.1.0"\nedition = "2024"\n'
        '[dependencies]\norbic = { path = "../../orbic" }\n'
        '[package.metadata.orbic.server]\nbin = "api"\n'
        "[package.metadata.hyve]\nserver-port = %d\n" % api_port,
        "apps/api/src/lib.rs": "",
    }
    for name, text in files.items():
        path = os.path.join(root, name)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w") as f:
            f.write(text)
    os.makedirs(os.path.join(root, ".fake"), exist_ok=True)
    bin = os.path.join(root, ".bin")
    os.makedirs(bin, exist_ok=True)
    for tool in ["hyve-orbic", "hyve-serge"]:
        path = os.path.join(bin, tool)
        with open(path, "w") as f:
            f.write(FAKE)
        os.chmod(path, 0o755)
    return bin


def screen(raw, width=100):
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
            elif m.group(2) == "J" and m.group(1) in ("2", "3"):
                rows, r, c = [[]], 0, 0
            elif m.group(2) == "H":
                r, c = 0, 0
        elif token == "\r":
            c = 0
        elif token == "\n":
            r += 1
        else:
            if c >= width:
                r, c = r + 1, 0
                while len(rows) <= r:
                    rows.append([])
            rows[r] += [" "] * (c - len(rows[r]))
            rows[r][c:c + 1] = [token]
            c += 1
    return "\n".join("".join(row).rstrip() for row in rows).strip("\n")


# Every `hyve dev` started, so that a failed check leaves none running.
LIVE = []


class Dev:
    """`hyve dev` in a terminal of 100 columns (or `cols`)."""

    def __init__(self, hyve, cwd, bin, args=(), env=None, cols=100):
        self.cwd, self.raw, self.cols = cwd, b"", cols
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", 40, cols, 0, 0))
            os.chdir(cwd)
            os.environ["TERM"] = "xterm-256color"
            os.environ["PATH"] = bin + ":" + os.environ.get("PATH", "")
            os.environ["CARGO_NET_OFFLINE"] = "true"
            os.environ["CARGO_TARGET_DIR"] = os.path.join(cwd, "target")
            for k in ["NO_COLOR", "CI", "APP_ADDR"]:
                os.environ.pop(k, None)
            # A server address the caller's environment has (a CI runner sets
            # some) would be one more server to the stand-ins.
            for k in [k for k in os.environ if k.endswith("_ADDR")]:
                os.environ.pop(k, None)
            os.environ.update(env or {})
            os.execv(hyve, [hyve, "dev", "--no-install"] + list(args))
        self.status = None
        LIVE.append(self)

    def pump(self, seconds):
        until = time.time() + seconds
        while time.time() < until:
            ready, _, _ = select.select([self.fd], [], [], max(0.0, until - time.time()))
            if ready:
                try:
                    chunk = os.read(self.fd, 65536)
                except OSError:
                    return False
                if not chunk:
                    return False
                self.raw += chunk
        return True

    def text(self):
        return re.sub(r"\x1b\[[0-9;?]*[A-Za-z]", "", self.raw.decode("utf-8", "replace"))

    def shown(self):
        return screen(self.raw, self.cols)

    def rss_mb(self):
        out = subprocess.run(["ps", "-o", "rss=", "-p", str(self.pid)], capture_output=True, text=True)
        return int(out.stdout.strip() or 0) // 1024

    def slow_wait(self, needle, timeout, rate=500_000):
        """Waits for `needle` reading at most `rate` bytes a second, as a slow
        terminal does, keeping only the end of what came. Returns the
        largest resident size of hyve seen, in MB."""
        deadline, tail, most = time.time() + timeout, b"", 0
        want = needle.encode()
        while time.time() < deadline:
            ready, _, _ = select.select([self.fd], [], [], 0.05)
            if ready:
                try:
                    chunk = os.read(self.fd, rate // 50)
                except OSError:
                    break
                tail = (tail + chunk)[-4096:]
                if want in re.sub(rb"\x1b\[[0-9;?]*[A-Za-z]", b"", tail):
                    return most
            time.sleep(0.02)
            most = max(most, self.rss_mb())
            if most > 1024:
                os.kill(self.pid, signal.SIGKILL)
                raise SystemExit(f"hyve passed 1 GB ({most} MB) waiting for {needle!r}")
        raise SystemExit(f"never saw {needle!r} reading slowly; hyve at {most} MB")

    def wait(self, needle, timeout=30, after=0):
        deadline = time.time() + timeout
        while time.time() < deadline:
            if needle in self.text()[after:]:
                return self.text().index(needle, after)
            if not self.pump(0.05):
                break
        raise SystemExit(f"never saw {needle!r}:\n{screen(self.raw)}")

    def keys(self, keys):
        for k in keys:
            os.write(self.fd, k.encode())
            self.pump(0.15)

    def end(self, timeout=15, rate=None):
        """Waits for hyve to exit; with `rate`, reading at most that many
        bytes a second, as a slow terminal does."""
        deadline = time.time() + timeout
        while time.time() < deadline:
            if rate:
                ready, _, _ = select.select([self.fd], [], [], 0.02)
                if ready:
                    try:
                        os.read(self.fd, rate // 50)
                    except OSError:
                        pass
                time.sleep(0.02)
            else:
                self.pump(0.05)
            pid, status = os.waitpid(self.pid, os.WNOHANG)
            if pid:
                self.pump(0.2)
                self.status = os.waitstatus_to_exitcode(status)
                return self.status
        os.kill(self.pid, signal.SIGKILL)
        raise SystemExit(f"hyve dev did not end:\n{screen(self.raw)}")

    def kill(self):
        """Ends it at once, if it still runs. Its stages see their lifeline
        close and end too."""
        if self.status is None:
            try:
                os.kill(self.pid, signal.SIGKILL)
                os.waitpid(self.pid, 0)
            except (ProcessLookupError, ChildProcessError):
                pass
            self.status = -9

    def modes(self):
        """The terminal's local modes now."""
        return termios.tcgetattr(self.fd)[3]


def touch(path):
    with open(path, "a") as f:
        f.write("// saved\n")


def check(cond, what, shown):
    if not cond:
        raise SystemExit(f"{what}:\n{shown}")


def fitted(shown, width, labels=("web", "api")):
    """Whether hyve's own rows fit `width`: none reaches the last column
    (and none folds to the next row). The stages' lines are theirs."""
    for row in shown.splitlines():
        if re.match(r" (%s) +│" % "|".join(labels), row):
            continue
        if row and (not row.startswith(" ") or len(row) >= width):
            return False
    return True


def bars(shown):
    """The columns of the gutter's bar, in the rows that have one."""
    return {row.index("│") for row in shown.splitlines() if "│" in row}


def cargo_shim(work):
    """Cargo, whose lockfile step warns and then takes its time while
    `.fake/cargo-slow` is there, as a resolve on a slow network does."""
    real = os.environ.get("CARGO") or shutil.which("cargo")
    shim = os.path.join(work, "cargo")
    with open(shim, "w") as f:
        f.write('#!/bin/sh\n'
                'if [ "$1" = generate-lockfile ] && [ -e .fake/cargo-slow ]; then\n'
                '  echo "warning: spurious network error (2 tries remaining)" >&2\n'
                '  sleep 3\n'
                'fi\n'
                'exec "%s" "$@"\n' % real)
    os.chmod(shim, 0o755)
    return shim


def main(hyve):
    work = tempfile.mkdtemp(prefix="hyve-dev-screen-")
    pipes = []
    try:
        web, api = free_port(), free_port()
        root = os.path.join(work, "notes")
        bin = fixture(root, web, api)
        fake = os.path.join(root, ".fake")

        # a, b: ready only after the bind; badges, labels, "ready in", ports.
        d = Dev(hyve, root, bin, env={"CARGO": cargo_shim(work)})
        d.wait("ready in")
        shown = screen(d.raw)
        check("Cargo.lock written" in shown, "the lockfile step is shown", shown)
        check("hyve dev · notes · web + api" in shown, "the header", shown)
        check(f"ORBIC  api ✓ Server running on http://127.0.0.1:{api}" in shown, "server line", shown)
        check(f"SERGE  web ✓ Page ready on http://127.0.0.1:{web}/" in shown, "page line", shown)
        check("/v1 → api" in shown, "the proxy names the server", shown)
        check("is running" not in shown and "watching sources" not in shown, "folded", shown)
        check(re.search(r"^ api +│ notes api on", shown, re.M), "the server's own line, labelled", shown)
        check("h help" in shown and "q quit" in shown, "the keys", shown)
        # The ✓ came after the bind: the fake binds 0.3 s after "is running".
        check("Compiling" not in shown, "progress rows are gone", shown)
        mode = d.modes()
        check(not (mode & termios.ICANON) and not (mode & termios.ECHO) and mode & termios.ISIG,
              "keys: no line mode, no echo, signals kept", oct(mode))

        # c: the reload line names the saved file.
        mark = len(d.text())
        touch(os.path.join(root, "apps/web/src/lib.rs"))
        d.wait("Page reloaded", after=mark)
        d.wait("Server restarted", after=mark)
        shown = screen(d.raw)
        check("after apps/web/src/lib.rs" in shown, "T after the save", shown)

        # h, u, Enter, c.
        mark = len(d.text())
        d.keys("h")
        d.wait("open the page in the browser", after=mark)
        d.keys("u")
        d.wait(f"Page   http://127.0.0.1:{web}/", after=mark)
        d.keys("\r")
        d.wait("up ", after=mark)
        d.keys("c")
        d.pump(0.5)
        shown = screen(d.raw)
        check(shown.lstrip().startswith("⬢ hyve dev · notes"), "c redraws the header", shown)

        # r: everything stops, the workspace is read again, and the stages
        # come back on the same ports (nothing says a port is taken). hyve's
        # lines come in the order they were said: the lockfile is written
        # again after the restart is announced. Its step is slow and warns:
        # the warning shows while the step runs, in line with the rest.
        os.remove(os.path.join(root, "Cargo.lock"))
        open(os.path.join(fake, "cargo-slow"), "w").close()
        mark = len(d.text())
        d.keys("r")
        d.wait("spurious network error", after=mark)
        check("Cargo.lock written" not in d.text()[mark:], "the warning while the step runs",
              d.shown())
        d.wait("hyve ready in", after=mark)
        os.remove(os.path.join(fake, "cargo-slow"))
        shown = screen(d.raw)
        after = d.text()[mark:]
        check("restarting: reading" in after and "Cargo.lock written" in after
              and after.index("restarting: reading") < after.index("spurious network error")
              < after.index("Cargo.lock written"),
              "the restart is said before the lockfile", shown)
        check(len(bars(shown)) == 1, "the early lines' bars line up with the others", shown)
        said = open(os.path.join(fake, "log")).read()
        check(said.count("saw EOF") == 2, "r closes both lifelines", said)
        check(said.count(f"serge dev --web -p web --port {web}\n") == 2
              and said.count("orbic dev\n") == 2, "r starts both stages again", said)
        check("is taken" not in d.text()[mark:], "r keeps the ports", shown)
        check(f"Server running on http://127.0.0.1:{api}" in d.text()[mark:]
              and f"Page ready on http://127.0.0.1:{web}/" in d.text()[mark:], "ready again", shown)
        mode = d.modes()
        check(not (mode & termios.ICANON) and not (mode & termios.ECHO) and mode & termios.ISIG,
              "keys still on after r", oct(mode))

        # i: q stops everything; the stand-ins saw their lifeline close.
        d.keys("q")
        code = d.end()
        shown = screen(d.raw)
        check(code == 0, f"q exits 0, not {code}", shown)
        check("stopped · up" in shown, "the closing line", shown)
        check(open(os.path.join(fake, "log")).read().count("saw EOF") == 4, "lifeline", shown)
        mode = d.modes()
        check(mode & termios.ICANON and mode & termios.ECHO, "the terminal is restored", oct(mode))

        # e, g: an exit after "Address already in use" gets help, with the
        # command whole on one row.
        open(os.path.join(fake, "orbic-addrinuse"), "w").close()
        d = Dev(hyve, root, bin, args=["--timings"])
        d.wait("Page ready")
        d.wait("help:")
        d.pump(0.3)
        shown = screen(d.raw)
        check("ORBIC  api ✗ exited (exit status: 1) · restarts after the next save" in shown,
              "O6 is a failure line", shown)
        check(f"127.0.0.1:{api} was taken after hyve started" in shown, "AddrInUse help", shown)
        check(f"`lsof -nP -iTCP:{api} -sTCP:LISTEN`" in shown, "the command is whole", shown)
        check(fitted(shown, 100), "the help fits", shown)
        check("hyve ready in" not in shown, "never ready without the server", shown)
        os.remove(os.path.join(fake, "orbic-addrinuse"))
        # j: Ctrl-C stops everything; the shell sees 130.
        d.keys("\x03")
        code = d.end()
        shown = screen(d.raw)
        check(code == 130, f"Ctrl-C exits 130, not {code}", shown)
        check("stopped · up" in shown, "closing line after Ctrl-C", shown)
        mode = d.modes()
        check(mode & termios.ICANON and mode & termios.ECHO, "restored after Ctrl-C", oct(mode))
        # --timings, though never ready, names the page that was.
        timings = json.load(open(os.path.join(root, "target/hyve/dev-timings.json")))
        ready = {t["label"]: t["ready_ms"] for t in timings["targets"]}
        check(timings["ready_ms"] is None and isinstance(ready.get("web"), int)
              and "api" in ready and ready["api"] is None, "every target in the timings", timings)

        # f: a held server port moves, and ✓ shows where.
        held = socket.socket()
        # The stand-in server closed connections on this port moments ago:
        # some may still wait out their close (TIME_WAIT).
        held.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        held.bind(("127.0.0.1", api))
        held.listen(1)
        d = Dev(hyve, root, bin)
        d.wait("ready in")
        shown = screen(d.raw)
        said = " ".join(shown.split())
        check(f"{api} is taken" in shown and "api moves to" in said, "the move is said", shown)
        moved = int(re.search(r"api moves to (\d+)", said).group(1))
        check(f"Server running on http://127.0.0.1:{moved}" in shown, "✓ shows the moved port", shown)
        check(f"/v1 → api" in shown, "the page follows", shown)
        check(fitted(shown, 100), "the note fits", shown)
        check(len(bars(shown)) == 1, "the note's bar lines up with the others", shown)
        d.keys("q")
        check(d.end() == 0, "q", screen(d.raw))
        held.close()

        # k: a serge that exits 1 (its first build failed) comes back on a save.
        open(os.path.join(fake, "serge-fails"), "w").close()
        d = Dev(hyve, root, bin)
        d.wait("starts again after the next save")
        shown = screen(d.raw)
        check("error[E0308]" in shown, "the compiler's lines are kept", shown)
        check("SERGE  web ✗ exited (exit status: 1) · starts again after the next save" in shown,
              "the exit is said", shown)
        os.remove(os.path.join(fake, "serge-fails"))
        mark = len(d.text())
        touch(os.path.join(root, "apps/web/src/lib.rs"))
        d.wait("Page ready", after=mark)
        d.keys("q")
        check(d.end() == 0, "q", screen(d.raw))

        # l: a reworded serving line still ends ready, probed.
        open(os.path.join(fake, "serge-reworded"), "w").close()
        d = Dev(hyve, root, bin)
        d.wait("ready in")
        shown = screen(d.raw)
        check("(probed)" in shown, "probed", shown)
        os.remove(os.path.join(fake, "serge-reworded"))
        d.keys("q")
        check(d.end() == 0, "q", screen(d.raw))

        # w: at 80 columns (a default window) nothing is lost: the failed
        # stage's hint stays, and a save deep in the tree keeps its time.
        nested = os.path.join(root, "apps/web/src/components/notes_list.rs")
        os.makedirs(os.path.dirname(nested), exist_ok=True)
        open(nested, "w").close()
        open(os.path.join(fake, "serge-fails"), "w").close()
        d = Dev(hyve, root, bin, cols=80)
        d.wait("starts again after the next save")
        os.remove(os.path.join(fake, "serge-fails"))
        mark = len(d.text())
        touch(nested)
        d.wait("hyve ready in", after=mark)
        d.pump(0.5)
        mark = len(d.text())
        touch(nested)
        d.wait("Page reloaded", after=mark)
        d.wait("Server restarted", after=mark)
        d.pump(0.3)
        shown = d.shown()
        check("SERGE  web ✗ exited (exit status: 1) · starts again after the next save" in shown,
              "the hint at 80 columns", shown)
        check(re.search(r"Page reloaded · [\d.]+ m?s after …/components/notes_list\.rs", shown),
              "the reload's time at 80 columns", shown)
        check(re.search(r"Server restarted · [\d.]+ m?s after .*notes_list\.rs", shown),
              "the restart's time at 80 columns", shown)
        check(fitted(shown, 80), "hyve's rows fit 80 columns", shown)
        d.keys("q")
        check(d.end() == 0, "q", d.shown())
        os.remove(nested)

        # x: where the terminal draws only ASCII, nothing beyond it.
        d = Dev(hyve, root, bin, args=["--timings"], env={"TERM": "linux"})
        d.wait("ready in")
        d.pump(0.3)
        d.keys("q")
        check(d.end() == 0, "q", d.shown())
        text = d.text()
        wide = sorted({c for c in text if ord(c) > 127})
        check(not wide, f"ASCII only, not {wide}", text)
        check("/v1 -> api" in text and re.search(r"->\s+(\|\s+)?target/hyve/dev-timings\.json", text),
              "arrows", text)

        # y: a server told to listen on every address (`APP_ADDR=0.0.0.0:…`)
        # is asked on loopback: ready waits for it, and a taken port is not
        # said to have been checked.
        any_root = os.path.join(work, "any")
        any_bin = fixture(any_root, web, api)
        manifest = os.path.join(any_root, "apps/api/Cargo.toml")
        with open(manifest) as f:
            text = f.read().replace("[package.metadata.hyve]\nserver-port = %d\n" % api, "")
        with open(manifest, "w") as f:
            f.write(text)
        everywhere = {"APP_ADDR": f"0.0.0.0:{api}"}
        d = Dev(hyve, any_root, any_bin, env=everywhere)
        d.wait("hyve ready in")
        shown = d.shown()
        text = d.text()
        check("Server running on" in text
              and text.index("Server running on") < text.index("hyve ready in"),
              "the server is ready before the session", shown)
        check(f"Server running on http://127.0.0.1:{api}" in shown, "asked on loopback", shown)
        check("/v1 → api" in shown, "the page's proxy names it", shown)
        # After r, its own server, gone with the last session, is not taken
        # for someone else's.
        mark = len(d.text())
        d.keys("r")
        d.wait("hyve ready in", after=mark)
        check(f"Server running on http://127.0.0.1:{api}" in d.text()[mark:], "ready again after r",
              d.shown())
        d.keys("q")
        check(d.end() == 0, "q", d.shown())
        open(os.path.join(any_root, ".fake", "orbic-addrinuse"), "w").close()
        d = Dev(hyve, any_root, any_bin, env=everywhere)
        d.wait("help:")
        d.pump(0.5)
        shown = d.shown()
        check(f"0.0.0.0:{api} is taken: `lsof" in shown, "unchecked: only said to be taken", shown)
        check("hyve ready in" not in shown, "never ready without the server", shown)
        d.keys("q")
        check(d.end() == 0, "q", d.shown())
        # Someone else listens there before hyve starts: that one is not
        # taken for the server.
        stranger = socket.socket()
        try:
            stranger.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            stranger.bind(("0.0.0.0", api))
            stranger.listen(4)
            d = Dev(hyve, any_root, any_bin, env=everywhere)
            d.wait("help:")
            d.pump(0.5)
            shown = d.shown()
            check("Server running" not in shown and "Server restarted" not in shown,
                  "no ✓ for someone else's server", shown)
            check(f"0.0.0.0:{api} is taken: `lsof" in shown, "the help after the exit", shown)
            # The user does as the help says: frees the address, then saves.
            stranger.close()
            os.remove(os.path.join(any_root, ".fake", "orbic-addrinuse"))
            mark = len(d.text())
            touch(os.path.join(any_root, "apps/api/src/lib.rs"))
            d.wait(f"Server running on http://127.0.0.1:{api}", after=mark)
            d.keys("u")
            d.wait(f"Server http://127.0.0.1:{api}", after=mark)
            d.keys("q")
            check(d.end() == 0, "q", d.shown())
        finally:
            stranger.close()

        # z: a stage that prints faster than a slow terminal reads still
        # gets its ready line, hyve stays small, and q ends it at once, the
        # terminal still reading slowly.
        open(os.path.join(fake, "serge-flood"), "w").close()
        d = Dev(hyve, root, bin)
        most = d.slow_wait("hyve ready in", timeout=9)
        check(most < 200, f"hyve stays small, not {most} MB", "")
        os.remove(os.path.join(fake, "serge-flood"))
        started = time.time()
        os.write(d.fd, b"q")
        code = d.end(timeout=8, rate=500_000)
        check(code == 0 and time.time() - started < 7,
              f"q ends a flood in {time.time() - started:.1f} s with {code}", "")

        # m: through a pipe, the stages' lines as they are, and hyve's own.
        env = dict(os.environ, PATH=bin + ":" + os.environ.get("PATH", ""),
                   CARGO_NET_OFFLINE="true", CARGO_TARGET_DIR=os.path.join(root, "target"))
        env.pop("APP_ADDR", None)
        p = subprocess.Popen([hyve, "dev", "--no-install"], cwd=root, env=env,
                             stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                             stderr=subprocess.PIPE)
        pipes.append(p)
        got, deadline = {p.stdout: b"", p.stderr: b""}, time.time() + 30
        while b"hyve: ready in" not in got[p.stderr] and time.time() < deadline:
            ready, _, _ = select.select(list(got), [], [], 0.1)
            for pipe in ready:
                got[pipe] += os.read(pipe.fileno(), 65536)
        p.send_signal(signal.SIGTERM)
        rest_out, rest_err = p.communicate(timeout=15)
        out, err = (got[p.stdout] + rest_out).decode(), (got[p.stderr] + rest_err).decode()
        text = out + err
        check("hyve:" not in out, "hyve's own lines stay off standard output", out)
        check(f"notes api on http://127.0.0.1:{api}/v1" in out, "a stage's stdout stays stdout", out)
        check("hyve: ready in" in err, "hyve's lines are on standard error", err)
        check("hyve-serge: serving web at" in text, "verbatim stage lines", text)
        check(f"hyve: web ready at http://127.0.0.1:{web}/" in text, "page probe line", text)
        check(f"hyve: api ready at http://127.0.0.1:{api}" in text, "server probe line", text)
        check("hyve: ready in" in text and "hyve: stopped after" in text, "ready, stopped", text)
        check("\x1b[" not in text.replace("\x1b[1m\x1b[91m", ""), "no hyve colour in a pipe", text)
        check(p.returncode == 143, f"SIGTERM exits 143, not {p.returncode}", text)

        # n: a closed terminal (SIGHUP) stops the stages too, with 128 + 1.
        p = subprocess.Popen([hyve, "dev", "--no-install"], cwd=root, env=env,
                             stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                             stderr=subprocess.STDOUT)
        pipes.append(p)
        out, deadline = b"", time.time() + 30
        while b"hyve: ready in" not in out and time.time() < deadline:
            ready, _, _ = select.select([p.stdout], [], [], 0.1)
            if ready:
                out += os.read(p.stdout.fileno(), 65536)
        p.send_signal(signal.SIGHUP)
        rest, _ = p.communicate(timeout=15)
        text = (out + rest).decode()
        check(p.returncode == 129, f"SIGHUP exits 129, not {p.returncode}", text)
        check("hyve: stopped after" in text, "stopped on SIGHUP", text)

        # v: --verbose in a terminal is the plain output, keys off.
        d = Dev(hyve, root, bin, args=["--verbose"])
        d.wait("hyve: ready in")
        text = d.text()
        check("hyve-orbic: `api` is running" in text and "hyve-serge: serving web at" in text,
              "every stage line, as printed", text)
        check(f"hyve: web ready at http://127.0.0.1:{web}/" in text
              and f"hyve: api ready at http://127.0.0.1:{api}" in text, "the ready lines", text)
        check("⬢" not in text and "SERGE " not in text, "no screen", text)
        mode = d.modes()
        check(mode & termios.ICANON and mode & termios.ECHO, "the terminal is left alone", oct(mode))
        d.keys("\x03")
        check(d.end() == 130, "Ctrl-C", screen(d.raw))
        print("dev screen: ok")
    finally:
        for d in LIVE:
            d.kill()
        for p in pipes:
            if p.poll() is None:
                p.kill()
                p.wait()
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    hyve = os.path.abspath(sys.argv[1])
    if len(sys.argv) > 3 and sys.argv[2] == "--fixture":
        port = lambda: free_port()
        print(fixture(os.path.abspath(sys.argv[3]), int(os.environ.get("WEB_PORT", 0)) or port(),
                      int(os.environ.get("API_PORT", 0)) or port()))
    else:
        main(hyve)
