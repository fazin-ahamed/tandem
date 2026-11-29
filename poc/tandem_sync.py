# SPDX-License-Identifier: AGPL-3.0-only
"""Opt-in upload of a revisioned daily timeline with local project IDs mapped explicitly."""

from base64 import urlsafe_b64encode
from collections import defaultdict
from contextlib import closing
from hashlib import sha256
from hmac import digest
from http.client import HTTPException
import json
from random import uniform
import re
import sqlite3
import threading
from urllib.error import HTTPError, URLError
from urllib.parse import urlsplit
from urllib.request import HTTPRedirectHandler, ProxyHandler, Request, build_opener

DAY = 86_400
RETENTION = 30 * DAY
MAX_RUNS = 200  # the most runs one claim takes, as the server enforces
MAX_LOOPS, MAX_LOOP_RUNS = 50, 40  # the same for problem loops
MAX_CLAIMS_BODY = 256 * 1024
KEY = re.compile(r"[A-Za-z0-9_-]{43}")
PROJECT_ID = re.compile(r"[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}")
STATUS_SCHEMA = "CREATE TABLE IF NOT EXISTS sync_status (id INTEGER PRIMARY KEY CHECK (id=1), outcome TEXT NOT NULL, last_upload INTEGER)"
SCHEMA = (
    "CREATE TABLE IF NOT EXISTS sync_config (id INTEGER PRIMARY KEY CHECK (id=1), origin TEXT, token TEXT, mapping TEXT, not_before INTEGER NOT NULL DEFAULT 0)",
    "CREATE TABLE IF NOT EXISTS sync_outbox (day INTEGER PRIMARY KEY, revision INTEGER, payload TEXT, sent INTEGER)",
)


class SyncError(Exception):
    def __init__(self, message, outcome="retry"):
        super().__init__(message)
        self.outcome = outcome


def validate_origin(origin):
    if not isinstance(origin, str) or len(origin) > 300 or re.search(r"[^\x21-\x7e]|\\", origin):
        raise ValueError("Use the server's HTTPS address or a loopback test address.")
    parsed = urlsplit(origin)
    if (not parsed.hostname or parsed.port == 0 or parsed.username is not None or parsed.password is not None
            or origin != f"{parsed.scheme}://{parsed.netloc}"
            or not (parsed.scheme == "https" or parsed.scheme == "http" and parsed.hostname == "127.0.0.1")):
        raise ValueError("Use the server's HTTPS address or a loopback test address.")


def configure(db, origin, token, mapping, not_before=0, *, require_unpaired=False):
    validate_origin(origin)
    if not KEY.fullmatch(token) or not mapping or any(not PROJECT_ID.fullmatch(value) for value in mapping.values()):
        raise ValueError("invalid device key or project mapping")
    with db:
        db.execute("BEGIN IMMEDIATE")
        for statement in SCHEMA:
            db.execute(statement)
        db.execute(STATUS_SCHEMA)
        if "not_before" not in {row[1] for row in db.execute("PRAGMA table_info(sync_config)")}:
            db.execute("ALTER TABLE sync_config ADD COLUMN not_before INTEGER NOT NULL DEFAULT 0")
        previous = db.execute("SELECT origin, token, not_before FROM sync_config WHERE id=1").fetchone()
        if require_unpaired and previous and KEY.fullmatch(previous[1]):
            raise ValueError("Disconnect this recorder before pairing it again.")
        if previous and previous[:2] in {(origin, token), (origin, sha256(token.encode()).hexdigest())}:
            not_before = previous[2]
        else:
            db.execute("DELETE FROM sync_outbox")
        if not previous or previous[:2] != (origin, token) or previous[2] != not_before:
            db.execute("DELETE FROM sync_status")
        db.execute("INSERT INTO sync_config (id,origin,token,mapping,not_before) VALUES (1,?,?,?,?) ON CONFLICT (id) DO UPDATE SET "
                   "origin=excluded.origin, token=excluded.token, mapping=excluded.mapping, not_before=excluded.not_before",
                   (origin, token, json.dumps(mapping, sort_keys=True), not_before))


def configuration(db):
    exists = db.execute("SELECT 1 FROM sqlite_master WHERE name='sync_config'").fetchone()
    if exists is None:
        return None
    floor = "not_before" if "not_before" in {row[1] for row in db.execute("PRAGMA table_info(sync_config)")} else "0"
    return db.execute(f"SELECT origin, token, mapping, {floor} FROM sync_config WHERE id=1 AND length(token)=43").fetchone()


def unpair(db):
    with db:
        db.execute("BEGIN IMMEDIATE")
        target = configuration(db)
        if target is not None:
            _, token, _, _ = target
            db.execute("UPDATE sync_config SET token=?,mapping='{}' WHERE id=1", (sha256(token.encode()).hexdigest(),))
            db.execute("UPDATE sync_outbox SET payload='',sent=1")
            db.execute(STATUS_SCHEMA)
            db.execute("DELETE FROM sync_status")


def status_row(db):
    if db.execute("SELECT 1 FROM sqlite_master WHERE name='sync_status'").fetchone():
        return db.execute("SELECT outcome,last_upload FROM sync_status WHERE id=1").fetchone()
    return None


def status(db):
    with db:
        db.execute("BEGIN")
        target = configuration(db)
        if target is None:
            return {"origin": None}
        pending, = db.execute("SELECT count(*) FROM sync_outbox WHERE sent=0").fetchone()
        result = status_row(db)
    outcome, last_upload = result or ("waiting", None)
    return {"origin": target[0], "outcome": outcome, "pending_days": pending, "last_upload": last_upload}


def day_buckets(intervals, mapping, now_s, not_before):
    buckets = defaultdict(list)
    for part in intervals:
        project = mapping.get(part["project"])
        if not project:
            continue
        start = max((part["start_ms"] + 999) // 1000, now_s - RETENTION, not_before)
        end = min(part["end_ms"] // 1000, now_s)
        while start < end:
            day = start // DAY * DAY
            right = min(end, day + DAY)
            human = part["state"] == "human_supported"
            rows = buckets[day]
            if (rows and rows[-1]["end_s"] == start and rows[-1]["project"] == project
                    and rows[-1]["human_supported"] == human):
                rows[-1]["end_s"] = right
            else:
                rows.append({"start_s": start, "end_s": right, "project": project, "human_supported": human})
            start = right
    return buckets


def queue(db, read_report, now_ms):
    version = db.execute("PRAGMA data_version").fetchone()
    with db:
        db.execute("BEGIN")
        target = configuration(db)
        if target is None:
            raise SyncError("Sync is off. Pair a device first.")
        # A clock rollback can otherwise turn an incomplete report into a replacement.
        latest = db.execute("""SELECT payload FROM sync_outbox
            WHERE payload NOT IN ('','[]') ORDER BY day DESC LIMIT 1""").fetchone()
        uploaded = status_row(db)
        if ((latest and json.loads(latest[0])[-1]["end_s"] * 1000 > now_ms)
                or (uploaded and uploaded[1] is not None and uploaded[1] * 1000 > now_ms)
                or db.execute("SELECT 1 FROM events WHERE observed_ms>? AND observed_ms<=received_ms LIMIT 1",
                              (now_ms,)).fetchone()):
            raise SyncError("Device clock moved backward. Sync will retry when it catches up.", "clock")
        _, _, mapping, not_before = target
        intervals = read_report(db, now_ms)["intervals"]
    buckets = day_buckets(intervals, json.loads(mapping), now_ms // 1000, not_before)
    cutoff = (now_ms // 1000 - RETENTION) // DAY * DAY
    with db:
        db.execute("BEGIN IMMEDIATE")
        if db.execute("PRAGMA data_version").fetchone() != version:
            raise SyncError("The journal changed. Retry the sync.")
        db.execute(STATUS_SCHEMA)
        db.execute("DELETE FROM sync_outbox WHERE day < ?", (cutoff,))
        previous = {day: payload for day, payload in db.execute("SELECT day,payload FROM sync_outbox")}
        for day in sorted(previous.keys() | buckets.keys()):
            payload = json.dumps(buckets.get(day, []), separators=(",", ":"))
            if previous.get(day) == payload:
                continue
            db.execute("INSERT INTO sync_outbox VALUES (?,1,?,0) ON CONFLICT (day) DO UPDATE SET "
                       "revision=revision+1,payload=excluded.payload,sent=0", (day, payload))
        pending = db.execute("SELECT day,revision,payload FROM sync_outbox WHERE sent=0 ORDER BY day").fetchall()
    return target, pending


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


def pairing_request(origin, code, body=None):
    validate_origin(origin)
    if not isinstance(code, str) or not KEY.fullmatch(code):
        raise ValueError("Paste the complete pairing code from account settings.")
    headers = {"Authorization": "Bearer " + code, "Content-Type": "application/json"}
    request = Request(origin + "/v1/pairing",
                      data=None if body is None else json.dumps(body).encode(), headers=headers)
    opener = build_opener(NoRedirect(), ProxyHandler({}))
    try:
        with opener.open(request, timeout=3) as response:
            if body is not None and response.status == 204:
                return
            if body is None and response.status == 200:
                raw = response.read(256_001)
                if len(raw) <= 256_000:
                    data = json.loads(raw)
                    if (isinstance(data, dict) and isinstance(data.get("handle"), str)
                            and re.fullmatch(r"[a-z0-9][a-z0-9-]{1,30}[a-z0-9]", data["handle"])
                            and isinstance(data.get("projects"), list) and len(data["projects"]) <= 500
                            and all(isinstance(item, dict) and set(item) == {"id", "label"}
                                    and isinstance(item["id"], str) and PROJECT_ID.fullmatch(item["id"])
                                    and isinstance(item["label"], str) and 1 <= len(item["label"]) <= 80
                                    for item in data["projects"])):
                        return data
    except HTTPError as error:
        error.close()
        if error.code == 401:
            raise SyncError("This pairing code has expired or been used. Create a new code.") from None
        if error.code == 409 and body is not None:
            raise SyncError("Revoke an unused device in account settings before pairing another.") from None
        if error.code == 400 and body is not None:
            raise SyncError("An account project changed. Check your selection and try again.") from None
    except (OSError, HTTPException, ValueError, RecursionError):
        pass
    raise SyncError("Could not pair with this server. Check the address and try again.")


def dashboard_pair(db, recorder_token, payload, received):
    if not isinstance(payload, dict) or not isinstance(payload.get("ticket"), str):
        raise ValueError("Paste the complete pairing code from account settings.")
    pieces = payload["ticket"].split()
    if len(pieces) != 2:
        raise ValueError("Paste the complete pairing code from account settings.")
    origin, code = pieces
    if set(payload) == {"ticket"}:
        preview = pairing_request(origin, code)
        preview["folders"] = [{"id": row[0], "label": row[1]}
                              for row in db.execute("SELECT id,label FROM projects ORDER BY label")]
        preview["origin"] = origin
        return preview
    mapping = payload.get("mapping")
    history = payload.get("history")
    if (set(payload) != {"ticket", "mapping", "history"} or type(history) is not bool
            or not isinstance(mapping, dict) or not 1 <= len(mapping) <= 100
            or not all(isinstance(value, str) and PROJECT_ID.fullmatch(value) for value in mapping.values())):
        raise ValueError("Choose at least one folder and its matching account project.")
    candidates = {row[0] for row in db.execute("SELECT id FROM projects")}
    if not mapping.keys() <= candidates:
        raise ValueError("A local folder changed. Reopen the pairing form.")
    if configuration(db) is not None:
        raise ValueError("Disconnect this recorder before pairing it again.")

    # A retry derives the same device credential without persisting the one-time code.
    token = urlsafe_b64encode(digest(recorder_token, f"pairing:{origin}:{code}".encode(), "sha256")).decode().rstrip("=")
    pairing_request(origin, code, {"device_digest": sha256(token.encode()).hexdigest(),
                                   "projects": sorted(set(mapping.values()))})
    configure(db, origin, token, mapping, 0 if history else (received + 999) // 1000, require_unpaired=True)
    return {"origin": origin}


def upload(db, read_report, now_ms):
    current = configuration(db)
    try:
        target, pending = queue(db, read_report, now_ms)
    except SyncError as error:
        if error.outcome == "clock":
            with db:
                db.execute("BEGIN IMMEDIATE")
                if current is not None and configuration(db) == current:
                    db.execute(STATUS_SCHEMA)
                    db.execute("""INSERT INTO sync_status VALUES (1,'clock',NULL)
                        ON CONFLICT (id) DO UPDATE SET outcome='clock' WHERE outcome<>'clock'""")
        raise
    if not pending:
        with db:
            db.execute("BEGIN IMMEDIATE")
            if configuration(db) == target:
                db.execute("UPDATE sync_status SET outcome='ready' WHERE outcome IN ('clock','retry','rejected')")
        return 0
    outcome = "ready"
    sent = 0
    try:
        for _ in send_pending(db, target, pending):
            sent += 1
    except SyncError as error:
        outcome = error.outcome
        raise
    except sqlite3.Error:
        outcome = "retry"
        raise
    finally:
        with db:
            db.execute("BEGIN IMMEDIATE")
            if configuration(db) == target:
                db.execute("""INSERT INTO sync_status VALUES (1,?,?) ON CONFLICT (id) DO UPDATE SET
                    outcome=excluded.outcome, last_upload=coalesce(excluded.last_upload,sync_status.last_upload)""",
                           (outcome, now_ms // 1000 if sent else None))
    return sent


def send_pending(db, target, pending):
    origin, token, _, _ = target
    opener = build_opener(NoRedirect(), ProxyHandler({}))
    rejected = []
    for day, revision, payload in pending:
        if configuration(db) != target:
            raise SyncError("Pairing changed. Retry the sync.")
        body = {"days": [{"day": day, "revision": revision, "intervals": json.loads(payload)}]}
        request = Request(origin + "/v1/sync", data=json.dumps(body, separators=(",", ":")).encode(),
                          headers={"Authorization": "Bearer " + token, "Content-Type": "application/json"})
        try:
            with opener.open(request, timeout=5) as response:
                if response.status != 204:
                    raise SyncError("The server returned an unexpected sync response.")
        except HTTPError as error:
            error.close()
            if error.code in (400, 409, 413):
                rejected.append(error.code)
                continue
            if error.code == 401:
                raise SyncError("The server rejected this device key. Pair the recorder again.", "reconnect") from None
            raise SyncError(f"Server rejected the sync (HTTP {error.code}). Pending data stays on this device.") from None
        except (URLError, OSError, HTTPException, ValueError):
            raise SyncError("Server unreachable. Pending data stays on this device.") from None
        with db:
            db.execute("BEGIN IMMEDIATE")
            if configuration(db) == target:
                db.execute("UPDATE sync_outbox SET sent=1 WHERE day=? AND revision=? AND payload=?", (day, revision, payload))
        yield
    if rejected:
        raise SyncError(f"The server rejected {len(rejected)} daily summaries (HTTP {rejected[0]}). These days stay queued.", "rejected")


def start_worker(state, connect, read_report, clock, wake):
    stop = threading.Event()

    def run():
        with closing(connect(state)) as db:
            synced = None
            delay = 8
            while not stop.is_set():
                try:
                    requested = wake.is_set()
                    wake.clear()
                    current, = db.execute("PRAGMA data_version").fetchone()
                    if requested or synced != current:
                        sync = status(db)
                        if sync["origin"] and (requested or sync["outcome"] != "reconnect"):
                            upload(db, read_report, clock())
                    synced = current
                    delay = 8
                except (SyncError, sqlite3.Error):
                    synced = None
                    delay = min(delay * 2, 60)
                wake.wait(delay if delay == 8 else uniform(delay * .75, delay))

    threading.Thread(target=run, daemon=True, name="tandem-sync").start()
    return stop


def evidence_packet(db, request, now_ms, read_report=None):
    config = configuration(db)
    if config is None:
        raise SyncError("Pair this device to the project before preparing evidence.")
    if isinstance(request, dict) and request.get("kind") == "unattended":
        return unattended_packet(db, config, request, now_ms, read_report)
    if (not isinstance(request, dict) or set(request) != {"version", "submission", "project", "windows"}
            or type(request["version"]) is not int or request["version"] not in (1, 2)
            or not all(isinstance(request[field], str) and PROJECT_ID.fullmatch(request[field])
                       for field in ("submission", "project"))
            or not isinstance(request["windows"], list) or not 1 <= len(request["windows"]) <= 4):
        raise SyncError("Invalid evidence request.")
    allowed = paired_projects(config, request["project"])
    samples = []
    last_position = 0
    last_end = 0
    for window in request["windows"]:
        if (not isinstance(window, dict) or set(window) != {"position", "start_s", "end_s"}
                or any(type(value) is not int for value in window.values())):
            raise SyncError("Invalid sample window.")
        position, start, end = window["position"], window["start_s"], window["end_s"]
        if not (last_position < position <= 600 and last_end <= start < end <= now_ms // 1000 and end - start <= 300):
            raise SyncError("Invalid sample window.")
        last_position, last_end = position, end
        if start * 1000 < now_ms - RETENTION * 1000:
            continue
        args = (*allowed, start * 1000, end * 1000)
        counts = {name: 0 for name in ("editor", "interaction", "agent_start", "agent_stop")}
        # The placeholders depend on the number of local project aliases. All values are bound.
        placeholders = ",".join("?" for _ in allowed)
        for kind, count in db.execute(
            f"SELECT kind,count(*) FROM events WHERE project IN ({placeholders}) "
            "AND observed_ms >= ? AND observed_ms < ? AND observed_ms <= received_ms GROUP BY kind", args
        ):
            if kind in counts:
                counts[kind] = min(count, 10_000)
        samples.append({"position": position, **counts})
    if not samples:
        raise SyncError("These windows have expired from the on-device journal.")
    if request["version"] == 2:
        if read_report is None:
            raise SyncError("Update the recorder to prepare this evidence.")
        timeline = read_report(db, now_ms)["intervals"]
        windows = {window["position"]: window for window in request["windows"]}
        for sample in samples:
            window = windows[sample["position"]]
            sample["seconds"] = sample_seconds(timeline, set(allowed), window["start_s"] * 1000, window["end_s"] * 1000)
    return {"version": request["version"], "submission": request["submission"], "samples": samples}


def server_request(config, path, body=None):
    """One call to the paired account with this device's key. Redirects and proxies are refused, as in sync."""
    origin, token = config[:2]
    headers = {"Authorization": "Bearer " + token}
    if body is not None:
        headers["Content-Type"] = "application/json"
    try:
        with build_opener(NoRedirect(), ProxyHandler({})).open(
                Request(origin + path, data=body, headers=headers), timeout=10) as response:
            return response.read(MAX_CLAIMS_BODY + 1)
    except HTTPError as error:
        error.close()
        if error.code == 401:
            raise SyncError("The server rejected this device key. Pair the recorder again.", "reconnect") from None
        if error.code == 404:
            raise SyncError("That claim is no longer open for evidence. Load your claims again.") from None
        raise SyncError(f"The server refused the request (HTTP {error.code}).") from None
    except (URLError, OSError, HTTPException, ValueError):
        raise SyncError("Server unreachable. Nothing was sent.") from None


def open_claims(db):
    """The account's unshared claims for projects paired on this device."""
    config = configuration(db)
    if config is None:
        raise SyncError("Pair this recorder with your account first, under Account sync.")
    try:
        claims = json.loads(server_request(config, "/v1/claims"))["claims"]
        paired = set(json.loads(config[2]).values())
        found = [claim for claim in claims if claim["project"] in paired and PROJECT_ID.fullmatch(claim["id"])]
    except (ValueError, KeyError, TypeError):
        raise SyncError("The server sent an unexpected list of claims.") from None
    return config, found


def loops_packet(config, claim, loops):
    """This project's problem loops inside the claim's period: tool names, times, results and what changed."""
    allowed = set(paired_projects(config, claim["project"]))
    start_ms, end_ms = claim["start_s"] * 1000, claim["end_s"] * 1000
    chosen = []
    for loop in loops:
        if loop["project"] not in allowed:
            continue
        runs = [run for run in loop["runs"] if start_ms <= run["at_ms"] < end_ms]
        while runs and runs[0]["result"] != "fail":
            runs.pop(0)
        if len(runs) < 2:
            continue
        solved = loop["outcome"] == "solved" and runs[-1] == loop["runs"][-1]
        if len(runs) > MAX_LOOP_RUNS:
            # Keep how it started and how it ended.
            runs = [runs[0], *runs[1 - MAX_LOOP_RUNS:]]
        chosen.append({"tool": loop["tool"], "outcome": "solved" if solved else "open", "runs": [
            {"at_s": run["at_ms"] // 1000, "result": run["result"], "by": run["by"],
             "edits": min(run["edits"], 10_000), "prompts": min(run["prompts"], 10_000), "agent": run["agent"]}
            for run in runs]})
    if not chosen:
        return None
    return {"kind": "loops", "version": 1, "submission": claim["id"], "loops": chosen[-MAX_LOOPS:]}


def claim_packets(db, config, claim, now_ms, read_report):
    """Everything this device can add to a claim, built here so you can read it before any of it is sent."""
    report = read_report(db, now_ms)
    cached = lambda *_: report
    packets, missing = [], {}
    loops = loops_packet(config, claim, report["loops"])
    if loops:
        packets.append(loops)
    else:
        missing["loops"] = "No problem loops for this project in that period."
    requests = {"samples": {"version": 2, "submission": claim["id"], "project": claim["project"],
                            "windows": claim["windows"]}}
    if claim.get("runs_allowed"):
        requests["unattended"] = {"kind": "unattended", "version": 1, "submission": claim["id"],
                                  "project": claim["project"], "start_s": claim["start_s"], "end_s": claim["end_s"]}
    for name, request in requests.items():
        try:
            packets.append(evidence_packet(db, request, now_ms, cached))
        except SyncError as error:
            missing[name] = str(error)
    return {"claim": claim, "packets": packets, "missing": missing}


def send_packets(config, claim_id, packets):
    """Sends exactly the packets you previewed. The claim stays private until you share it on your account."""
    if (not isinstance(claim_id, str) or not PROJECT_ID.fullmatch(claim_id) or not isinstance(packets, list)
            or not 1 <= len(packets) <= 3
            or any(not isinstance(packet, dict) or packet.get("submission") != claim_id for packet in packets)):
        raise SyncError("Preview the claim again before sending.")
    for packet in packets:
        server_request(config, f"/v1/claims/{claim_id}/evidence",
                       json.dumps(packet, separators=(",", ":")).encode())
    return {"sent": len(packets), "url": f"{config[0]}/submissions/{claim_id}"}


def paired_projects(config, remote):
    allowed = [local for local, paired in json.loads(config[2]).items() if paired == remote]
    if not allowed:
        raise SyncError("This project is not paired on this device.")
    return allowed


def unattended_packet(db, config, request, now_ms, read_report):
    """Times of this project's finished agent runs that no one's time covers. The builder chooses to send them."""
    if (set(request) != {"kind", "version", "submission", "project", "start_s", "end_s"} or request["version"] != 1
            or not all(isinstance(request[field], str) and PROJECT_ID.fullmatch(request[field])
                       for field in ("submission", "project"))
            or any(type(request[field]) is not int for field in ("start_s", "end_s"))
            or not 0 <= request["start_s"] < request["end_s"] <= request["start_s"] + 15 * DAY):
        raise SyncError("Invalid unattended runs request.")
    if read_report is None:
        raise SyncError("Update the recorder to prepare unattended runs.")
    allowed = set(paired_projects(config, request["project"]))
    start_ms, end_ms = request["start_s"] * 1000, min(request["end_s"] * 1000, now_ms)
    runs = unattended_runs(read_report(db, now_ms)["intervals"], allowed, start_ms, end_ms)
    if not runs:
        raise SyncError("No finished unattended runs for this project in that period.")
    if len(runs) > MAX_RUNS:
        raise SyncError("Too many separate runs. Make a claim for a shorter period.")
    return {"kind": "unattended", "version": 1, "submission": request["submission"],
            "runs": [{"start_s": start, "end_s": end} for start, end in runs]}


def unattended_runs(timeline, projects, start_ms, end_ms):
    """Whole seconds where only this project's agent was running, between an observed start and stop.

    The timeline already labels these "agent_only_observed": nobody's time on any project (yours comes first), no
    unexplained editor activity, and no run without a stop. Another project's run at the same moment leaves it
    unassigned. Overlapping runs on this project share one clock. The recorder can't see an agent waiting for
    permission, so the reviewer marks that as blocked.
    """
    merged = []
    for part in timeline:
        if (part["state"] != "agent_only_observed" or part["open_agent_projects"]
                or not part["agent_projects"] or not projects.issuperset(part["agent_projects"])):
            continue
        left, right = max(start_ms, part["start_ms"]), min(end_ms, part["end_ms"])
        if left >= right:
            continue
        if merged and merged[-1][1] == left:
            merged[-1][1] = right
        else:
            merged.append([left, right])
    # Round inward, like sync does, so a run never takes a second from tracked time.
    whole = (((left + 999) // 1000, right // 1000) for left, right in merged)
    return [(left, right) for left, right in whole if left < right]


def sample_seconds(timeline, projects, start_ms, end_ms):
    elapsed = dict.fromkeys(("supported", "supported_with_agent", "inferred", "inferred_with_agent",
                             "agent_without_counted_time"), 0)
    for part in timeline:
        left, right = max(start_ms, part["start_ms"]), min(end_ms, part["end_ms"])
        if left >= right:
            continue
        agent = not projects.isdisjoint(part["agent_projects"])
        if part["project"] in projects:
            kind = "supported" if part["state"] == "human_supported" else "inferred"
            elapsed[kind + ("_with_agent" if agent else "")] += right - left
        elif agent:
            elapsed["agent_without_counted_time"] += right - left
    return {kind: milliseconds // 1000 for kind, milliseconds in elapsed.items()}
