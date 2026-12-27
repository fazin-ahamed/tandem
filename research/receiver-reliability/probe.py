# SPDX-License-Identifier: AGPL-3.0-only
"""Exercise the actual CLI, with a new process per callback and no setup or uploads."""
import argparse
from contextlib import closing
import hashlib
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile
import time
import uuid


def trial(binary, order, fault=None):
    with tempfile.TemporaryDirectory() as tmp:
        home = Path(tmp)
        state = home / "state"
        folder = home / "project"
        folder.mkdir()
        env = {"HOME": tmp, "PATH": os.defpath, "TANDEM_HOME": str(home / "data")}
        args = [binary, "--state", state]
        subprocess.run([*args, "add", folder], cwd=tmp, env=env, check=True, capture_output=True)
        db = sqlite3.connect(state / "recorder.sqlite3", isolation_level=None)
        with closing(db):
            now = time.time_ns() // 1_000_000 - 5
            base = dict(session_id="test", cwd=str(folder), tandem_turn=str(uuid.uuid4()))
            start, stop = [
                json.dumps(dict(base, event=event, tandem_receipt=str(uuid.uuid4()),
                                tandem_at_ms=now + delta)).encode()
                for event, delta in (("start", -700), ("stop", 0))
            ]

            def deliver(body):
                result = subprocess.run([*args, "hook", "pi"], input=body, env=env,
                                        cwd=tmp, capture_output=True, timeout=8)
                assert not result.stderr and not result.stdout
                return result.returncode

            codes = []
            if fault == "lock":
                db.execute("BEGIN IMMEDIATE")
                codes.append(deliver(stop))
                db.execute("ROLLBACK")
                assert (state / "hook-loss").exists()
            if fault == "abort":
                db.execute("""CREATE TRIGGER fail BEFORE INSERT ON events
                              BEGIN SELECT RAISE(ABORT, 'injected'); END""")
                codes.append(deliver(start))
                db.execute("DROP TRIGGER fail")
                assert db.execute("SELECT count(*) FROM receipts").fetchone()[0] == 0
            codes.extend(deliver(start if c == "S" else stop) for c in order)
            rows = db.execute("""SELECT event_type, occurred_at_ms,
                                json_extract(body,'$.run_id') FROM events ORDER BY seq""").fetchall()
            journal = [r[1] - now for r in rows]
            assert all(row[0].startswith("agent.run.") for row in rows)
            if len(rows) == 2:
                assert rows[0][2] == rows[1][2] and rows[0][2]
            shadow = []
            if db.execute("PRAGMA user_version").fetchone()[0] >= 14:
                shadow = [r[0] for r in db.execute(
                    "SELECT stop_ms-start_ms FROM machine_turns WHERE disposition='shadow'")]
        return dict(order=order, fault=fault, codes=codes, journal=journal, shadow=shadow)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
    binary = args.binary.resolve()
    print(json.dumps({"sha256": hashlib.sha256(binary.read_bytes()).hexdigest(),
                      "version": subprocess.check_output([binary, "--version"], text=True).strip()}))
    for order, fault in [("SEE", None), ("ESE", None), ("EES", None), ("SSE", None),
                         ("SES", None), ("ESS", None), ("ESE", "lock"), ("SE", "abort")]:
        result = trial(binary, order, fault)
        print(json.dumps(result), flush=True)
        assert result["journal"] == ([-700] if order[0] == "E" else [-700, 0])
        if fault:
            assert result["codes"][0] == 1
