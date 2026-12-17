#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Which recorder talks to which server.

Runs real binaries against a real PostgreSQL and prints one row per pairing: what the recorder said, what the
server stored, and whether anything was lost. The release order depends on the last row: a new recorder against
an old server must fail where a person can see it, keep its events, and deliver them once the server catches up.

    python3 -I scripts/compat_matrix.py --old-server A --old-recorder B --new-server C --new-recorder D \
        --admin-url postgres://postgres:test@localhost:55437/postgres

Needs `docker` only through --psql (a command that runs psql, e.g. "docker exec -i tandem-audit-db psql -U postgres").
Nothing here reads a person's data: the events are made up, in a throwaway HOME and database.
"""

import argparse
import json
import os
import shlex
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


class Server:
    def __init__(self, binary, database_url, port):
        self.binary, self.url, self.port = binary, database_url, port
        self.origin = f"http://127.0.0.1:{port}"
        self.proc = None

    def env(self):
        return {**os.environ, "DATABASE_URL": self.url, "RUST_LOG": "warn"}

    def migrate(self):
        subprocess.run([self.binary, "migrate"], env=self.env(), check=True, capture_output=True)

    def start(self):
        self.proc = subprocess.Popen(
            [self.binary, "serve", "--origin", self.origin, "--listen", f"127.0.0.1:{self.port}"],
            env=self.env(),
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        for _ in range(100):
            try:
                urllib.request.urlopen(f"{self.origin}/api/v1/auth/methods", timeout=1).read()
                return
            except Exception:
                time.sleep(0.1)
        raise SystemExit("the server did not start")

    def stop(self):
        if self.proc:
            self.proc.terminate()
            self.proc.wait(10)
            self.proc = None

    def invite(self, handle):
        out = subprocess.run([self.binary, "invite", handle], env=self.env(), check=True, capture_output=True, text=True)
        return out.stdout.split()[-1]

    def pairing_code(self, handle):
        request = urllib.request.Request(
            f"{self.origin}/api/v1/auth/login",
            data=json.dumps({"code": self.invite(handle)}).encode(),
            headers={"content-type": "application/json", "origin": self.origin},
        )
        cookie = urllib.request.urlopen(request).headers["set-cookie"].split(";")[0]
        request = urllib.request.Request(
            f"{self.origin}/api/v1/devices/pairing-codes",
            data=json.dumps({"label": "compat laptop"}).encode(),
            headers={"content-type": "application/json", "origin": self.origin, "cookie": cookie},
        )
        return json.load(urllib.request.urlopen(request))["code"]


class Recorder:
    def __init__(self, binary, home):
        self.binary, self.home = binary, Path(home)
        self.project = self.home / "proj"
        self.project.mkdir(parents=True)
        subprocess.run(["git", "init", "-q", str(self.project)], check=True)
        (self.project / "a.py").write_text("print(1)\n")
        self.env = {
            **os.environ,
            "HOME": str(home),
            "XDG_STATE_HOME": f"{home}/.state",
            "XDG_DATA_HOME": f"{home}/.local/share",
            "XDG_CONFIG_HOME": f"{home}/.config",
            "TANDEM_STATE": f"{home}/state",
        }

    def run(self, *args, stdin=None):
        return subprocess.run([self.binary, *args], env=self.env, input=stdin, capture_output=True, text=True, cwd=self.project)

    def hook(self, event, **extra):
        payload = {"hook_event_name": event, "session_id": "s1", "cwd": str(self.project), **extra}
        return self.run("hook", "claude", stdin=json.dumps(payload))

    def session(self):
        """An agent edits a file twice and runs the tests between and after."""
        path = self.project / "a.py"
        self.hook("UserPromptSubmit", prompt="go")
        for call, text in (("t1", "print(2)\n"), ("t3", "print(3)\n")):
            path.write_text(text)
            edit = dict(tool_name="Edit", tool_use_id=call, tool_input={"file_path": str(path), "new_string": "x"}, tool_response={})
            self.hook("PreToolUse", **edit)
            self.hook("PostToolUse", **edit)
            if call == "t1":
                shell = dict(tool_name="Bash", tool_use_id="t2", tool_input={"command": "cargo test"})
                self.hook("PreToolUse", **shell)
                self.hook("PostToolUse", **shell)
        shell = dict(tool_name="Bash", tool_use_id="t4", tool_input={"command": "cargo test"})
        self.hook("PreToolUse", **shell)
        self.hook("PostToolUse", **shell)
        self.hook("Stop")

    def waiting(self):
        for line in self.run("status").stdout.splitlines():
            if line.strip().startswith("waiting"):
                return line.split("waiting", 1)[1].strip()
        return "?"


def count(psql, database):
    out = subprocess.run(
        shlex.split(psql) + ["-d", database, "-tA", "-c", "SELECT count(*), count(DISTINCT event_id) FROM events"],
        capture_output=True, text=True, check=True,
    ).stdout.strip()
    total, distinct = out.split("|")
    return int(total), int(distinct)


def database(psql, name):
    for sql in (f"DROP DATABASE IF EXISTS {name}", f"CREATE DATABASE {name}"):
        subprocess.run(shlex.split(psql) + ["-c", sql], check=True, capture_output=True)
    return name


def case(args, label, recorder_bin, server_bin, upgrade_bin=None):
    name = "compat_" + "".join(c if c.isalnum() else "_" for c in label.lower())[:40]
    database(args.psql, name)
    url = args.admin_url.rsplit("/", 1)[0] + "/" + name
    server = Server(server_bin, url, free_port())
    row = {"case": label}
    with tempfile.TemporaryDirectory() as home:
        try:
            server.migrate()
            server.start()
            recorder = Recorder(recorder_bin, home)
            recorder.run("setup", "--yes", "--offline")
            paired = recorder.run("pair", server.pairing_code("compat"), "--server", server.origin)
            row["pair"] = "ok" if paired.returncode == 0 else f"FAILED: {paired.stderr.strip()[:90]}"
            recorder.session()
            row["recorded"] = recorder.waiting()
            sync = recorder.run("sync")
            time.sleep(1)
            row["sync_exit"] = sync.returncode
            row["sync_said"] = (sync.stdout + sync.stderr).strip().replace("\n", " | ")[:140]
            row["waiting_after"] = recorder.waiting()
            row["status_says"] = [l.strip() for l in recorder.run("status").stdout.splitlines() if l.strip().startswith(("held", "warning"))]
            row["server_events"], row["distinct"] = count(args.psql, name)
            if upgrade_bin:
                server.stop()
                server = Server(upgrade_bin, url, server.port)
                server.migrate()
                server.start()
                again = recorder.run("sync")
                time.sleep(1)
                row["after_upgrade_sync_exit"] = again.returncode
                row["after_upgrade_waiting"] = recorder.waiting()
                row["after_upgrade_events"], row["after_upgrade_distinct"] = count(args.psql, name)
                recorder.run("sync")
                row["resync_events"] = count(args.psql, name)[0]
        finally:
            server.stop()
    return row


def offline_case(args, label, recorder_bin, server_bin):
    """The server is down while the recorder works: nothing is lost, the failure is visible, and it recovers."""
    name = "compat_" + "".join(c if c.isalnum() else "_" for c in label.lower())[:40]
    database(args.psql, name)
    url = args.admin_url.rsplit("/", 1)[0] + "/" + name
    server = Server(server_bin, url, free_port())
    row = {"case": label}
    with tempfile.TemporaryDirectory() as home:
        try:
            server.migrate()
            server.start()
            recorder = Recorder(recorder_bin, home)
            recorder.run("setup", "--yes", "--offline")
            recorder.run("pair", server.pairing_code("compat"), "--server", server.origin)
            server.stop()
            recorder.session()
            down = recorder.run("sync")
            row["while_down_exit"] = down.returncode
            row["while_down_said"] = (down.stdout + down.stderr).strip().replace("\n", " | ")[:140]
            row["while_down_waiting"] = recorder.waiting()
            row["while_down_status"] = [l.strip() for l in recorder.run("status").stdout.splitlines() if "problem" in l or "trouble" in l or "could not" in l or "unreachable" in l or "reach" in l]
            server.start()
            up = recorder.run("sync")
            time.sleep(1)
            row["after_return_exit"] = up.returncode
            row["after_return_waiting"] = recorder.waiting()
            row["server_events"], row["distinct"] = count(args.psql, name)
        finally:
            server.stop()
    return row


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--old-server", required=True)
    p.add_argument("--old-recorder", required=True)
    p.add_argument("--new-server", required=True)
    p.add_argument("--new-recorder", required=True)
    p.add_argument("--admin-url", required=True)
    p.add_argument("--psql", default="docker exec -i tandem-audit-db psql -U postgres")
    args = p.parse_args()
    rows = [
        case(args, "old recorder to old server", args.old_recorder, args.old_server),
        case(args, "old recorder to new server", args.old_recorder, args.new_server),
        case(args, "new recorder to new server", args.new_recorder, args.new_server),
        case(args, "new recorder to old server then upgrade", args.new_recorder, args.old_server, args.new_server),
        offline_case(args, "server down while recording", args.new_recorder, args.new_server),
    ]
    for row in rows:
        print(json.dumps(row, indent=1))
    return 0


if __name__ == "__main__":
    sys.exit(main())
