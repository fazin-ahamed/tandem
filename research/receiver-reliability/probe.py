# SPDX-License-Identifier: AGPL-3.0-only
"""Compare Linux CLIs in disposable homes, with a new process per callback."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing, contextmanager
import hashlib
import json
import os
from pathlib import Path
import random
import sqlite3
import subprocess
import tempfile
import time
import uuid


@contextmanager
def journal(binary):
    with tempfile.TemporaryDirectory() as tmp:
        home = Path(tmp)
        state = home / "state"
        folder = home / "project"
        folder.mkdir()
        env = {"HOME": tmp, "PATH": os.defpath, "TANDEM_HOME": str(home / "data")}
        flags = dict(cwd=tmp, capture_output=True, timeout=8, env=env)
        subprocess.run([binary, "--state", state, "add", folder], check=True, **flags)

        def send(body, executable=binary):
            result = subprocess.run([executable, "--state", state, "hook", "pi"],
                                    input=body, **flags)
            assert not result.stderr and not result.stdout
            return result.returncode

        with closing(sqlite3.connect(state / "recorder.sqlite3", isolation_level=None)) as db:
            yield db, folder, state, send


def endpoints(folder, task):
    now = time.time_ns() // 1_000_000 - 5

    def uid(kind):
        return str(uuid.uuid5(uuid.NAMESPACE_OID, f"receiver-probe:{task}:{kind}"))

    base = dict(session_id=task, cwd=str(folder), tandem_turn=uid("turn"))
    return now, {
        letter: json.dumps(dict(base, event=event, tandem_receipt=uid(event),
                                  tandem_at_ms=now + delta)).encode()
        for letter, event, delta in (("S", "start", -700), ("E", "stop", 0))
    }


def inspect(db):
    rows = db.execute("""SELECT event_type, occurred_at_ms, json_extract(body,'$.run_id')
                         FROM events ORDER BY seq""").fetchall()
    assert all(r[0] in ("agent.run.start", "agent.run.end") and r[2] for r in rows)
    starts = {run: t for event, t, run in rows if event == "agent.run.start"}
    ends = {run: t for event, t, run in rows if event == "agent.run.end"}
    assert len(starts) + len(ends) == len(rows)
    assert all(t - starts[run] == 700 for run, t in ends.items())
    shadow = {}
    if db.execute("PRAGMA user_version").fetchone()[0] >= 14:
        shadow = dict(db.execute(
            "SELECT turn,stop_ms-start_ms FROM machine_turns WHERE disposition='shadow'"))
    assert all(ms == 700 for ms in shadow.values())
    assert shadow.keys() <= starts.keys() and not (shadow.keys() & ends.keys())
    return [r[1] for r in rows], len(ends), len(shadow)


CODES = {
    "SEE": [0, 0, 2], "SSE": [0, 2, 0], "SES": [0, 0, 2], "SE": [0, 0],
    "ESE": [4, 0, 5], "EES": [4, 4, 0], "ESS": [4, 0, 2],
}
RELEASE_CODES = {**CODES, "ESE": [3, 0, 2], "EES": [3, 2, 0], "ESS": [3, 0, 2]}


def trial(binary, order, fault, release):
    with journal(binary) as (db, folder, state, send):
        now, bodies = endpoints(folder, order)
        codes = []
        if fault == "lock":
            db.execute("BEGIN IMMEDIATE")
            codes.append(send(bodies["E"]))
            db.execute("ROLLBACK")
            assert (state / "hook-loss").exists()
        if fault == "abort":
            db.execute("""CREATE TRIGGER fail BEFORE INSERT ON events
                          BEGIN SELECT RAISE(ABORT, 'injected'); END""")
            codes.append(send(bodies["S"]))
            db.execute("DROP TRIGGER fail")
            assert db.execute("SELECT count(*) FROM receipts").fetchone()[0] == 0
        codes.extend(send(bodies[c]) for c in order)
        timestamps, ordinary, shadow = inspect(db)
        result = dict(order=order, fault=fault, codes=codes, ordinary=ordinary, shadow=shadow)
        print(json.dumps(result), flush=True)
        expected = (RELEASE_CODES if release else CODES)[order]
        assert codes == ([1] if fault else []) + expected
        assert [t - now for t in timestamps] == ([-700] if order[0] == "E" else [-700, 0])
        assert shadow == int(order[0] == "E" and not release)


def stress(binary, n, release):
    with journal(binary) as (db, folder, _, send):
        orders = ["SE", "ES"] * (n // 2)
        random.Random(20261228).shuffle(orders)
        for i, order in enumerate(orders):
            _, bodies = endpoints(folder, str(i))
            for c in order:
                assert send(bodies[c]) in (0, 3, 4)
        timestamps, ordinary, shadow = inspect(db)
        print(json.dumps(dict(turns=n, ordinary=ordinary, shadow=shadow)))
        assert len(timestamps) == 3 * n // 2
        assert ordinary == n // 2 and shadow == (0 if release else n // 2)


def race(binary):
    with journal(binary) as (db, folder, _, send):
        _, bodies = endpoints(folder, "race")
        with ThreadPoolExecutor(max_workers=8) as pool:
            codes = list(pool.map(send, [bodies[c] for c in "ESSESEES"]))
        _, ordinary, shadow = inspect(db)
        assert ordinary + shadow == 1 and not set(codes) - {0, 2, 4, 5}
        assert db.execute("SELECT count(*) FROM receipts").fetchone()[0] == 2
        print(json.dumps(dict(concurrent=len(codes), pairs=ordinary + shadow)))


def upgrade(release, candidate):
    with journal(release) as (db, folder, _, send):
        _, bodies = endpoints(folder, "upgrade")
        assert send(bodies["E"]) == 3 and send(bodies["S"]) == 0
        assert db.execute("PRAGMA user_version").fetchone()[0] == 13
        assert send(bodies["E"], candidate) == 3
        assert db.execute("PRAGMA user_version").fetchone()[0] == 14
        assert inspect(db)[1:] == (0, 0)
        home = str(folder.parent)
        doctor = subprocess.run([candidate, "--state", folder.parent / "state",
                                 "doctor", "--sources-json"], env={
                                     "HOME": home, "PATH": os.defpath, "TANDEM_HOME": home + "/data"
                                 }, cwd=home, capture_output=True, check=True, timeout=8)
        assert isinstance(json.loads(doctor.stdout), dict)
        # The previous binary can still write a new receipt on the upgraded DB.
        _, new = endpoints(folder, "older")
        assert send(new["S"]) == 0 and send(new["E"]) == 0
        print(json.dumps(dict(migration="13 to 14", replay="legacy unknown", rollback="read/write")))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--release", type=Path, help="Verified v3.0.0-beta.24 executable")
    parser.add_argument("--stress", type=int, default=0, help="Even number of synthetic turns")
    args = parser.parse_args()
    assert args.stress >= 0 and args.stress % 2 == 0
    for path, release in ((args.release, True), (args.candidate, False)):
        if path is None:
            continue
        binary = path.resolve()
        print(json.dumps({"sha256": hashlib.sha256(binary.read_bytes()).hexdigest(),
                          "version": subprocess.check_output([binary, "--version"], text=True).strip()}))
        for order in CODES:
            trial(binary, order, "abort" if order == "SE" else None, release)
        trial(binary, "ESE", "lock", release)
        if args.stress:
            stress(binary, args.stress, release)
    race(args.candidate.resolve())
    if args.release:
        upgrade(args.release.resolve(), args.candidate.resolve())
