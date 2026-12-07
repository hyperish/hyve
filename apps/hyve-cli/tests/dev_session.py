#!/usr/bin/env python3
"""Drives a `hyve dev` session through what happens around it, in a
pseudo-terminal with the stand-in stage tools of dev_screen.py.

    python3 dev_session.py <path to the hyve executable> [<case>...]

The cases (docs/01-dx-and-dsl.md §2, "단축키와 Ctrl-C", "세션의 끝과 신호",
"개발 주소와 포트"):

- api: an API server without serge (`hyve init`'s orbic-service) gets its
  address, its port checked and moved, and "ready in";
- labels: one package that is the page and the server, beside a library,
  is labelled by stage;
- ports: a port a server was moved to is not one it declared, and the
  move is said on one row of 80 columns, the command whole on the next;
- busy: someone else on every address at the server's port, whose queue
  of one is full after hyve's own look, is never taken for the server, in
  any session, and the server is asked as usual once that one has gone;
- gutter: the bars stay in one column when a slow first step speaks
  before the layout, beside a label wider than the first gutter, and after
  `r` into narrower labels;
- jobs: the keys still work after the shell's Ctrl-Z and `fg`, and after
  `bg` (which must not stop `hyve` again) and `fg`;
- lock: Ctrl-C during the first lockfile step stops (130), and `q` quits at
  once;
- restart: `r` with a manifest in the middle of an edit stops nothing, and
  a restart that cannot start waits for a fix instead of ending;
- finish: a signal while the last lines wait for a terminal that takes
  nothing ends `hyve` at once, the terminal's modes put back;
- hangup: a terminal that goes away ends the session with 129;
- stubborn: a signal while `r` or `q` waits for a stage that does not stop
  when asked ends the wait at once with the signal's code, and the stage
  is killed.

The port the template's server listens on by default (3000) is stood in
for by `api_proxy`; 3000 and 8080 are never touched.
"""
import os
import re
import select
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import termios
import time

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import dev_screen  # noqa: E402
from dev_screen import Dev, check, fixture, free_port, screen, touch  # noqa: E402

# A stand-in hyve-orbic 0.1.0 for one API server that reads `APP_ADDR`, as
# the orbic-service template's does, and otherwise listens on the port in
# `.fake/default-port`. It logs what it was given.
FAKE_API = r'''#!/usr/bin/env python3
import os, socket, sys, threading, time

args = sys.argv[1:]
if args == ["stages"]:
    print("0.1.0\ncodegen\ndev")
    sys.exit(0)
fake = os.path.join(os.getcwd(), ".fake")


def log(text):
    with open(os.path.join(fake, "log"), "a") as f:
        f.write(text + "\n")


def say(text):
    sys.stderr.write(text + "\n")
    sys.stderr.flush()


def lifeline():
    while sys.stdin.buffer.read(256):
        pass
    log("orbic saw EOF")
    os._exit(0)


threading.Thread(target=lifeline, daemon=True).start()
log("orbic %s APP_ADDR=%s SVC_ADDR=%s" % (" ".join(args), os.environ.get("APP_ADDR"),
                                          os.environ.get("SVC_ADDR")))
say("hyve-orbic: codegen: 1 checked, 0 written")
say("hyve-orbic: `svc` is running")
time.sleep(0.3)
addr = os.environ.get("APP_ADDR")
if not addr:
    addr = "127.0.0.1:" + open(os.path.join(fake, "default-port")).read().strip()
host, port = addr.rsplit(":", 1)
s = socket.socket()
s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
try:
    s.bind((host.strip("[]"), int(port)))
    s.listen(8)
except OSError:
    say('Error: Os { code: 48, kind: AddrInUse, message: "Address already in use" }')
    say("hyve-orbic: `svc` exited (exit status: 1); it starts again after the next source change")
else:
    def accept():
        while True:
            c, _ = s.accept()
            c.close()

    threading.Thread(target=accept, daemon=True).start()
    print("svc on http://%s/v1/notes" % addr, flush=True)
say("hyve-orbic: watching sources; saving a file rebuilds and restarts the server (Ctrl-C stops)")
while True:
    time.sleep(1)
'''


def write(root, files):
    for name, text in files.items():
        path = os.path.join(root, name)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w") as f:
            f.write(text)


def api_fixture(root, stand_in, extra=""):
    """A single package shaped like templates/orbic-service: a declared
    server with no `bin`, no serge. `stand_in` is the port its `api_proxy`
    names, in place of 3000."""
    write(root, {
        "Cargo.toml": '[package]\nname = "svc"\nversion = "0.1.0"\nedition = "2024"\n\n'
                      '[dependencies]\norbic = { path = "orbic" }\n\n'
                      '[package.metadata.orbic.server]\ncache_features = []\n' + extra,
        "hyve.toml": '[serge]\napi_proxy = "http://127.0.0.1:%d/v1"\n' % stand_in,
        "src/main.rs": "fn main() {}\n",
        "orbic/Cargo.toml": '[package]\nname = "orbic"\nversion = "0.1.0"\nedition = "2024"\n',
        "orbic/src/lib.rs": "",
        ".fake/default-port": "%d\n" % free_port(),
    })
    bin = os.path.join(root, ".bin")
    os.makedirs(bin, exist_ok=True)
    path = os.path.join(bin, "hyve-orbic")
    with open(path, "w") as f:
        f.write(FAKE_API)
    os.chmod(path, 0o755)
    return bin


def log_of(root):
    with open(os.path.join(root, ".fake", "log")) as f:
        return f.read()


def holding(port, host="127.0.0.1"):
    s = socket.socket()
    s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    s.bind((host, port))
    s.listen(4)
    return s


def answers(port):
    try:
        socket.create_connection(("127.0.0.1", port), timeout=0.5).close()
        return True
    except OSError:
        return False


def case_api(hyve, work):
    stand_in = free_port()
    plain = os.path.join(work, "api", "svc")
    plain_bin = api_fixture(plain, stand_in)
    root, bin = plain, plain_bin
    d = Dev(hyve, root, bin)
    d.wait("hyve ready in")
    shown = d.shown()
    check("hyve dev · svc · server" in shown, "the header names the server", shown)
    check(f"Server running on http://127.0.0.1:{stand_in}" in shown, "the server is asked", shown)
    check(f"APP_ADDR=127.0.0.1:{stand_in} SVC_ADDR=127.0.0.1:{stand_in}" in log_of(root),
          "the server is told its address", log_of(root))
    d.keys("q")
    check(d.end() == 0, "q", d.shown())

    # Its `server-port` is honoured, and moved when something holds it.
    port = free_port()
    root = os.path.join(work, "api-port", "svc")
    bin = api_fixture(root, stand_in, "\n[package.metadata.hyve]\nserver-port = %d\n" % port)
    held = holding(port)
    try:
        d = Dev(hyve, root, bin)
        d.wait("hyve ready in")
        shown = d.shown()
        said = " ".join(shown.split())
        moved = re.search(r"%d is taken; server moves to (\d+)" % port, said)
        check(moved, "the move is said", shown)
        moved = int(moved.group(1))
        check(f"Server running on http://127.0.0.1:{moved}" in shown, "ready where it moved", shown)
        check(f"APP_ADDR=127.0.0.1:{moved}" in log_of(root), "told where it moved", log_of(root))
        d.keys("q")
        check(d.end() == 0, "q", d.shown())
    finally:
        held.close()

    # A user's `APP_ADDR` on every address is checked by its port first.
    port = free_port()
    held = holding(port, "0.0.0.0")
    try:
        d = Dev(hyve, plain, plain_bin, env={"APP_ADDR": f"0.0.0.0:{port}"})
        d.wait("hyve dev · svc")
        d.pump(2)
        said = " ".join(d.shown().split())
        check(f"APP_ADDR is 0.0.0.0:{port}, and something listens there already" in said,
              "the address is said to be taken before the start", d.shown())
        d.keys("q")
        check(d.end() == 0, "q", d.shown())
    finally:
        held.close()


def case_labels(hyve, work):
    """The fullstack template's package with a `[workspace]` of its own and
    a library inside it: the library is a member, and runs nothing."""
    page, api = free_port(), free_port()
    root = os.path.join(work, "labels", "notes-app")
    write(root, {
        "Cargo.toml": '[package]\nname = "notes-app"\nversion = "0.1.0"\nedition = "2024"\n\n'
                      '[dependencies]\nserge = { path = "serge" }\norbic = { path = "orbic" }\n'
                      'model = { path = "apps/model" }\n\n'
                      '[package.metadata.serge]\nweb = true\ndesktop = false\n\n'
                      '[package.metadata.orbic.server]\nbin = "notes-app"\n\n'
                      '[package.metadata.hyve]\ndev-port = %d\nserver-port = %d\n\n[workspace]\n'
                      % (page, api),
        "src/lib.rs": "",
        "apps/model/Cargo.toml": '[package]\nname = "model"\nversion = "0.1.0"\nedition = "2024"\n',
        "apps/model/src/lib.rs": "",
        "orbic/Cargo.toml": '[package]\nname = "orbic"\nversion = "0.1.0"\nedition = "2024"\n',
        "orbic/src/lib.rs": "",
        "serge/Cargo.toml": '[package]\nname = "serge"\nversion = "0.2.0"\nedition = "2024"\n',
        "serge/src/lib.rs": "",
    })
    os.makedirs(os.path.join(root, ".fake"), exist_ok=True)
    bin = os.path.join(root, ".bin")
    os.makedirs(bin, exist_ok=True)
    for tool in ["hyve-orbic", "hyve-serge"]:
        with open(os.path.join(bin, tool), "w") as f:
            f.write(dev_screen.FAKE)
        os.chmod(os.path.join(bin, tool), 0o755)
    d = Dev(hyve, root, bin)
    d.wait("hyve ready in")
    d.pump(0.5)
    shown = d.shown()
    check("hyve dev · notes-app · page + server" in shown, "the header says page + server", shown)
    check(re.search(r"^ orbic +│ ", shown, re.M) and "notes-app │" not in shown,
          "orbic's lines are orbic's", shown)
    d.keys("q")
    check(d.end() == 0, "q", d.shown())


def free_run(n):
    """The first of `n` ports in a row that nothing listens on."""
    while True:
        base = free_port()
        if base + n > 65536:
            continue
        free = True
        for port in range(base, base + n):
            s = socket.socket()
            try:
                s.bind(("127.0.0.1", port))
            except OSError:
                free = False
            finally:
                s.close()
        if free:
            return base


def said(shown):
    """What the rows with a gutter say, joined: no gutter, no marks."""
    rows = [row.split("│", 1)[1].strip(" ▲") for row in shown.splitlines() if "│" in row]
    return " ".join(" ".join(rows).split())


def case_ports(hyve, work):
    """`hyve add` gives servers ports in a row: when something holds the
    first, the next server is moved off a port it did declare, and the
    page off one the second was moved to."""
    port = free_run(4)
    root = os.path.join(work, "ports", "mono")

    def package(name, framework, extra):
        return ('[package]\nname = "%s"\nversion = "0.1.0"\nedition = "2024"\n'
                '[dependencies]\n%s = { path = "../../%s" }\n%s' % (name, framework, framework, extra))

    write(root, {
        "Cargo.toml": '[workspace]\nresolver = "3"\nmembers = ["apps/api", "apps/billing", "apps/web"]\n',
        "hyve.toml": '[serge]\napi_proxy = "http://127.0.0.1:%d/v1"\n' % port,
        "orbic/Cargo.toml": '[package]\nname = "orbic"\nversion = "0.1.0"\nedition = "2024"\n',
        "orbic/src/lib.rs": "",
        "serge/Cargo.toml": '[package]\nname = "serge"\nversion = "0.2.0"\nedition = "2024"\n',
        "serge/src/lib.rs": "",
        "apps/api/Cargo.toml": package("api", "orbic", '[package.metadata.orbic.server]\nbin = "api"\n'
                                       "[package.metadata.hyve]\nserver-port = %d\n" % port),
        "apps/api/src/lib.rs": "",
        "apps/billing/Cargo.toml": package("billing", "orbic",
                                           '[package.metadata.orbic.server]\nbin = "billing"\n'
                                           "[package.metadata.hyve]\nserver-port = %d\n" % (port + 1)),
        "apps/billing/src/lib.rs": "",
        "apps/web/Cargo.toml": package("web", "serge", "[package.metadata.serge]\nweb = true\n"
                                       "desktop = false\n[package.metadata.hyve]\ndev-port = %d\n"
                                       % (port + 2)),
        "apps/web/src/lib.rs": "",
    })
    os.makedirs(os.path.join(root, ".fake"), exist_ok=True)
    bin = os.path.join(root, ".bin")
    os.makedirs(bin, exist_ok=True)
    for tool in ["hyve-orbic", "hyve-serge"]:
        with open(os.path.join(bin, tool), "w") as f:
            f.write(dev_screen.FAKE)
        os.chmod(os.path.join(bin, tool), 0o755)
    held = holding(port)
    try:
        d = Dev(hyve, root, bin, cols=80)
        d.wait("hyve ready in")
        shown = d.shown()
        text = said(shown)
        rows = shown.splitlines()
        at = [i for i, row in enumerate(rows) if f"{port} is taken;" in row]
        check(at and f"api moves to {port + 1} for this session" in rows[at[0]]
              and f"(`lsof -nP -iTCP:{port} -sTCP:LISTEN` shows who)" in rows[at[0] + 1],
              "the move on one row of 80 columns, the command whole on the next", shown)
        check(f"billing's server-port {port + 1} is api's port; billing moves to {port + 2} "
              "for this session" in text, "billing's port is where api was moved", shown)
        check(f"web's dev-port {port + 2} is billing's port; web uses {port + 3}" in text,
              "web's port is where billing was moved", shown)
        check("both declare" not in text, "nobody declared a port twice", shown)
        d.keys("q")
        check(d.end() == 0, "q", d.shown())
    finally:
        held.close()


def case_busy(hyve, work):
    """`APP_ADDR` on every address, where someone else listens with a queue
    of one and takes nothing: hyve's own looks fill that queue, and on
    macOS the next connection is reset. That one is not the server, whose
    own start fails because the address is taken."""
    web, api = free_port(), free_port()
    root = os.path.join(work, "busy", "notes")
    bin = fixture(root, web, api)
    manifest = os.path.join(root, "apps/api/Cargo.toml")
    with open(manifest) as f:
        text = f.read()
    with open(manifest, "w") as f:
        f.write(text.replace("[package.metadata.hyve]\nserver-port = %d\n" % api, ""))
    inuse = os.path.join(root, ".fake", "orbic-addrinuse")
    open(inuse, "w").close()
    stranger = socket.socket()
    try:
        stranger.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        stranger.bind(("0.0.0.0", api))
        stranger.listen(1)
        d = Dev(hyve, root, bin, env={"APP_ADDR": "0.0.0.0:%d" % api})
        # A reset that came at the wrong moment gave a ✓ in about one start
        # of three: four starts in a row, the first and three after `r`.
        mark = 0
        for n in range(1, 5):
            if n > 1:
                mark = len(d.text())
                d.keys("r")
            d.wait("help:", after=mark)
            d.pump(0.5)
            part = d.text()[mark:]
            check("and something listens there already" in part,
                  f"start {n}: the plan finds someone there", d.shown())
            check("Server running" not in part and "Server restarted" not in part,
                  f"start {n}: no ✓ for someone else's server", d.shown())
            check(f"0.0.0.0:{api} is taken: `lsof" in part, f"start {n}: the help", d.shown())
        # The user frees the address and saves: the server is asked as usual.
        stranger.close()
        os.remove(inuse)
        mark = len(d.text())
        touch(os.path.join(root, "apps/api/src/lib.rs"))
        d.wait(f"Server running on http://127.0.0.1:{api}", after=mark)
        d.keys("q")
        check(d.end() == 0, "q", d.shown())
    finally:
        stranger.close()


def case_gutter(hyve, work):
    web, api = free_port(), free_port()
    root = os.path.join(work, "gutter", "notes")
    bin = fixture(root, web, api)
    manifest = os.path.join(root, "apps/api/Cargo.toml")
    with open(manifest) as f:
        short = f.read()
    with open(manifest, "w") as f:
        f.write(short.replace('"api"', '"backend"'))
    # The first lockfile step warns, then takes its time: the warning is
    # drawn before the layout, in the gutter `backend` will need.
    open(os.path.join(root, ".fake", "cargo-slow"), "w").close()
    d = Dev(hyve, root, bin, env={"CARGO": dev_screen.cargo_shim(work)})
    d.wait("hyve ready in")
    d.pump(0.5)
    shown = d.shown()
    check("spurious network error" in shown and re.search(r"^ backend │ ", shown, re.M),
          "the warning and backend's lines are there", shown)
    check(len(dev_screen.bars(shown)) == 1, "one column of bars at the start", shown)
    # `r` into a shorter label keeps the gutter.
    os.remove(os.path.join(root, ".fake", "cargo-slow"))
    with open(manifest, "w") as f:
        f.write(short)
    mark = len(d.text())
    d.keys("r")
    d.wait("hyve ready in", after=mark)
    d.pump(0.5)
    shown = d.shown()
    check(re.search(r"^ api +│ ", shown, re.M), "api's lines are there", shown)
    check(len(dev_screen.bars(shown)) == 1, "one column of bars after r", shown)
    d.keys("q")
    check(d.end() == 0, "q", d.shown())


class Shell:
    """An interactive shell in a terminal, which runs `hyve dev` as a job."""

    def __init__(self, shell, cwd, bin):
        import pty
        self.raw = b""
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            os.chdir(cwd)
            env = dict(os.environ, TERM="xterm-256color", PS1="SH$ ", PROMPT="SH$ ",
                       PATH=bin + ":" + os.environ.get("PATH", ""), CARGO_NET_OFFLINE="true",
                       CARGO_TARGET_DIR=os.path.join(cwd, "target"),
                       BASH_SILENCE_DEPRECATION_WARNING="1")
            for k in ["NO_COLOR", "CI", "APP_ADDR"]:
                env.pop(k, None)
            # A server address the caller's environment has (a CI runner sets
            # some) would be one more server to the stand-ins.
            for k in [k for k in env if k.endswith("_ADDR")]:
                env.pop(k, None)
            argv = ["bash", "--norc", "--noprofile", "-i"] if shell.endswith("bash") \
                else ["zsh", "-f", "-i"]
            os.execve(shell, argv, env)

    def pump(self, seconds):
        until = time.time() + seconds
        while time.time() < until:
            ready, _, _ = select.select([self.fd], [], [], max(0.0, until - time.time()))
            if ready:
                try:
                    chunk = os.read(self.fd, 65536)
                except OSError:
                    return
                if not chunk:
                    return
                self.raw += chunk

    def text(self):
        return re.sub(r"\x1b\[[0-9;?]*[A-Za-z]", "", self.raw.decode("utf-8", "replace"))

    def wait(self, needle, timeout=30, after=0):
        deadline = time.time() + timeout
        while time.time() < deadline:
            if needle in self.text()[after:]:
                return True
            self.pump(0.1)
        return False

    def send(self, text, settle=0.3):
        os.write(self.fd, text.encode())
        self.pump(settle)

    def job(self):
        """The `hyve` the shell runs."""
        out = subprocess.run(["pgrep", "-P", str(self.pid)], capture_output=True, text=True,
                             timeout=10).stdout.split()
        return int(out[0]) if out else None

    def close(self):
        try:
            os.kill(self.pid, signal.SIGKILL)
            os.waitpid(self.pid, 0)
        except (ProcessLookupError, ChildProcessError):
            pass


def state(pid):
    return subprocess.run(["ps", "-o", "stat=", "-p", str(pid)], capture_output=True, text=True,
                          timeout=10).stdout.strip()


def alive(pid):
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False


def gone_within(pid, seconds):
    deadline = time.time() + seconds
    while time.time() < deadline:
        if not alive(pid):
            return True
        time.sleep(0.1)
    return False


def case_jobs(hyve, work):
    shells = [s for s in ["/bin/bash", "/bin/zsh"] if os.path.exists(s)]
    for shell in shells:
        for then in ["fg", "bg"]:
            web, api = free_port(), free_port()
            root = os.path.join(work, f"jobs-{os.path.basename(shell)}-{then}", "notes")
            bin = fixture(root, web, api)
            sh = Shell(shell, root, bin)
            hyve_pid = None
            try:
                sh.pump(1)
                sh.send(hyve + " dev --no-install\n")
                check(sh.wait("hyve ready in"), "ready", sh.text()[-2000:])
                hyve_pid = sh.job()
                what = f"{os.path.basename(shell)}, Ctrl-Z then {then}"
                mark = len(sh.text())
                sh.send("\x1a")
                check(sh.wait("uspended" if "zsh" in shell else "Stopped", 5, mark),
                      f"{what}: stopped", sh.text()[-2000:])
                sh.pump(0.5)
                if then == "bg":
                    sh.send("bg\n", 2.0)
                    check("T" not in state(hyve_pid) and answers(web),
                          f"{what}: hyve runs on in the background, not {state(hyve_pid)}",
                          sh.text()[-2000:])
                mark = len(sh.text())
                sh.send("fg\n", 1.5)
                sh.send("u", 1.0)
                check(f"Page   http://127.0.0.1:{web}/" in sh.text()[mark:],
                      f"{what}, fg: u works", sh.text()[-2000:])
                sh.send("q")
                check(gone_within(hyve_pid, 10), f"{what}, fg: q ends hyve", sh.text()[-2000:])
            finally:
                if hyve_pid and alive(hyve_pid):
                    os.kill(hyve_pid, signal.SIGCONT)
                    os.kill(hyve_pid, signal.SIGKILL)
                sh.close()


def slow_cargo(work):
    """Cargo, whose lockfile step hangs while `.fake/cargo-hangs` is there,
    as a resolve on a slow network does."""
    real = os.environ.get("CARGO") or shutil.which("cargo")
    shim = os.path.join(work, "cargo-hangs")
    with open(shim, "w") as f:
        f.write('#!/bin/sh\n'
                'if [ "$1" = generate-lockfile ] && [ -e .fake/cargo-hangs ]; then\n'
                '  echo "    Updating crates.io index" >&2\n'
                '  exec sleep 20\n'
                'fi\n'
                'exec "%s" "$@"\n' % real)
    os.chmod(shim, 0o755)
    return shim


def case_lock(hyve, work):
    cargo = slow_cargo(work)
    for key, code in [("\x03", 130), ("q", 0)]:
        root = os.path.join(work, "lock-%d" % code, "notes")
        bin = fixture(root, free_port(), free_port())
        open(os.path.join(root, ".fake", "cargo-hangs"), "w").close()
        d = Dev(hyve, root, bin, env={"CARGO": cargo})
        d.wait("crates.io index")
        d.pump(0.5)
        started = time.time()
        d.keys(key)
        got = d.end(timeout=5)
        shown = d.shown()
        check(got == code and time.time() - started < 3,
              f"{key!r} in the lockfile step exits {code} at once, not {got}", shown)
        check("stopped · up" in shown and "could not resolve" not in shown,
              f"{key!r} in the lockfile step stops", shown)
        check(not os.path.exists(os.path.join(root, "Cargo.lock")), "no lockfile", shown)


def case_restart(hyve, work):
    web, api = free_port(), free_port()
    root = os.path.join(work, "restart", "notes")
    bin = fixture(root, web, api)
    manifest = os.path.join(root, "apps/api/Cargo.toml")
    with open(manifest) as f:
        good = f.read()
    d = Dev(hyve, root, bin)
    d.wait("hyve ready in")
    # A manifest in the middle of an edit: r stops nothing.
    with open(manifest, "a") as f:
        f.write("[dependencies.serde\n")
    mark = len(d.text())
    d.keys("r")
    d.wait("press r again", after=mark)
    d.pump(0.5)
    shown = d.shown()
    check(d.status is None and "stopping" not in d.text()[mark:], "r stops nothing", shown)
    check("✗" in d.text()[mark:], "the error is a ✗ line", shown)
    check("inside a Cargo workspace" not in d.text()[mark:],
          "no help for a workspace that is not there", shown)
    check(answers(web) and answers(api), "the stages still answer", shown)
    with open(manifest, "w") as f:
        f.write(good)
    mark = len(d.text())
    d.keys("r")
    d.wait("hyve ready in", after=mark)

    # A restart that fails after the stop (its tool is another version
    # now) waits, and a save starts it again once the tool is back.
    serge = os.path.join(bin, "hyve-serge")
    with open(serge) as f:
        real = f.read()
    with open(serge, "w") as f:
        f.write('#!/bin/sh\nprintf "0.9.0\\ndev\\n"\n')
    mark = len(d.text())
    d.keys("r")
    d.wait("fix it and save, or press r", after=mark)
    d.pump(0.5)
    check(d.status is None and "but this workspace uses serge" in d.text()[mark:],
          "a restart that cannot start says why and waits", d.shown())
    mark = len(d.text())
    d.keys("u")
    d.wait("nothing answers yet", after=mark)
    with open(serge, "w") as f:
        f.write(real)
    mark = len(d.text())
    touch(os.path.join(root, "apps/web/src/lib.rs"))
    d.wait("hyve ready in", after=mark)
    d.keys("q")
    check(d.end() == 0, "q", d.shown())


def case_finish(hyve, work):
    root = os.path.join(work, "finish", "notes")
    bin = fixture(root, free_port(), free_port())
    open(os.path.join(root, ".fake", "serge-flood"), "w").close()
    d = Dev(hyve, root, bin)
    d.wait("hyve ready in")
    # Nothing reads the terminal from now on: the flood fills it, and the
    # last lines wait for it after q.
    time.sleep(2)
    os.write(d.fd, b"q")
    time.sleep(1.5)
    os.kill(d.pid, signal.SIGTERM)
    deadline, status = time.time() + 3, None
    while time.time() < deadline and status is None:
        pid, raw = os.waitpid(d.pid, os.WNOHANG)
        if pid:
            status = d.status = os.waitstatus_to_exitcode(raw)
        time.sleep(0.05)
    check(status == 143, f"SIGTERM ends a stuck closing at once with 143, not {status}", "")
    mode = d.modes()
    check(mode & termios.ICANON and mode & termios.ECHO, "the terminal is restored", oct(mode))


def case_hangup(hyve, work):
    root = os.path.join(work, "hangup", "notes")
    bin = fixture(root, free_port(), free_port())
    d = Dev(hyve, root, bin)
    d.wait("hyve ready in")
    os.close(d.fd)
    deadline = time.time() + 8
    while time.time() < deadline and d.status is None:
        pid, raw = os.waitpid(d.pid, os.WNOHANG)
        if pid:
            d.status = os.waitstatus_to_exitcode(raw)
        time.sleep(0.05)
    check(d.status == 129, f"a closed terminal ends hyve with 129, not {d.status}", "")
    deadline = time.time() + 5
    while time.time() < deadline and log_of(root).count("saw EOF") < 2:
        time.sleep(0.1)
    check(log_of(root).count("saw EOF") == 2, "the stages stop with it", log_of(root))


def case_stubborn(hyve, work):
    for key in ["r", "q"]:
        root = os.path.join(work, "stubborn-" + key, "notes")
        bin = fixture(root, free_port(), free_port())
        open(os.path.join(root, ".fake", "serge-stubborn"), "w").close()
        d = Dev(hyve, root, bin)
        d.wait("hyve ready in")
        mark = len(d.text())
        d.keys(key)
        d.wait("stopping", after=mark)
        d.pump(0.5)
        started = time.time()
        os.kill(d.pid, signal.SIGTERM)
        got = d.end(timeout=4)
        shown = d.shown()
        check(got == 143 and time.time() - started < 2,
              f"SIGTERM while {key!r} waits for a stuck stage exits 143 at once, not {got}",
              shown)
        check("did not stop when asked" in d.text()[mark:],
              f"{key!r}: the stuck stage is killed and said", shown)
        mode = d.modes()
        check(mode & termios.ICANON and mode & termios.ECHO,
              f"{key!r}: the terminal is restored", oct(mode))


CASES = {
    "api": case_api,
    "labels": case_labels,
    "ports": case_ports,
    "busy": case_busy,
    "gutter": case_gutter,
    "jobs": case_jobs,
    "lock": case_lock,
    "restart": case_restart,
    "finish": case_finish,
    "hangup": case_hangup,
    "stubborn": case_stubborn,
}


def main(hyve, names):
    work = tempfile.mkdtemp(prefix="hyve-dev-session-")
    try:
        for name in names or CASES:
            CASES[name](hyve, work)
            print(f"dev session: {name} ok")
        print("dev session: ok")
    finally:
        for d in dev_screen.LIVE:
            d.kill()
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main(os.path.abspath(sys.argv[1]), sys.argv[2:])
