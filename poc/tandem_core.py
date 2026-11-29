# SPDX-License-Identifier: AGPL-3.0-only
"""Local-only, content-minimized Tandem tracking spike."""

import argparse
import base64
from bisect import bisect_left
from collections import Counter, defaultdict
from contextlib import closing
from getpass import getpass
from heapq import merge
import hashlib
import hmac
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from itertools import chain, groupby, pairwise
import json
import math
import os
from operator import attrgetter, itemgetter
from pathlib import Path
import re
from secrets import token_urlsafe
from socketserver import TCPServer
import sqlite3
import sys
from tempfile import NamedTemporaryFile, gettempdir
from threading import BoundedSemaphore, Event as ThreadEvent, Lock
import time
from typing import NamedTuple
from uuid import uuid4

import autostart
import checks
import struggle
from presence import PresenceMonitor
import tandem_sync

RETENTION_MS = 30 * 24 * 60 * 60 * 1000
EDITOR_GAP_MS = 150_000
INTERACTION_GAP_MS = 45_000
PRESENCE_GAP_MS = 45_000
PRESENCE_IDLE_MS = 30_000
SUPPORTED_EDITOR_GAP_MS = 300_000
VIEWPORT_GAP_MS = 20_000
VIEWPORT_IDLE_MS = 2_000
# Time between turns with a coding agent, which counts as inferred rather than editor-supported.
REPLY_GAP_MS = 300_000       # from your agent finishing to your next prompt in the same session
PROMPT_GAP_MS = 150_000      # between your prompts while you steer a running agent
ATTENTION_EVENTS = ("human_turn", "interaction", "presence")
REPLY_EVENTS = ("agent_stop", *ATTENTION_EVENTS)
PROMPT_IDLE_MS = 60_000      # a prompt that arrives after this long without local input was sent by software
BRIDGES = (("editor", EDITOR_GAP_MS, ("interaction", "human_turn")),
           ("interaction", INTERACTION_GAP_MS, ("human_turn",)),
           ("viewport", VIEWPORT_GAP_MS, ATTENTION_EVENTS))
CLOCK_TOLERANCE_MS = 120_000
MAX_BODY = 256 * 1024
MAX_BATCH = 256
MAX_ROWS = 100_000
DAY_MS = 86_400_000
ROOT = Path(sys._MEIPASS) if getattr(sys, "frozen", False) else Path(__file__).resolve().parent.parent
DEFAULT_PORT = 8765
HEARTBEATS = "/api/v1/users/current/heartbeats"
EDITOR_ACTIVITY = "/v1/editor-activity"
PRESENCE_ACTIVITY = "/v1/presence"
VIEWPORT_ACTIVITY = "/v1/viewport"
TASK_OUTCOME = "/v1/task-outcome"
CHECK_ACTIVITY = "/v1/check"
HAND_EDIT = "/v1/hand-edit"
EDITOR_ROUTES = (EDITOR_ACTIVITY, PRESENCE_ACTIVITY, VIEWPORT_ACTIVITY, TASK_OUTCOME, CHECK_ACTIVITY, HAND_EDIT)
HOOK_ACTIVITY = "/v1/hooks/"
HOOK_RECEIVED = "X-Tandem-Received"
DASHBOARD_PROJECTS = "/v1/dashboard/projects"
DASHBOARD_EDITOR = "/v1/dashboard/editor"
DASHBOARD_SYNC = "/v1/dashboard/sync"
DASHBOARD_EVIDENCE = "/v1/dashboard/evidence"
DASHBOARD_CAPTURE = "/v1/dashboard/capture"
DASHBOARD_CLAIMS = "/v1/dashboard/claims"
MAX_EVIDENCE_REQUEST = 4096
EDITOR_EXTENSION = "/tandem-recorder.vsix"
EXCLUDED_DIRS = {".git", ".hg", ".venv", "node_modules", "dist", "build"}
VENDORED_DIRS = {"node_modules", "vendor", "site-packages"}
MAX_AUTO_PROJECTS = 200
MAX_HOOK_INPUT = 16 * 1024 * 1024

# Each harness's own event names: which one is your prompt ("turn") and which ones end the agent's run.
_CLAUDE_EVENTS = {"UserPromptSubmit": "turn", "Stop": "stop", "SessionEnd": "stop"}
HOOK_EVENTS = {
    "claude": _CLAUDE_EVENTS, "copilot": _CLAUDE_EVENTS, "droid": _CLAUDE_EVENTS, "qwen": _CLAUDE_EVENTS,
    "codex": {**_CLAUDE_EVENTS, "Interrupt": "stop"},
    "cursor": {"beforeSubmitPrompt": "turn", "stop": "stop"},
    "gemini": {"BeforeAgent": "turn", "AfterAgent": "stop", "SessionEnd": "stop"},
    "hermes": {"pre_llm_call": "turn", "post_llm_call": "stop", "on_session_end": "stop"},
}
HOOK_KINDS = {"turn": ("human_turn", "agent_start"), "stop": ("agent_stop",)}
# These report through a small Tandem plugin, which sends the three moments separately.
PLUGIN_SOURCES = ("pi", "omp", "opencode", "kilo", "amp")
PLUGIN_KINDS = {"prompt": ("human_turn",), "start": ("agent_start",), "stop": ("agent_stop",)}
HOOK_SOURCES = (*HOOK_EVENTS, *PLUGIN_SOURCES, "adapter")
# Messages a harness injects on its own. Nobody typed them, so they are not your turn.
AUTOMATED_PROMPTS = ("<task-notification>", "<bash-notification>", "[SYSTEM NOTIFICATION")
HOOK_FIELDS = ("hook_event_name", "session_id", "cwd", "agent_id", "parent_session_id", "generation_id",
               "conversation_id", "workspace_roots", "event", "check")
# Tool hooks, asked for shell commands only. A failed command arrives as its own event.
TOOL_EVENTS = ("PostToolUse", "PostToolUseFailure")

SCHEMA = """
CREATE TABLE settings (token TEXT NOT NULL);
CREATE TABLE projects (id TEXT PRIMARY KEY, label TEXT UNIQUE NOT NULL, root TEXT UNIQUE NOT NULL);
CREATE TABLE events (
    source TEXT NOT NULL,
    kind TEXT NOT NULL,
    project TEXT NOT NULL REFERENCES projects(id),
    session TEXT NOT NULL,
    observed_ms INTEGER NOT NULL,
    received_ms INTEGER NOT NULL,
    PRIMARY KEY (source, kind, project, session, observed_ms)
);
CREATE INDEX events_time ON events (observed_ms);
"""
PAUSE_SCHEMA = """CREATE TABLE IF NOT EXISTS capture_pauses (
    start_ms INTEGER PRIMARY KEY,
    end_ms INTEGER CHECK (end_ms > start_ms)
)"""
MOVE_SCHEMA = """CREATE TABLE IF NOT EXISTS project_moves (
    project TEXT NOT NULL REFERENCES projects(id),
    moved_ms INTEGER NOT NULL,
    PRIMARY KEY (project, moved_ms)
) WITHOUT ROWID"""
CLOCK_SCHEMA = """CREATE TABLE IF NOT EXISTS capture_clock (
    id INTEGER PRIMARY KEY CHECK (id = 1), wall_ms INTEGER NOT NULL, awake_ms INTEGER NOT NULL
)"""
GAP_SCHEMA = "CREATE TABLE IF NOT EXISTS capture_gaps (start_ms INTEGER PRIMARY KEY)"
PREFERENCE_SCHEMA = "CREATE TABLE IF NOT EXISTS preferences (key TEXT PRIMARY KEY, value TEXT NOT NULL)"
TASK_SCHEMA = """CREATE TABLE IF NOT EXISTS task_counts (
    project TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE, utc_day INTEGER NOT NULL,
    kind TEXT NOT NULL CHECK(kind IN ('build','test')), success INTEGER NOT NULL CHECK(success IN (0,1)),
    total INTEGER NOT NULL, PRIMARY KEY(project,utc_day,kind,success)
) WITHOUT ROWID"""


class JournalFull(Exception):
    pass


class Event(NamedTuple):
    source: str
    kind: str
    project: str
    session: str
    observed_ms: int


def now_ms():
    return time.time_ns() // 1_000_000


def awake_ms():
    if sys.platform == "win32":
        from ctypes import byref, c_ulonglong, windll
        ticks = c_ulonglong()
        if not windll.kernel32.QueryUnbiasedInterruptTime(byref(ticks)):
            raise OSError("Could not read Windows awake time")
        return ticks.value // 10_000
    return time.monotonic_ns() // 1_000_000


def default_home():
    """Where setup keeps the app and your data, unless TANDEM_HOME says otherwise."""
    override = os.environ.get("TANDEM_HOME")
    if override:
        return Path(override).absolute()
    if sys.platform == "win32":
        return Path(os.environ.get("LOCALAPPDATA") or Path.home() / "AppData/Local") / "Tandem"
    if sys.platform == "darwin":
        return Path.home() / "Library/Application Support/Tandem"
    data = Path(os.environ.get("XDG_DATA_HOME") or "")
    return (data if data.is_absolute() else Path.home() / ".local/share") / "tandem"


def default_state():
    override = os.environ.get("TANDEM_STATE")
    return Path(override).absolute() if override else default_home() / "state"


def write_private(path, text):
    """Replace a file atomically; NamedTemporaryFile creates it readable by this user only."""
    with NamedTemporaryFile(mode="w", encoding="utf-8", dir=path.parent, delete=False) as file:
        temporary = Path(file.name)
        file.write(text)
    try:
        os.replace(temporary, path)
    finally:
        temporary.unlink(missing_ok=True)


def project_root(root):
    if not isinstance(root, (str, Path)) or len(str(root)) > 4096 or not Path(root).is_absolute():
        raise ValueError("Enter the absolute path to an existing project folder.")
    try:
        path = Path(root).resolve(strict=True)
    except (OSError, RuntimeError, ValueError):
        raise ValueError("Enter the absolute path to an existing project folder.") from None
    if not path.is_dir():
        raise ValueError("Enter the absolute path to an existing project folder.")
    if path == Path(path.anchor) or Path.home().resolve().is_relative_to(path):
        raise ValueError("Choose a project folder inside your home folder or on a separate drive.")
    return str(path)


def project_row(label, root):
    if (not isinstance(label, str) or not label.strip() or len(label) > 120
            or any(ord(character) < 32 for character in label)):
        raise ValueError("Enter a project name of up to 120 characters.")
    return uuid4().hex, label.strip(), project_root(root)


def initialize(state, projects):
    rows = [project_row(label, Path(root).absolute()) for label, root in projects]
    if len({row[1] for row in rows}) != len(rows) or len({row[2] for row in rows}) != len(rows):
        raise ValueError("duplicate project")
    state.mkdir(mode=0o700, parents=True, exist_ok=True)
    # Create a private database before SQLite can create its WAL or write settings.
    fd = os.open(state / "tandem.sqlite3", os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    os.close(fd)
    with closing(sqlite3.connect(state / "tandem.sqlite3")) as db, db:
        db.execute("PRAGMA journal_mode = WAL")
        db.executescript(SCHEMA)
        db.execute(PAUSE_SCHEMA)
        db.execute(MOVE_SCHEMA)
        db.execute(CLOCK_SCHEMA)
        db.execute(GAP_SCHEMA)
        db.execute(PREFERENCE_SCHEMA)
        db.execute(TASK_SCHEMA)
        db.execute("INSERT INTO settings VALUES (?)", (str(uuid4()),))
        db.executemany("INSERT INTO projects VALUES (?, ?, ?)", rows)


def connect(state, *, check_same_thread=True):
    db = sqlite3.connect((state / "tandem.sqlite3").resolve().as_uri() + "?mode=rw",
                         uri=True, timeout=0.25, check_same_thread=check_same_thread)
    try:
        db.execute("PRAGMA foreign_keys = ON")
        db.execute("PRAGMA secure_delete = ON")
        db.execute(PAUSE_SCHEMA)
        db.execute(MOVE_SCHEMA)
        db.execute(CLOCK_SCHEMA)
        db.execute(GAP_SCHEMA)
        db.execute(PREFERENCE_SCHEMA)
        db.execute(TASK_SCHEMA)
    except sqlite3.Error:
        db.close()
        raise
    return db


def settings(db):
    token, = db.execute("SELECT token FROM settings").fetchone()
    projects = [(project, label, Path(root)) for project, label, root
                in db.execute("SELECT id, label, root FROM projects ORDER BY length(root) DESC")]
    return token, projects


def preference(db, key, default=None):
    row = db.execute("SELECT value FROM preferences WHERE key=?", (key,)).fetchone()
    return row[0] if row else default


def set_preference(db, key, value):
    db.execute("INSERT OR REPLACE INTO preferences VALUES (?, ?)", (key, value))


def local_path(raw_path):
    if not isinstance(raw_path, str) or len(raw_path) > 4096 or "\0" in raw_path:
        return None
    path = Path(raw_path)
    if not path.is_absolute():
        return None
    try:
        return path.resolve()
    except (OSError, RuntimeError, ValueError):
        return None


def git_root(path):
    home = Path.home().resolve()
    for folder in (path, *path.parents):
        if folder == home or folder == folder.parent:
            return None
        if (folder / ".git").exists():
            return folder
    return None


def worktree_main(root):
    """A linked worktree (git worktree, T3 Code, Claude Code --worktree) belongs to its main checkout."""
    marker = root / ".git"
    try:
        if not marker.is_file():
            return None
        text = marker.read_text(encoding="utf-8", errors="replace")[:4096]
        if not text.startswith("gitdir:"):
            return None
        gitdir = Path(text.removeprefix("gitdir:").strip())
        parts = (gitdir if gitdir.is_absolute() else root / gitdir).resolve().parts
    except (OSError, RuntimeError, ValueError):
        return None
    for index in range(len(parts) - 2, 0, -1):
        if parts[index] == ".git" and parts[index + 1] == "worktrees":
            main = Path(*parts[:index])
            return main if main.is_dir() and main != root else None
    return None


def project_for(raw_path, projects):
    path = local_path(raw_path)
    if path is None:
        return None
    candidates = [path]
    for candidate in candidates:
        for project, _, root in projects:
            if candidate.is_relative_to(root):
                parts = [part.lower() for part in candidate.relative_to(root).parts]
                if any(part in EXCLUDED_DIRS or part == ".env" or part.startswith(".env.")
                       for part in parts):
                    return None
                return project
        if len(candidates) == 1:
            checkout = git_root(path)
            main = worktree_main(checkout) if checkout else None
            if main:
                candidates.append(main / path.relative_to(checkout))
    return None


def discoverable(root):
    try:
        project_root(root)
    except ValueError:
        return False
    home = Path.home().resolve()
    if root.is_relative_to(home):
        parts = root.relative_to(home).parts
        # Plugin managers and tool caches keep git clones in hidden folders.
        if any(part.startswith(".") for part in parts):
            return False
    elif root.is_relative_to(Path(gettempdir()).resolve()):
        return False
    else:
        parts = root.parts
    return not any(part.lower() in VENDORED_DIRS for part in parts)


def locate(db, raw_path, projects):
    """project_for, plus registering a git project the first time one of your tools reports from it."""
    project = project_for(raw_path, projects)
    path = local_path(raw_path)
    if project or path is None or preference(db, "auto_projects") != "on" or capture_paused(db):
        return project
    checkout = git_root(path)
    if checkout is None:
        return None
    root = worktree_main(checkout) or checkout
    if (any(known == root for _, _, known in projects) or len(projects) >= MAX_AUTO_PROJECTS
            or not discoverable(root) or str(root) in json.loads(preference(db, "ignored_roots", "[]"))):
        return None
    name = "".join(character for character in root.name if ord(character) >= 32).strip()[:110] or "project"
    for attempt in range(1, 100):
        label = name if attempt == 1 else f"{name} {attempt}"
        try:
            with db:
                db.execute("INSERT INTO projects VALUES (?, ?, ?)", (uuid4().hex, label, str(root)))
            break
        except sqlite3.IntegrityError:
            # Another hook may have registered the same folder a moment ago.
            if db.execute("SELECT 1 FROM projects WHERE root=?", (str(root),)).fetchone():
                break
    projects[:] = settings(db)[1]
    return project_for(raw_path, projects)


def ai_heartbeat(payload):
    # wakatime-cli reads agent transcripts itself and reports the agent's edits as file heartbeats.
    return payload.get("category") == "ai coding" or any(
        payload.get(field) not in (None, 0, "")
        for field in ("ai_session", "ai_line_changes", "ai_input_tokens", "ai_output_tokens", "ai_prompt_length"))


def heartbeat(payload, projects, received, find=project_for):
    if not isinstance(payload, dict):
        raise ValueError("invalid heartbeat")
    if payload.get("type") != "file" or ai_heartbeat(payload):
        return None
    seconds = payload.get("time")
    if type(seconds) not in (float, int) or not 0 <= seconds <= (received + CLOCK_TOLERANCE_MS) / 1000:
        raise ValueError("invalid event time")
    observed = math.floor(seconds * 1000)
    if observed < received - RETENTION_MS:
        return None
    project = find(payload.get("entity"), projects)
    return Event("wakatime", "editor", project, "", observed) if project else None


def automated_prompt(payload):
    prompt = payload.get("prompt")
    return payload.get("tandem_automated") is True or (
        isinstance(prompt, str) and prompt.lstrip().startswith(AUTOMATED_PROMPTS))


def from_subagent(payload):
    extra = payload.get("extra")
    return bool(payload.get("agent_id") or payload.get("parent_session_id")
                or isinstance(extra, dict) and extra.get("parent_session_id"))


def slim_payload(payload, source):
    """Keep only the fields Tandem reads, so prompt and reply text never leave the hook process."""
    if source == "adapter" or not isinstance(payload, dict):
        return payload
    slim = {field: payload[field] for field in HOOK_FIELDS if field in payload}
    slim.pop("check", None)
    if payload.get("hook_event_name") in TOOL_EVENTS:
        check = tool_check(payload)
        if check:
            slim["check"] = check
    if from_subagent(payload):
        slim["agent_id"] = slim.get("agent_id") or "subagent"
    if automated_prompt(payload):
        slim["tandem_automated"] = True
    return slim


def tool_check(payload):
    """A test, build or lint result from a shell tool hook. The command text goes no further than this."""
    command = payload.get("tool_input")
    if payload.get("tool_name") != "Bash" or not isinstance(command, dict):
        return None
    if payload["hook_event_name"] == "PostToolUse":
        response = payload.get("tool_response")
        # A background command returns before it has a result, and an interrupted one never gets one.
        if command.get("run_in_background") or isinstance(response, dict) and response.get("interrupted"):
            return None
        code = 0
    else:
        if payload.get("is_interrupt"):
            return None
        status = re.match(r"Exit code (\d{1,3})\b", str(payload.get("error", "")))
        code = int(status[1]) if status else None
    return checks.observed(command.get("command"), code)


def check_event(source, check, project, token, received):
    """The stored form of a check result, or None. Targets are told apart by a hash only this device can make."""
    if not (isinstance(check, dict) and set(check) == {"tool", "category", "id", "broad", "result"}
            and check["tool"] in checks.LABELS and check["category"] in ("test", "build", "lint")
            and check["result"] in ("pass", "fail", "ran") and type(check["broad"]) is bool
            and isinstance(check["id"], str) and re.fullmatch(r"[0-9a-f]{16}", check["id"])):
        return None
    target = hmac.digest(token.encode(), check["id"].encode(), "sha256").hex()[:12]
    session = struggle.check_session(check["category"], check["tool"], target, check["broad"])
    return Event(source, "check_" + check["result"], project, session, received)


def harness_event(payload, source, projects, token, received, find=project_for):
    if not isinstance(payload, dict):
        raise ValueError("invalid hook payload")
    session, kinds = payload.get("session_id"), ()
    path = payload.get("cwd")
    if source == "claude" and payload.get("hook_event_name") in TOOL_EVENTS:
        project = find(path, projects) if "check" in payload else None
        event = check_event(source, payload["check"], project, token, received) if project else None
        return [event] if event else []
    if source == "adapter":
        if set(payload) != {"version", "source", "phase", "project_path", "session"} or type(payload["version"]) is not int or payload["version"] != 1:
            return []
        name = payload["source"]
        if not isinstance(name, str) or not re.fullmatch(r"[a-z][a-z0-9-]{0,39}", name):
            return []
        source = "adapter:" + name
        path, session = payload["project_path"], payload["session"]
        kinds = {"start": ("agent_start",), "stop": ("agent_stop",)}.get(str(payload["phase"]), ())
    elif source in PLUGIN_SOURCES:
        kinds = PLUGIN_KINDS.get(str(payload.get("event")), ())
    elif source in HOOK_EVENTS and not from_subagent(payload):
        # A subagent's events belong to the run that spawned it.
        phase = HOOK_EVENTS[source].get(str(payload.get("hook_event_name")))
        kinds = HOOK_KINDS.get(phase, ())
        if phase == "turn" and automated_prompt(payload):
            kinds = ("agent_start",)
        if source == "cursor":
            session = payload.get("generation_id")
    if not kinds or not isinstance(session, str) or not 1 <= len(session) <= 256:
        return []
    if source == "cursor":
        roots = payload.get("workspace_roots")
        if not isinstance(roots, list) or not 0 < len(roots) <= 16:
            return []
        candidates = {find(root, projects) for root in roots}
        project = next(iter(candidates)) if len(candidates) == 1 else None
    else:
        project = find(path, projects)
    if not project:
        return []
    key = hmac.digest(token.encode(), f"{source}:{session}".encode(), "sha256").hex()[:32]
    # A prompt alone supplies no elapsed time. Two of your turns close together, or a reply, can.
    return [Event(source, kind, project, key, received) for kind in kinds]


def explicit_interaction(payload, projects, received, focus=None, find=project_for):
    if not isinstance(payload, dict) or set(payload) != {"file"}:
        raise ValueError("invalid interaction")
    if focus is not None and not re.fullmatch(r"[0-9a-f]{32}", focus):
        raise ValueError("invalid editor focus marker")
    project = find(payload["file"], projects)
    return Event("vscode", "interaction", project, focus or "", received) if project else None


def presence_event(event, idle, *, maximum=PRESENCE_IDLE_MS, kind="presence"):
    if event and type(idle) is int and 0 <= idle <= maximum:
        return event._replace(kind=kind)
    return None


def purge(db, received):
    cutoff = received - RETENTION_MS
    db.execute("DELETE FROM events WHERE observed_ms < ?", (cutoff,))
    db.execute("DELETE FROM capture_pauses WHERE end_ms < ?", (cutoff,))
    db.execute("DELETE FROM project_moves WHERE moved_ms < ?", (cutoff,))
    db.execute("DELETE FROM capture_gaps WHERE start_ms < ?", (cutoff,))
    db.execute("DELETE FROM task_counts WHERE utc_day <= ?", (cutoff // DAY_MS,))


def move_project(db, project, root):
    with db:
        db.execute("BEGIN IMMEDIATE")
        current = db.execute("SELECT label, root FROM projects WHERE id=?", (project,)).fetchone()
        if current is None:
            return None
        label, previous = current
        if previous != root:
            stamp = now_ms()
            latest, = db.execute("SELECT max(moved_ms) FROM project_moves WHERE project=?", (project,)).fetchone()
            stamp = max(stamp, latest or 0)
            # Preserve observations already accepted before a clock rollback.
            ahead, = db.execute("""SELECT max(observed_ms) FROM events
                WHERE observed_ms>? AND project=? AND observed_ms<=received_ms""", (stamp, project)).fetchone()
            db.execute("UPDATE projects SET root=? WHERE id=?", (root, project))
            db.execute("INSERT OR IGNORE INTO project_moves VALUES (?, ?)", (project, ahead or stamp))
        return label


def ignore_folder(db, folder):
    root = str(folder.expanduser().resolve())
    synced = set()
    if db.execute("SELECT 1 FROM sqlite_master WHERE name='sync_config'").fetchone():
        row = db.execute("SELECT mapping FROM sync_config WHERE id=1").fetchone()
        synced = set(json.loads(row[0] or "{}")) if row else set()
    with db:
        db.execute("BEGIN IMMEDIATE")
        ignored = json.loads(preference(db, "ignored_roots", "[]"))
        set_preference(db, "ignored_roots", json.dumps(sorted({*ignored, root})))
        found = db.execute("SELECT id, label FROM projects WHERE root=?", (root,)).fetchone()
        if found is None:
            return "Tandem will not add that folder."
        if found[0] in synced:
            raise ValueError("this project is synced; disconnect sync before removing it")
        for table in ("events", "project_moves", "projects"):
            db.execute(f"DELETE FROM {table} WHERE {'id' if table == 'projects' else 'project'}=?", (found[0],))
    return f"Removed {found[1]} and its recorded time. Tandem will not add it again."


def capture_paused(db):
    paused, = db.execute("SELECT EXISTS (SELECT 1 FROM capture_pauses WHERE end_ms IS NULL)").fetchone()
    return bool(paused)


def set_capture_paused(db, paused):
    with db:
        db.execute("BEGIN IMMEDIATE")
        latest = db.execute("SELECT start_ms,end_ms FROM capture_pauses ORDER BY start_ms DESC LIMIT 1").fetchone()
        current = latest is not None and latest[1] is None
        if current == paused:
            return
        received = now_ms()
        if paused:
            start = max(received, latest[1]) if latest else received
            db.execute("INSERT INTO capture_pauses (start_ms) VALUES (?)", (start,))
        else:
            start = latest[0]
            db.execute("UPDATE capture_pauses SET end_ms=? WHERE start_ms=?", (max(received, start + 1), start))


def pause_boundaries(db, received):
    cutoff = received - RETENTION_MS
    return tuple(stamp for stamp, in db.execute("""
        SELECT start_ms FROM capture_pauses WHERE start_ms<=? AND (end_ms IS NULL OR end_ms>=?)
        UNION SELECT start_ms FROM capture_gaps WHERE start_ms BETWEEN ? AND ? ORDER BY start_ms
        """, (received, cutoff, cutoff, received)))


def project_boundaries(db, received):
    moves = defaultdict(list)
    for project, stamp in db.execute("""SELECT project,moved_ms FROM project_moves
            WHERE moved_ms BETWEEN ? AND ? ORDER BY project,moved_ms""", (received - RETENTION_MS, received)):
        moves[project].append(stamp)
    return moves


def capture_allowed(db, received):
    latest = db.execute("SELECT end_ms FROM capture_pauses ORDER BY start_ms DESC LIMIT 1").fetchone()
    return latest is None or latest[0] is not None and received >= latest[0]


def record_task(db, payload, received):
    if (not isinstance(payload, dict) or set(payload) != {"folder", "group", "success"}
            or payload["group"] not in ("build", "test") or type(payload["success"]) is not bool):
        raise ValueError("invalid task outcome")
    folder = local_path(payload["folder"])
    if folder is None:
        raise ValueError("invalid task folder")
    with db:
        db.execute("BEGIN IMMEDIATE")
        if capture_allowed(db, received):
            db.execute("""INSERT INTO task_counts SELECT id,?,?,?,1 FROM projects WHERE root=?
                AND NOT EXISTS (SELECT 1 FROM project_moves WHERE project=projects.id AND moved_ms>=?)
                ON CONFLICT(project,utc_day,kind,success) DO UPDATE SET total=total+1""",
                (received // DAY_MS, payload["group"], payload["success"], str(folder), received))


def task_check(payload):
    """An editor build or test task as a check. Its name is not sent, so one stands for the whole group."""
    group = payload["group"]
    return {"tool": group + " task", "category": group, "id": hashlib.sha256(group.encode()).hexdigest()[:16],
            "broad": True, "result": "pass" if payload["success"] else "fail"}


def editor_check(payload):
    """A command that finished in an editor terminal: {folder, command, exit}."""
    if (not isinstance(payload, dict) or set(payload) != {"folder", "command", "exit"}
            or not isinstance(payload["command"], str) or type(payload["exit"]) is not int):
        raise ValueError("invalid command result")
    return checks.observed(payload["command"], payload["exit"])


def local_task_totals(db, received):
    day = received // DAY_MS
    totals = defaultdict(dict)
    for project, kind, success, total in db.execute("""SELECT project,kind,success,sum(total)
            FROM task_counts WHERE utc_day BETWEEN ? AND ? GROUP BY project,kind,success""", (day - 29, day)):
        totals[project][kind + ("_ok" if success else "_error")] = total
    return totals


def append_events(db, events, received, awake=None):
    with db:
        # Read capture state under the same writer lock used by the pause control.
        purge(db, received)
        # Drop in-flight requests and wait for a rolled-back clock to reach resume.
        if not capture_allowed(db, received):
            return False
        if events and awake is not None:
            previous = db.execute("SELECT wall_ms,awake_ms FROM capture_clock WHERE id=1").fetchone()
            if previous is None or received > previous[0]:
                # Clock jumps and suspend break a bridge without collecting a power or activity log.
                if previous:
                    latest_awake = previous[0] + max(0, awake - previous[1])
                    if received - latest_awake > 2_000:
                        db.execute("INSERT OR IGNORE INTO capture_gaps VALUES (?)", (latest_awake + 1,))
                db.execute("INSERT OR REPLACE INTO capture_clock VALUES (1,?,?)", (received, awake))
        inserted = db.executemany("""INSERT OR IGNORE INTO events SELECT ?, ?, ?, ?, ?, ?
            WHERE NOT EXISTS (SELECT 1 FROM capture_pauses WHERE start_ms<=? AND end_ms>?)
            AND NOT EXISTS (SELECT 1 FROM project_moves WHERE project=? AND moved_ms>=?)""", (
            (event.source, event.kind, event.project, event.session, event.observed_ms, received,
             event.observed_ms, event.observed_ms, event.project, min(event.observed_ms, received))
            for event in events
        ))
        if db.execute("SELECT count(*) FROM events").fetchone()[0] > MAX_ROWS:
            raise JournalFull
        return inserted.rowcount > 0


def bridge(events, kind, maximum, boundaries, pauses=(), moves=None):
    relevant = {kind, *boundaries}
    points = (event for event in events if event.kind in relevant)
    previous = None
    span = None
    for stamp, group in groupby(points, key=lambda event: event.observed_ms):
        first = next(group)
        project = first.project
        anchor = (first.source, first.session) if first.kind == kind else None
        for event in group:
            if event.project != project:
                project = None
                break
            if event.kind == kind:
                scope = event.source, event.session
                if anchor is not None and anchor != scope:
                    project = None
                    break
                anchor = scope
        if project is None:
            previous = None
            continue
        if previous and previous[1] != project:
            previous = None
        if anchor is not None:
            resets = moves.get(project, ()) if moves else ()
            if (previous and previous[2] == anchor and stamp - previous[0] <= maximum
                    and (not pauses or bisect_left(pauses, previous[0]) == bisect_left(pauses, stamp))
                    and (not resets or bisect_left(resets, previous[0]) == bisect_left(resets, stamp))):
                left = previous[0]
                # Adjacent spans in one lane have no net change at their shared boundary.
                if span and span[1] == left and span[2] == project:
                    left = span[0]
                elif span:
                    yield span
                span = (left, stamp, project, kind)
            previous = (stamp, project, anchor)
    if span:
        yield span


def supported_editor_spans(editor_events, presence_events, pauses=(), moves=None):
    boundaries = ("interaction", "human_turn")
    covered = iter(bridge(presence_events, "presence", PRESENCE_GAP_MS, boundaries, pauses, moves))
    current = next(covered, None)
    candidates = bridge(editor_events, "editor", SUPPORTED_EDITOR_GAP_MS, boundaries, pauses, moves)
    for left, right, project, _ in candidates:
        while current and current[1] <= left:
            current = next(covered, None)
        while current and current[0] < right:
            start, end, covered_project, _ = current
            if covered_project == project:
                yield max(left, start), min(right, end), project, "supported_editor"
            if end >= right:
                break
            current = next(covered, None)


def unfinished_agent_span(start, end_ms):
    end = min(start.observed_ms + EDITOR_GAP_MS, end_ms)
    if end > start.observed_ms:
        yield start.observed_ms, end, start.project, "open_agent"


def agent_spans(events, end_ms, pauses=(), moves=None):
    starts = {}
    markers = [Event("", "pause", "", "", stamp) for stamp in pauses]
    if moves:
        markers.extend(Event("", "move", project, "", stamp) for project, stamps in moves.items() for stamp in stamps)
    if markers:
        events = merge(events, sorted(markers, key=attrgetter("observed_ms")), key=attrgetter("observed_ms"))
    for event in events:
        key = event.source, event.session
        if event.kind == "agent_start":
            active = starts.setdefault(event.project, {})
            previous = active.get(key)
            if previous is not None:
                yield from unfinished_agent_span(previous, event.observed_ms)
            active[key] = event
        elif event.kind == "agent_stop":
            active = starts.get(event.project)
            start = active.pop(key, None) if active is not None else None
            if start and start.observed_ms < event.observed_ms:
                yield (start.observed_ms, event.observed_ms, start.project, "agent")
        elif event.kind == "move":
            for start in starts.pop(event.project, {}).values():
                yield from unfinished_agent_span(start, event.observed_ms)
        elif event.kind == "pause":
            for active in starts.values():
                for start in active.values():
                    yield from unfinished_agent_span(start, event.observed_ms)
            starts.clear()
    for active in starts.values():
        for start in active.values():
            yield from unfinished_agent_span(start, end_ms)


def crosses(left, right, boundaries):
    return bool(boundaries) and bisect_left(boundaries, left) != bisect_left(boundaries, right)


def reply_spans(events, pauses=(), moves=None):
    """Infer between turns only while the project attribution holds."""
    anchors = {}
    recent_project = None
    recent_start = recent_end = previous_end = -1
    points = (event for event in events if event.kind in REPLY_EVENTS)
    for right, group in groupby(points, key=attrgetter("observed_ms")):
        observed_projects = set()
        for event in group:  # Stops precede prompts at the same timestamp.
            if event.kind in ATTENTION_EVENTS:
                observed_projects.add(event.project)
            if event.kind not in ("human_turn", "agent_stop"):
                continue
            key = event.source, event.session, event.project
            previous = anchors.get(key)
            anchors[key] = event
            if event.kind != "human_turn" or previous is None:
                continue
            left = previous.observed_ms
            limit = REPLY_GAP_MS if previous.kind == "agent_stop" else PROMPT_GAP_MS
            if not 0 < right - left <= limit or crosses(left, right, pauses) or crosses(
                    left, right, moves.get(event.project, ()) if moves else ()):
                continue
            if recent_project != event.project and recent_end >= left:
                continue
            if recent_project == event.project and previous_end >= left:
                left = recent_start  # First observed return after the switch.
            yield left, right, event.project, "reply"
        # A timestamp shared by multiple projects cannot establish a return to either.
        if observed_projects:
            project = next(iter(observed_projects)) if len(observed_projects) == 1 else None
            if project != recent_project:
                previous_end, recent_start = recent_end, right
            recent_project, recent_end = project, right


def span_changes(spans):
    for left, right, project, kind in spans:
        yield left, kind, project, 1
        yield right, kind, project, -1


def reconciled_spans(bridges, overlapping):
    # Bridges are disjoint and sorted within each lane. Agent runs and replies can overlap.
    timestamp = itemgetter(0)
    changes = merge(*(span_changes(spans) for spans in bridges),
                    sorted(span_changes(overlapping), key=timestamp), key=timestamp)
    active = defaultdict(Counter)
    start = None
    for end, updates in groupby(changes, key=timestamp):
        if start is not None:
            direct = active["interaction"]
            supported = active["supported_editor"]
            if direct and supported:
                direct = direct | supported
            else:
                direct = direct or supported
            editor = active["editor"]
            viewport = active.get("viewport")
            agent = active["agent"]
            open_agent = active["open_agent"]
            # Direct editor work outranks everything else. Without it, a reply to your agent is your time too.
            eligible = direct or set(active["reply"]) | {
                key for key in editor if key not in agent and key not in open_agent}
            if not direct and viewport:
                # A viewport can move without a scroll, so it never overrides other evidence.
                eligible.update(key for key in viewport if key not in agent and key not in open_agent)
            project = next(iter(eligible)) if len(eligible) == 1 else None
            if project:
                state = "human_supported" if direct else "tracked_uncertain"
            elif eligible:
                state = "project_conflict"
            elif agent or open_agent:
                state = "agent_overlap_unconfirmed" if editor or viewport or open_agent else "agent_only_observed"
            else:
                state = None
            if state:
                # Active maps are reused. Consumers must read them before advancing.
                yield start, end, project, state, agent, open_agent
        for _, kind, project, delta in updates:
            active[kind][project] += delta
            if not active[kind][project]:
                del active[kind][project]
        start = end


def summarize(events, end_ms, pauses=(), moves=None):
    # Process stops before starts at the same timestamp, regardless of delivery order.
    events = sorted((event for event in events if event.observed_ms <= end_ms),
                    key=lambda event: (event.observed_ms, event.kind != "agent_stop"))
    bridges = [bridge(events, *lane, pauses, moves) for lane in BRIDGES]
    bridges.append(supported_editor_spans(events, events, pauses, moves))
    totals = defaultdict(Counter)
    timeline = []
    previous_evidence = None
    overlapping = chain(agent_spans(events, end_ms, pauses, moves), reply_spans(events, pauses, moves))
    for start, end, project, state, agent, open_agent in reconciled_spans(bridges, overlapping):
        if project:
            totals[project]["tracked_ms"] += end - start
            if state == "human_supported":
                totals[project]["human_supported_ms"] += end - start
        for key in agent:
            totals[key]["agent_observed_ms"] += end - start

        agents = sorted(agent)
        open_agents = sorted(open_agent)
        evidence = (project, state, agents, open_agents)
        if evidence == previous_evidence and timeline[-1]["end_ms"] == start:
            timeline[-1]["end_ms"] = end
        else:
            timeline.append({"start_ms": start, "end_ms": end, "project": project, "state": state,
                             "agent_projects": agents, "open_agent_projects": open_agents})
            previous_evidence = evidence
    return totals, timeline


def report(state):
    received = now_ms()
    with closing(connect(state)) as db, db:
        purge(db, received)
        result = read_report(db, received)
        result["local_task_counts_30_utc_days"] = local_task_totals(db, received)
        return result


def read_report(db, received):
    _, projects = settings(db)
    rows = db.execute(
        "SELECT source, kind, project, session, observed_ms, received_ms FROM events WHERE observed_ms >= ?",
        (received - RETENTION_MS,),
    )
    events = []
    sources = defaultdict(set)
    clock_uncertain = Counter()
    for source, kind, project, session, observed, arrived in rows:
        sources[project].add(source)
        if observed > arrived:
            clock_uncertain[project] += 1
        else:
            events.append(Event(source, kind, project, session, observed))
    totals, timeline = summarize(events, received, pause_boundaries(db, received), project_boundaries(db, received))
    loops, struggled = find_loops(events, received, [
        (part["start_ms"], part["end_ms"], part["project"], part["state"], part["agent_projects"]) for part in timeline])
    return {
        "policy": "poc-10",
        "projects": [
            {"id": project, "label": label, "tracked_ms": totals[project]["tracked_ms"],
             "human_supported_ms": totals[project]["human_supported_ms"],
             "agent_observed_ms": totals[project]["agent_observed_ms"],
             "struggle_ms": struggled.get(project, 0),
             "sources_observed": sorted(sources[project]), "ai_coverage": "partial_or_unknown",
             "clock_uncertain_events": clock_uncertain[project]}
            for project, label, _ in sorted(projects, key=lambda row: row[1])
        ],
        "intervals": timeline,
        "loops": loops,
    }


def find_loops(events, until_ms, timeline):
    loops = struggle.problem_loops(events, until_ms)
    return loops, struggle.measure(loops, timeline)


def week_summary(db, bounds, received):
    def events(kinds, left, right, *, stops_first=False):
        placeholders = ",".join("?" for _ in kinds)
        order = "observed_ms, kind <> 'agent_stop', rowid" if stops_first else "observed_ms, rowid"
        rows = db.execute(f"""
            SELECT source, kind, project, session, observed_ms FROM events
            WHERE observed_ms BETWEEN ? AND ? AND observed_ms <= received_ms
              AND kind IN ({placeholders})
            ORDER BY {order}
            """, (left, right, *kinds))
        return map(Event._make, rows)

    oldest = received - RETENTION_MS

    def tracked_spans(kind, gap, boundaries):
        # A bridge can intersect this week only if both endpoints are within one gap of it.
        left, right = max(oldest, bounds[0] - gap), min(received, bounds[-1] + gap)
        if db.execute("""
            SELECT 1 FROM events WHERE observed_ms BETWEEN ? AND ?
              AND observed_ms <= received_ms AND kind = ? LIMIT 1
            """, (left, right, kind)).fetchone():
            yield from bridge(events((kind, *boundaries), left, right), kind, gap, boundaries, pauses, moves)

    def supported_spans():
        gap = SUPPORTED_EDITOR_GAP_MS + PRESENCE_GAP_MS
        left, right = max(oldest, bounds[0] - gap), min(received, bounds[-1] + gap)
        if db.execute("""
            SELECT 1 FROM events WHERE observed_ms BETWEEN ? AND ?
              AND observed_ms <= received_ms AND kind = 'presence' LIMIT 1
            """, (left, right)).fetchone():
            boundaries = ("interaction", "human_turn")
            yield from supported_editor_spans(events(("editor", *boundaries), left, right),
                                              events(("presence", *boundaries), left, right), pauses, moves)

    days = tuple(pairwise(bounds))
    with db:
        db.execute("BEGIN")
        pauses = pause_boundaries(db, received)
        moves = project_boundaries(db, received)
        paused = capture_paused(db)
        fields = ("tracked_ms", "human_supported_ms", "tandem_ms", "agent_solo_ms")
        projects = {
            project: {"id": project, "label": label, "struggle_ms": 0, **{field: [0] * 7 for field in fields}}
            for project, label in db.execute("SELECT id, label FROM projects ORDER BY label")
        }
        bridges = [tracked_spans(*lane) for lane in BRIDGES]
        bridges.append(supported_spans())
        # Agent runs can cross the whole week or finish after it.
        agents = agent_spans(events(("agent_start", "agent_stop"), oldest, received, stops_first=True), received, pauses, moves)
        replies = reply_spans(events(REPLY_EVENTS, max(oldest, bounds[0] - REPLY_GAP_MS),
                                     min(received, bounds[-1] + REPLY_GAP_MS), stops_first=True), pauses, moves)
        parts = []
        for start, end, project, state, running, _ in reconciled_spans(bridges, chain(agents, replies)):
            if start >= bounds[-1]:
                break
            if end <= bounds[0]:
                continue
            parts.append((max(start, bounds[0]), min(end, bounds[-1]), project, state, tuple(running)))
            for i, (left, right) in enumerate(days):
                duration = min(end, right) - max(start, left)
                if duration <= 0:
                    continue
                if project:
                    row = projects[project]
                    row["tracked_ms"][i] += duration
                    if state == "human_supported":
                        row["human_supported_ms"][i] += duration
                    if project in running:
                        row["tandem_ms"][i] += duration
                # A finished run on any other project had nobody credited to it: shown, never counted.
                for other in running:
                    if other != project:
                        projects[other]["agent_solo_ms"][i] += duration
        loops = []
        if db.execute("""SELECT 1 FROM events WHERE observed_ms BETWEEN ? AND ? AND kind='check_fail' LIMIT 1""",
                      (max(oldest, bounds[0]), min(received, bounds[-1]))).fetchone():
            loops, struggled = find_loops(
                events(struggle.LOOP_KINDS, max(oldest, bounds[0] - struggle.LOOP_GAP_MS),
                       min(received, bounds[-1])), received,
                parts)
            loops = [loop for loop in loops if loop["end_ms"] >= bounds[0]]
            for project, spent in struggled.items():
                projects[project]["struggle_ms"] = spent
    return {"projects": list(projects.values()), "paused": paused, "loops": loops}


class Ingest(BaseHTTPRequestHandler):
    def log_message(self, *_args):
        pass

    def setup(self):
        self.request.settimeout(4)
        super().setup()

    def reply(self, code, body):
        encoded = json.dumps(body, separators=(",", ":")).encode()
        self.send_bytes(code, "application/json", encoded)

    def send_bytes(self, code, content_type, body):
        self.send_response(code)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.send_header("Referrer-Policy", "no-referrer")
        self.send_header("X-Content-Type-Options", "nosniff")
        self.send_header("Content-Security-Policy", "default-src 'none'; script-src 'self'; "
                         "style-src 'unsafe-inline'; font-src data:; img-src data:; connect-src 'self'; frame-ancestors 'none'; "
                         "base-uri 'none'; form-action 'none'")
        self.end_headers()
        self.wfile.write(body)

    def check_host(self):
        if self.headers.get_all("Host") == [self.server.host]:
            return True
        self.reply(403, {"error": "use the loopback address"})
        return False

    def do_GET(self):
        if not self.check_host():
            return
        path, _, query = self.path.partition("?")
        if path in self.server.assets and not query:
            content_type, body = self.server.assets[path]
            return self.send_bytes(200, content_type, body)
        if path == EDITOR_ACTIVITY and not query:
            if not hmac.compare_digest(self.headers.get("Authorization", "").encode(),
                                       self.server.editor_authorization):
                return self.reply(401, {"error": "invalid editor code"})
            return self.reply(200, {"ready": True})
        if path not in {"/v1/dashboard/week", DASHBOARD_EDITOR, DASHBOARD_SYNC}:
            return self.reply(404, {"error": "unknown endpoint"})
        if not hmac.compare_digest(self.headers.get("Authorization", "").encode(),
                                   self.server.dashboard_authorization):
            return self.reply(401, {"error": "dashboard link expired"})
        if path == DASHBOARD_EDITOR and not query:
            return self.reply(200, {"code": self.server.editor_code})
        if path == DASHBOARD_SYNC and not query:
            try:
                with closing(connect(self.server.state)) as db:
                    report = tandem_sync.status(db)
                return self.reply(200, report)
            except sqlite3.Error:
                return self.reply(503, {"error": "Sync settings are unavailable."})
        if path != "/v1/dashboard/week":
            return self.reply(404, {"error": "unknown endpoint"})
        received = now_ms()
        if not re.fullmatch(r"bounds=[0-9]{1,14}(?:,[0-9]{1,14}){7}", query):
            return self.reply(400, {"error": "invalid week"})
        bounds = tuple(map(int, query.removeprefix("bounds=").split(",")))
        if not (received - 37 * DAY_MS <= bounds[0] <= received
                and all(22 * 3_600_000 <= right - left <= 26 * 3_600_000
                        for left, right in pairwise(bounds))):
            return self.reply(400, {"error": "invalid week"})
        try:
            body = self.server.dashboard_week(bounds, received)
        except sqlite3.Error:
            return self.reply(503, {"error": "local journal unavailable"})
        try:
            tools = self.server.recent_tools(received)
        except sqlite3.Error:
            tools = {}
        self.reply(200, {**body, "tools": tools, "editor_setup": EDITOR_EXTENSION in self.server.assets,
                         "editor_observed": self.server.editor_seen.is_set()})

    def do_POST(self):
        if not self.check_host():
            return
        if self.path == DASHBOARD_PROJECTS:
            return self.save_project()
        if self.path == DASHBOARD_SYNC:
            return self.change_sync()
        if self.path == DASHBOARD_EVIDENCE:
            return self.preview_evidence()
        if self.path == DASHBOARD_CAPTURE:
            return self.change_capture()
        if self.path == DASHBOARD_CLAIMS:
            return self.claim_evidence()
        if self.path not in (HEARTBEATS, HEARTBEATS + ".bulk", *EDITOR_ROUTES) and not self.path.startswith(HOOK_ACTIVITY):
            return self.reply(404, {"error": "unknown endpoint"})
        source = self.path.removeprefix(HOOK_ACTIVITY) if self.path.startswith(HOOK_ACTIVITY) else None
        if source is not None and source not in HOOK_SOURCES:
            return self.reply(404, {"error": "unknown endpoint"})
        authorization = self.headers.get("Authorization", "").encode()
        editor = self.path in EDITOR_ROUTES and hmac.compare_digest(authorization, self.server.editor_authorization)
        if not editor and (self.path in (TASK_OUTCOME, VIEWPORT_ACTIVITY) or
                           not hmac.compare_digest(authorization, self.server.authorization)):
            return self.reply(401, {"error": "invalid token"})
        cursor_prompt = False
        try:
            length = int(self.headers.get("Content-Length", "0"))
            limit = 32_768 if self.path in (TASK_OUTCOME, VIEWPORT_ACTIVITY, CHECK_ACTIVITY, HAND_EDIT) else MAX_BODY
            if not 0 < length <= limit:
                return self.reply(413, {"error": "invalid request size"})
            received = now_ms()
            if source is not None:
                stamps = self.headers.get_all(HOOK_RECEIVED, [])
                if len(stamps) > 1 or (stamps and not re.fullmatch(r"[0-9]{1,20}", stamps[0])):
                    raise ValueError("invalid hook timestamp")
                if stamps:
                    observed = int(stamps[0])
                    if observed > received:
                        raise ValueError("invalid hook timestamp")
                    received = observed
            payload = json.loads(self.rfile.read(length))
            if source == "cursor":
                cursor_prompt = isinstance(payload, dict) and payload.get("hook_event_name") == "beforeSubmitPrompt"
            with closing(connect(self.server.state)) as db:
                code, body = self.ingest(payload, db, received, source)
        except (ValueError, RecursionError):
            code, body = 400, {"error": "invalid observation"}
        except JournalFull:
            code, body = 507, {"error": "local journal is full"}
        except sqlite3.Error:
            code, body = 503, {"error": "local journal unavailable"}
        if source == "cursor" and code < 500:
            body = {"continue": True} if cursor_prompt else {}
        self.reply(code, body)

    def dashboard_post(self):
        return (self.headers.get_all("Origin") == [f"http://{self.server.host}"]
                and hmac.compare_digest(self.headers.get("Authorization", "").encode(),
                                        self.server.dashboard_authorization))

    def change_capture(self):
        if not self.dashboard_post():
            return self.reply(403, {"error": "Open the current private dashboard link to change tracking."})
        try:
            length = int(self.headers.get("Content-Length", "0"))
            if not 0 < length <= 64 or self.headers.get_content_type() != "application/json":
                raise ValueError("invalid capture request")
            payload = json.loads(self.rfile.read(length))
            if not isinstance(payload, dict) or set(payload) != {"paused"} or type(payload["paused"]) is not bool:
                raise ValueError("invalid capture state")
        except (ValueError, RecursionError):
            return self.reply(400, {"error": "Invalid tracking request."})
        try:
            with closing(connect(self.server.state)) as db:
                set_capture_paused(db, payload["paused"])
        except sqlite3.Error:
            return self.reply(503, {"error": "Could not change tracking. Try again."})
        self.reply(200, payload)

    def preview_evidence(self):
        if not self.dashboard_post():
            return self.reply(403, {"error": "Open the current private dashboard link to preview evidence."})
        try:
            length = int(self.headers.get("Content-Length", "0"))
            if not 0 < length <= MAX_EVIDENCE_REQUEST or self.headers.get_content_type() != "application/json":
                raise ValueError("invalid request size or type")
            request = json.loads(self.rfile.read(length))
        except (ValueError, RecursionError):
            return self.reply(400, {"error": "Choose a valid Tandem evidence request."})
        try:
            with closing(connect(self.server.state)) as db, db:
                db.execute("BEGIN")
                packet = tandem_sync.evidence_packet(db, request, now_ms(), read_report)
        except tandem_sync.SyncError as error:
            return self.reply(400, {"error": str(error)})
        except sqlite3.Error:
            return self.reply(503, {"error": "Could not read the local journal. Try again."})
        self.reply(200, packet)

    def claim_evidence(self):
        """List open claims, preview what this device can add to one, or send what was previewed."""
        if not self.dashboard_post():
            return self.reply(403, {"error": "Open the current private dashboard link to send evidence."})
        try:
            length = int(self.headers.get("Content-Length", "0"))
            if not 0 < length <= 3 * tandem_sync.MAX_CLAIMS_BODY or self.headers.get_content_type() != "application/json":
                raise ValueError("invalid request size or type")
            request = json.loads(self.rfile.read(length))
            action = request["action"]
            if action not in ("list", "preview", "send"):
                raise ValueError("unknown action")
        except (ValueError, KeyError, TypeError, RecursionError):
            return self.reply(400, {"error": "Invalid evidence request."})
        try:
            with closing(connect(self.server.state)) as db:
                if action == "send":
                    config = tandem_sync.configuration(db)
                    if config is None:
                        raise tandem_sync.SyncError("Pair this recorder with your account first.")
                    result = tandem_sync.send_packets(config, request.get("claim"), request.get("packets"))
                else:
                    config, claims = tandem_sync.open_claims(db)
                    if action == "list":
                        result = {"claims": claims}
                    else:
                        claim = next((claim for claim in claims if claim["id"] == request.get("claim")), None)
                        if claim is None:
                            raise tandem_sync.SyncError("That claim is no longer open for evidence.")
                        with db:
                            db.execute("BEGIN")
                            result = tandem_sync.claim_packets(db, config, claim, now_ms(), read_report)
        except tandem_sync.SyncError as error:
            return self.reply(400, {"error": str(error)})
        except (KeyError, TypeError):
            return self.reply(502, {"error": "The server sent an unexpected claim."})
        except sqlite3.Error:
            return self.reply(503, {"error": "Could not read the local journal. Try again."})
        self.reply(200, result)

    def change_sync(self):
        if not self.dashboard_post():
            return self.reply(403, {"error": "Open the current private dashboard link to manage sync."})
        try:
            length = int(self.headers.get("Content-Length", "0"))
            if not 0 < length <= 16_384 or self.headers.get_content_type() != "application/json":
                return self.reply(400, {"error": "Invalid sync request."})
            payload = json.loads(self.rfile.read(length))
        except (ValueError, RecursionError):
            return self.reply(400, {"error": "Invalid sync request."})
        if not self.server.pairing_lock.acquire(blocking=False):
            return self.reply(409, {"error": "A sync change is in progress. Try again."})
        try:
            with closing(connect(self.server.state)) as db:
                if payload == {"disconnect": True}:
                    tandem_sync.unpair(db)
                    result = {"origin": None}
                elif payload == {"retry": True}:
                    result = tandem_sync.status(db)
                    self.server.sync_wake.set()
                else:
                    token, = db.execute("SELECT token FROM settings").fetchone()
                    result = tandem_sync.dashboard_pair(db, token.encode(), payload, now_ms())
                    if "folders" not in result:
                        self.server.sync_wake.set()
        except (ValueError, tandem_sync.SyncError) as error:
            return self.reply(400, {"error": str(error)})
        except sqlite3.Error:
            return self.reply(503, {"error": "Could not save sync settings. Try again with the same code."})
        finally:
            self.server.pairing_lock.release()
        self.reply(200, result)

    def save_project(self):
        if not self.dashboard_post():
            return self.reply(403, {"error": "Open the current private dashboard link to manage project folders."})
        try:
            length = int(self.headers.get("Content-Length", "0"))
            if not 0 < length <= 26_000 or self.headers.get_content_type() != "application/json":
                return self.reply(400, {"error": "Invalid project details."})
            payload = json.loads(self.rfile.read(length))
        except (ValueError, RecursionError):
            return self.reply(400, {"error": "Invalid project details."})
        if not isinstance(payload, dict) or set(payload) not in ({"label", "root"}, {"project", "root"}):
            return self.reply(400, {"error": "Invalid project details."})
        moving = "project" in payload
        try:
            with closing(connect(self.server.state)) as db, db:
                if moving:
                    project = payload["project"]
                    if not isinstance(project, str) or not re.fullmatch(r"[a-f0-9]{32}", project):
                        raise ValueError("Choose a tracked project.")
                    label = move_project(db, project, project_root(payload["root"]))
                    if label is None:
                        return self.reply(404, {"error": "This project is no longer tracked."})
                else:
                    row = project_row(payload["label"], payload["root"])
                    db.execute("INSERT INTO projects VALUES (?, ?, ?)", row)
                    label = row[1]
        except ValueError as error:
            return self.reply(400, {"error": str(error)})
        except sqlite3.IntegrityError:
            return self.reply(409, {"error": "This name or folder is already tracked."})
        except (OSError, sqlite3.Error):
            return self.reply(503, {"error": "Could not save the project. Try again."})
        self.reply(200 if moving else 201, {"label": label})

    def ingest(self, payload, db, received, hook_source=None):
        def find(raw_path, projects):
            return locate(db, raw_path, projects)

        if self.path in (TASK_OUTCOME, CHECK_ACTIVITY):
            if self.path == TASK_OUTCOME:
                record_task(db, payload, received)
                check = task_check(payload)
            else:
                check = editor_check(payload)
            token, projects = settings(db)
            project = find(payload["folder"], projects) if check else None
            if project:
                # With no recent input at this computer, you probably did not start the command.
                idle = self.server.input_idle_ms()
                source = "vscode-unclear" if idle is not None and idle > PROMPT_IDLE_MS else "vscode"
                event = check_event(source, check, project, token, received)
                append_events(db, [event], received, awake_ms())
            return 201, {"data": {}}
        if hook_source is not None:
            token, projects = settings(db)
            events = harness_event(payload, hook_source, projects, token, received, find)
            if any(event.kind == "human_turn" for event in events) and preference(db, "presence_check", "on") == "on":
                idle = self.server.input_idle_ms()
                # Nobody has touched this computer for a while, so software sent the prompt.
                if idle is not None and idle > PROMPT_IDLE_MS:
                    events = [event for event in events if event.kind != "human_turn"]
            append_events(db, events, received, awake_ms())
            return 201, {"data": {}}
        bulk = self.path.endswith(".bulk")
        if bulk and (not isinstance(payload, list) or not 0 < len(payload) <= MAX_BATCH):
            raise ValueError("invalid heartbeat batch")
        _, projects = settings(db)
        events, responses = [], []
        for row in payload if bulk else [payload]:
            try:
                if self.path == HAND_EDIT:
                    event = explicit_interaction(row, projects, received, find=find)
                    event = event and event._replace(kind="edit")
                elif self.path in (EDITOR_ACTIVITY, PRESENCE_ACTIVITY, VIEWPORT_ACTIVITY):
                    focus = self.headers.get_all("X-Tandem-Focus", [])
                    if len(focus) > 1:
                        raise ValueError("repeated editor focus marker")
                    if self.path == VIEWPORT_ACTIVITY and not focus:
                        raise ValueError("missing editor focus marker")
                    event = explicit_interaction(row, projects, received, *focus,
                                                 find=project_for if self.path == VIEWPORT_ACTIVITY else find)
                    if self.path == PRESENCE_ACTIVITY:
                        idle = self.server.input_idle_ms() if event else None
                        event = presence_event(event, idle)
                    elif self.path == VIEWPORT_ACTIVITY and event:
                        idle = self.server.input_idle_ms()
                        event = presence_event(event, idle, maximum=VIEWPORT_IDLE_MS, kind="viewport")
                else:
                    event = heartbeat(row, projects, received, find)
            except ValueError:
                if not bulk:
                    raise
                responses.append([{"error": "invalid observation"}, 400])
                continue
            if event:
                events.append(event)
            responses.append([{"data": {}}, 201])

        inserted = append_events(db, events, received, awake_ms())
        if inserted and self.path in {EDITOR_ACTIVITY, PRESENCE_ACTIVITY}:
            self.server.editor_seen.set()
        # A filtered heartbeat is acknowledged so the upstream queue can discard it.
        if bulk:
            return 202, {"responses": responses}
        return 201, {"data": {}}


class Recorder(ThreadingHTTPServer):
    daemon_threads = False

    def server_bind(self):
        # HTTPServer.server_bind looks up this machine's name, which nothing here uses and which can take
        # half a minute on macOS. Setup would give up before the recorder answered.
        TCPServer.server_bind(self)
        self.server_name, self.server_port = self.server_address[:2]

    def __init__(self, state, port):
        with closing(connect(state)) as db:
            token, _ = settings(db)
        self.authorization = b"Basic " + base64.b64encode(token.encode())
        editor_token = hmac.digest(token.encode(), b"tandem-editor-v1", "sha256").hex()
        self.editor_authorization = b"Bearer " + editor_token.encode()
        self.editor_seen = ThreadEvent()
        self.dashboard_key = token_urlsafe(32)
        self.dashboard_authorization = f"Bearer {self.dashboard_key}".encode()
        self.assets = {
            "/": ("text/html; charset=utf-8", (ROOT / "Tandem_Dashboard.html").read_bytes()),
            "/poc/dashboard.js": ("text/javascript; charset=utf-8", (ROOT / "poc/dashboard.js").read_bytes()),
        }
        extension = ROOT / "poc" / "vscode" / "tandem-recorder.vsix"
        if extension.is_file():
            self.assets[EDITOR_EXTENSION] = ("application/octet-stream", extension.read_bytes())
        self.state = state
        self.next_purge = time.monotonic()
        # server_close runs if binding fails, so what it touches has to exist first.
        self.dashboard_db = None
        self.presence = None
        self.presence_lock = Lock()
        super().__init__(("127.0.0.1", port), Ingest)
        self.host = "127.0.0.1" if self.server_port == 80 else f"127.0.0.1:{self.server_port}"
        self.editor_code = f"{self.server_port}:{editor_token}"
        self.dashboard_cache = None
        self.dashboard_lock = Lock()
        self.pairing_lock = Lock()
        self.sync_wake = ThreadEvent()
        self.request_slots = BoundedSemaphore(12)
        self.presence_unavailable = False
        self.next_idle_read = 0.0
        # Wayland's idle events carry no time, so they have to be read soon after they happen.
        self.reads_idle_events = sys.platform.startswith("linux") and bool(os.environ.get("WAYLAND_DISPLAY"))

    def input_idle_ms(self):
        with self.presence_lock:
            if self.presence_unavailable:
                return None
            try:
                if self.presence is None:
                    self.presence = PresenceMonitor()
                return self.presence.read()
            except OSError:
                if self.presence is None:
                    self.presence_unavailable = True
                return None

    def process_request(self, request, client_address):
        if not self.request_slots.acquire(blocking=False):
            self.shutdown_request(request)
            return
        try:
            super().process_request(request, client_address)
        except BaseException:
            self.request_slots.release()
            raise

    def process_request_thread(self, request, client_address):
        try:
            super().process_request_thread(request, client_address)
        finally:
            self.request_slots.release()

    def recent_tools(self, received):
        """Which editors and agents have reported in the last week, newest first."""
        with closing(connect(self.state)) as db:
            return dict(db.execute("""SELECT source, max(observed_ms) FROM events WHERE observed_ms >= ?
                GROUP BY source ORDER BY max(observed_ms) DESC""", (received - 7 * DAY_MS,)))

    def dashboard_week(self, bounds, received):
        with self.dashboard_lock:
            if self.dashboard_db is None:
                self.dashboard_db = connect(self.state, check_same_thread=False)
            # Independent hooks commit to SQLite without using the dashboard connection.
            revision, = self.dashboard_db.execute("PRAGMA data_version").fetchone()
            oldest, = self.dashboard_db.execute(
                "SELECT min(observed_ms) FROM events WHERE observed_ms >= ?", (received - RETENTION_MS,)
            ).fetchone()
            key = (bounds, revision, oldest, received // 60_000)
            if self.dashboard_cache is None or self.dashboard_cache[0] != key:
                body = week_summary(self.dashboard_db, bounds, received)
                if bounds[0] <= received < bounds[-1]:
                    body["local_task_counts_30_utc_days"] = local_task_totals(self.dashboard_db, received)
                self.dashboard_cache = (key, body)
            return self.dashboard_cache[1]

    def server_close(self):
        super().server_close()
        if self.dashboard_db is not None:
            self.dashboard_db.close()
        with self.presence_lock:
            if self.presence is not None:
                try:
                    self.presence.close()
                except OSError:
                    pass

    def service_actions(self):
        if self.reads_idle_events and time.monotonic() >= self.next_idle_read:
            self.next_idle_read = time.monotonic() + 5
            self.input_idle_ms()
        if time.monotonic() >= self.next_purge:
            self.next_purge = time.monotonic() + 3600
            try:
                with closing(connect(self.state)) as db, db:
                    purge(db, now_ms())
            except sqlite3.Error:
                self.next_purge = time.monotonic() + 60

    def handle_error(self, request, client_address):
        # Avoid dumping request data or connection details from IO failures.
        pass


def ingest_hook(state, source):
    # A hook must never slow down, change or block the harness that calls it, whatever goes wrong here.
    cursor_prompt = False
    try:
        received = now_ms()
        raw = sys.stdin.buffer.read(MAX_HOOK_INPUT + 1)
        if len(raw) > MAX_HOOK_INPUT or source not in HOOK_SOURCES:
            return
        payload = json.loads(raw)
        cursor_prompt = isinstance(payload, dict) and payload.get("hook_event_name") == "beforeSubmitPrompt"
        payload = slim_payload(payload, source)
        body = json.dumps(payload, separators=(",", ":")).encode()
        if len(body) > MAX_BODY:
            return
        try:
            from http.client import HTTPConnection, HTTPException
            from urllib.parse import urlsplit

            link = (state / "dashboard.url").read_text(encoding="ascii")
            port = urlsplit(link).port or DEFAULT_PORT
            with closing(connect(state)) as db:
                token, projects = settings(db)
            connection = HTTPConnection("127.0.0.1", port, timeout=0.15)
            try:
                connection.request("POST", HOOK_ACTIVITY + source, body, {
                    "Authorization": "Basic " + base64.b64encode(token.encode()).decode(),
                    "Content-Type": "application/json", "Content-Length": str(len(body)),
                    HOOK_RECEIVED: str(received),
                })
                response = connection.getresponse()
                response.read()
                if 200 <= response.status < 500:
                    return
            finally:
                connection.close()
        except (FileNotFoundError, HTTPException, OSError, ValueError, sqlite3.Error):
            pass
        with closing(connect(state)) as db:
            token, projects = settings(db)
            events = harness_event(payload, source, projects, token, received,
                                   lambda raw_path, known: locate(db, raw_path, known))
            append_events(db, events, received, awake_ms())
    except Exception:  # noqa: BLE001 - failing quietly is the contract
        pass
    finally:
        # Cursor and Gemini read a JSON answer. Everyone else must get no output at all.
        if source == "cursor":
            print('{"continue": true}' if cursor_prompt else '{}')
        elif source == "gemini":
            print("{}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--state", type=Path, help="journal folder (default: your Tandem data folder)")
    commands = parser.add_subparsers(dest="command", required=True)
    init = commands.add_parser("init")
    init.add_argument("--project", action="append", nargs=2, default=[], metavar=("LABEL", "ROOT"))
    serve = commands.add_parser("serve")
    serve.add_argument("--port", type=int, help="default: the port setup chose, or 8765")
    serve.add_argument("--quiet", action="store_true", help="keep the dashboard link out of console output")
    hook = commands.add_parser("hook")
    hook.add_argument("source", nargs="?", default="")
    hook.add_argument("--managed", action="store_true", help=argparse.SUPPRESS)
    commands.add_parser("token")
    commands.add_parser("dashboard", help="show the running recorder's private dashboard link")
    startup = commands.add_parser("autostart", help="change whether the recorder starts at sign-in")
    startup.add_argument("mode", choices=["enable", "disable"])
    tracking = commands.add_parser("tracking", help="control local capture even when the server is stopped")
    tracking.add_argument("action", choices=["status", "pause", "resume"])
    commands.add_parser("report")
    commands.add_parser("purge")
    pair = commands.add_parser("pair", help="opt in to account sync")
    pair.add_argument("origin")
    pair.add_argument("--map", action="append", nargs=2, required=True, metavar=("LOCAL_LABEL", "PROJECT_ID"))
    commands.add_parser("sync", help="send pending daily summaries now")
    commands.add_parser("unpair", help="stop this device from uploading new summaries")
    evidence = commands.add_parser("evidence", help="preview observation counts for selected audit windows")
    evidence.add_argument("request", type=Path)
    setup = commands.add_parser("setup", help="connect every supported editor and agent on this computer")
    setup.add_argument("--yes", action="store_true", help="apply without asking")
    setup.add_argument("--dry-run", action="store_true", help="show what would change and stop")
    setup.add_argument("--only", help="comma-separated tool names to set up")
    setup.add_argument("--skip", help="comma-separated tool names to leave alone")
    setup.add_argument("--also-wakatime", action="store_true",
                       help="also send an existing WakaTime or Hackatime setup's editor activity to Tandem")
    setup.add_argument("--no-auto-projects", action="store_true", help="only track folders you add yourself")
    setup.add_argument("--remote", action="store_true",
                       help="you prompt from another device (SSH, phone), so skip the local-input check")
    uninstall = commands.add_parser("uninstall", help="remove Tandem's hooks, plugins and sign-in entry")
    uninstall.add_argument("--purge-data", action="store_true", help="also delete the local journal")
    uninstall.add_argument("--yes", action="store_true")
    commands.add_parser("doctor", help="check each connection and when it last reported")
    ignore = commands.add_parser("ignore", help="stop tracking a project and never add it again")
    ignore.add_argument("folder", type=Path)
    try:
        args = parser.parse_args()
    except SystemExit:
        # Exit status 2 would block a prompt in some harnesses, so a hook that fails to parse still exits 0.
        if "hook" in sys.argv[1:]:
            return 0
        raise
    if args.command == "hook":
        ingest_hook(args.state or default_state(), args.source)
        return 0
    if args.command in ("setup", "uninstall", "doctor"):
        import tandem_setup

        return tandem_setup.run(args)
    args.state = args.state or default_state()
    try:
        if args.command == "init":
            initialize(args.state, args.project)
        elif args.command == "serve":
            port = args.port
            if port is None:
                with closing(connect(args.state)) as db:
                    port = int(preference(db, "port", str(DEFAULT_PORT)))
            if not 0 <= port <= 65535:
                serve.error("port must be between 0 and 65535")
            with Recorder(args.state, port) as server:
                link = f"http://{server.host}/#key={server.dashboard_key}"
                write_private(args.state / "dashboard.url", link)
                # The editor extension reads this, so there is no code to copy.
                write_private(args.state / "editor.code", server.editor_code)
                write_private(args.state / "recorder.pid", str(os.getpid()))
                if not args.quiet:
                    print(f"Tandem dashboard (private link) {link}", flush=True)
                worker = tandem_sync.start_worker(args.state, connect, read_report, now_ms, server.sync_wake)
                try:
                    server.serve_forever()
                finally:
                    worker.set()
                    server.sync_wake.set()
        elif args.command == "dashboard":
            try:
                link = (args.state / "dashboard.url").read_text(encoding="ascii")
            except FileNotFoundError:
                print("Start the recorder with serve to get a dashboard link.", file=sys.stderr)
                return 1
            if not re.fullmatch(r"http://127\.0\.0\.1(?::[0-9]{1,5})?/#key=[A-Za-z0-9_-]{43}", link):
                raise ValueError("invalid dashboard link")
            print(link)
        elif args.command == "autostart":
            with closing(connect(args.state)):
                autostart.configure(args.state, Path(__file__).resolve().with_name("tandem.py"), args.mode == "enable")
            print("The recorder will start at your next sign-in." if args.mode == "enable" else
                  "Removed the sign-in entry for the recorder.")
        elif args.command == "tracking":
            with closing(connect(args.state)) as db:
                if args.action != "status":
                    set_capture_paused(db, args.action == "pause")
                print("Local tracking is paused." if capture_paused(db) else "Local tracking is enabled.")
        elif args.command == "ignore":
            with closing(connect(args.state)) as db:
                print(ignore_folder(db, args.folder))
        elif args.command == "pair":
            with closing(connect(args.state)) as db:
                _, projects = settings(db)
                ids = {label: project for project, label, _ in projects}
                if len({label for label, _ in args.map}) != len(args.map) or any(label not in ids for label, _ in args.map):
                    raise ValueError("unknown or repeated local project label")
                mapping = {ids[label]: project for label, project in args.map}
                print("Paired projects send start and end times and a human-support flag. This includes retained activity.")
                tandem_sync.configure(db, args.origin, getpass("Device key: ").strip(), mapping)
        elif args.command == "evidence":
            with args.request.open("rb") as file:
                raw = file.read(MAX_EVIDENCE_REQUEST + 1)
            if len(raw) > MAX_EVIDENCE_REQUEST:
                raise ValueError("invalid request size")
            with closing(connect(args.state)) as db, db:
                db.execute("BEGIN")
                packet = tandem_sync.evidence_packet(db, json.loads(raw), now_ms(), read_report)
            print(json.dumps(packet, indent=2))
        elif args.command == "unpair":
            with closing(connect(args.state)) as db:
                tandem_sync.unpair(db)
            print("Sync is off on this device. Manage previously synced data in your account.")
        elif args.command == "sync":
            with closing(connect(args.state)) as db:
                sent = tandem_sync.upload(db, read_report, now_ms())
            print(f"Synced {sent} updated days")
        elif args.command == "report":
            print(json.dumps(report(args.state), indent=2))
        else:
            with closing(connect(args.state)) as db, db:
                if args.command == "token":
                    print(settings(db)[0])
                else:
                    db.execute("DELETE FROM events")
                    db.execute("DELETE FROM task_counts")
                    db.commit()
                    db.execute("PRAGMA wal_checkpoint(TRUNCATE)")
                    db.execute("VACUUM")
    except tandem_sync.SyncError as error:
        print(error, file=sys.stderr)
        return 1
    except KeyboardInterrupt:
        return 0
    except (ValueError, OSError, sqlite3.Error) as error:
        print(f"Tandem command failed ({type(error).__name__}). Check the state directory and inputs.",
              file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
