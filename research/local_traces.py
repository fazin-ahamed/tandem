#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Turns this computer's coding-agent logs into Tandem events, for looking at unattended work.

Reads T3 Code, Claude Code, Codex, Qoder, OpenCode, Copilot CLI, Cline and omp history. Only times, kinds of event and who started a turn are
kept: no prompt, answer, command, output or path is written. Names are replaced with salted hashes, and the salt
is thrown away. The output is still a record of when you worked, so keep it out of repositories and don't share it.

    python3 local_traces.py --out <folder outside any repository> [--names]

Writes events.jsonl (readable by `tandem-server replay`) and summary.json. `--names` also writes names.json, the
folder name behind each hashed project, so you can recognise your own work when labelling it. Nothing here is a label: it shows what
happened, not whether an unattended stretch deserved credit.
"""

import argparse
import collections
import hashlib
import json
import os
import secrets
import sqlite3
import sys
import uuid
from datetime import datetime
from pathlib import Path

HOME = Path.home()
SALT = secrets.token_bytes(16)
IDLE_MS = 15 * 60_000


def opaque(*parts):
    return hashlib.sha256(SALT + "\0".join(map(str, parts)).encode()).hexdigest()[:32]


def ident(*parts):
    return str(uuid.UUID(opaque(*parts)))


def ms(value):
    if isinstance(value, (int, float)):
        return int(value if value > 1e11 else value * 1000)
    if isinstance(value, str):
        try:
            return int(datetime.fromisoformat(value.replace("Z", "+00:00")).timestamp() * 1000)
        except ValueError:
            return None
    return None


def records(path):
    with open(path, errors="replace") as handle:
        for line in handle:
            try:
                value = json.loads(line)
            except ValueError:
                continue
            if isinstance(value, dict):
                yield value


def category(name):
    name = (name or "").lower()
    if name in ("edit", "write", "multiedit", "notebookedit", "apply_patch", "filechange", "file_change"):
        return "edit"
    if name in ("read", "imageview", "view_image"):
        return "read"
    if name in ("grep", "glob", "search", "file_search"):
        return "search"
    if name in ("bash", "shell", "exec", "exec_command", "write_stdin", "eval", "command_execution", "commandexecution"):
        return "shell"
    if name.startswith("web"):
        return "web"
    if name in ("task", "agent", "subagent", "delegate_task"):
        return "subagent"
    return "other"


class Session:
    """One conversation with one agent, as a time-ordered list of what happened in it."""

    def __init__(self, source, native, project):
        self.source, self.native, self.project = source, native, project
        self.items = []  # (at_ms, kind, detail)

    def add(self, at, kind, detail=None):
        if at is not None:
            self.items.append((at, kind, detail))


def cline_records(root):
    for path in sorted(root.glob("*/*.messages.json")):
        try:
            data = json.loads(path.read_text())
        except (ValueError, FileNotFoundError):
            continue  # Cline may still be writing its snapshot.
        origin = data.get("origin") or {}
        for m in data.get("messages", []):
            yield {"type": m.get("role"), "sessionId": data.get("sessionId"), "message": m,
                   "timestamp": m.get("ts"), "cwd": path.parent.name,
                   "isSidechain": origin.get("mode") != "user" or bool(origin.get("parentThreadId"))}


def claude_like(source, root):
    """Normalize Claude-style tool calls and results, including user-role tool replies."""
    sessions = {}
    rows = cline_records(root) if source == "cline" else (
        r for path in sorted(root.rglob("*.jsonl")) for r in records(path)
    )
    for r in rows:
        native = r.get("sessionId")
        if r.get("type") not in ("user", "assistant") or not native:
            continue
        if r.get("entrypoint") in ("t3-code", "sdk-ts"):
            continue  # T3 started it, and T3's own record says who typed
        session = sessions.setdefault(native, Session(source, native, r.get("cwd")))
        at = ms(r.get("timestamp"))
        content = (r.get("message") or {}).get("content")
        blocks = [b for b in content if isinstance(b, dict)] if isinstance(content, list) else []
        if r["type"] == "assistant":
            session.add(at, "activity")
            for b in blocks:
                if b.get("type") == "tool_use":
                    session.add(at, "tool_start", (b.get("id"), category(b.get("name"))))
            continue
        results = [b for b in blocks if b.get("type") == "tool_result"]
        if results:
            for b in results:
                session.add(at, "tool_end", (b.get("tool_use_id"), "error" if b.get("is_error") else "ok"))
            continue
        if r.get("interruptedByCancel"):
            session.add(at, "interrupt")
            continue
        if r.get("isMeta") or r.get("isCompactSummary"):
            continue
        origin = r.get("origin") or {}
        human = (
            not r.get("isSidechain")
            and not r.get("isDelegatedTask")
            and r.get("promptSource") != "system"
            and origin.get("kind", "human") == "human"
        )
        session.add(at, "human" if human else "injected")
    return list(sessions.values())


def codex(root):
    out = []
    for path in sorted(root.rglob("*.jsonl")):
        session, subagent = None, False
        for r in records(path):
            p = r.get("payload") or {}
            at = ms(r.get("timestamp"))
            if r.get("type") == "session_meta" and session is None:
                if p.get("originator") == "T3 Code":
                    break
                subagent = p.get("thread_source") == "subagent"
                session = Session("codex", p.get("session_id") or p.get("id") or path.stem, p.get("cwd"))
                out.append(session)
            if session is None:
                continue
            kind = p.get("type")
            if kind == "item_completed":
                item = (p.get("item") or {}).get("type")
                if item == "UserMessage":
                    session.add(at, "injected" if subagent else "human")
                else:
                    session.add(at, "activity")
            elif kind in ("custom_tool_call", "function_call"):
                session.add(at, "tool_start", (p.get("call_id"), category(p.get("name"))))
            elif kind in ("custom_tool_call_output", "function_call_output"):
                session.add(at, "tool_end", (p.get("call_id"), "ok"))
            elif kind == "turn_aborted":
                session.add(at, "interrupt")
    return out


def omp(root):
    out = []
    for path in sorted(root.rglob("*.jsonl")):
        if path.name == "changes.jsonl":
            continue
        session = Session("omp", path.stem.split("_")[-1], str(path.parent))
        for r in records(path):
            if r.get("type") == "session":
                session.native = r.get("id") or session.native
                session.project = r.get("cwd") or session.project
            if r.get("type") != "message":
                continue
            m = r.get("message") or {}
            at = ms(r.get("timestamp"))
            role = m.get("role")
            if role == "user":
                typed = m.get("attribution") == "user" and not m.get("synthetic")
                session.add(at, "human" if typed else "injected")
            elif role == "assistant":
                session.add(at, "activity")
                for b in m.get("content") or []:
                    if isinstance(b, dict) and b.get("type") == "toolCall":
                        session.add(at, "tool_start", (b.get("id"), category(b.get("name"))))
            elif role == "toolResult":
                session.add(at, "tool_end", (m.get("toolCallId"), "error" if m.get("isError") else "ok"))
        if session.items:
            out.append(session)
    return out


def opencode(path):
    """Read only the fields needed for attribution. Child sessions and synthetic prompts are automation."""
    if not path.is_file():
        return []
    db = sqlite3.connect(path.resolve().as_uri() + "?mode=ro", uri=True, timeout=1)
    try:
        db.execute("BEGIN")
        sessions = {sid: Session("opencode", sid, cwd)
                    for sid, cwd in db.execute("SELECT id, directory FROM session")}
        for sid, at, role, typed in db.execute("""
            SELECT m.session_id, m.time_created, json_extract(m.data,'$.role'),
                   s.parent_id IS NULL AND EXISTS (
                       SELECT 1 FROM part p WHERE p.message_id=m.id AND json_extract(p.data,'$.type')='text'
                       AND NOT coalesce(json_extract(p.data,'$.synthetic'),0)
                       AND NOT coalesce(json_extract(p.data,'$.ignored'),0))
            FROM message m JOIN session s ON s.id=m.session_id"""):
            if role == "user":
                sessions[sid].add(ms(at), "human" if typed else "injected")
            elif role == "assistant":
                sessions[sid].add(ms(at), "activity")
        for sid, key, name, start, end, status in db.execute("""
            SELECT session_id, id, json_extract(data,'$.tool'), json_extract(data,'$.state.time.start'),
                   json_extract(data,'$.state.time.end'), json_extract(data,'$.state.status')
            FROM part WHERE json_extract(data,'$.type')='tool'"""):
            if sid not in sessions or start is None:
                continue
            sessions[sid].add(ms(start), "tool_start", (key, category(name)))
            if status in ("completed", "error") and end is not None and end >= start:
                sessions[sid].add(ms(end), "tool_end", (key, "ok" if status == "completed" else "error"))
        return [s for s in sessions.values() if s.items]
    finally:
        db.close()


def copilot(root):
    for path in sorted(root.glob("*/events.jsonl")):
        session = None
        for row in records(path):
            data, kind, at = row.get("data") or {}, row.get("type"), ms(row.get("timestamp"))
            if kind == "session.start":
                session = Session("copilot", data.get("sessionId") or path.parent.name, (data.get("context") or {}).get("cwd"))
            elif session and kind == "user.message":
                session.add(at, "injected" if data.get("parentAgentTaskId") or data.get("synthetic") else "human")
            elif session and kind in ("assistant.message", "assistant.turn_start", "assistant.turn_end"):
                session.add(at, "activity")
            elif session and data.get("toolCallId"):
                if kind == "tool.execution_start":
                    session.add(at, "tool_start", (data["toolCallId"], category(data.get("toolName"))))
                elif kind == "tool.execution_complete":
                    session.add(at, "tool_end", (data["toolCallId"], "ok" if data.get("success") is True else "error"))
        if session and session.items:
            yield session


def t3(path):
    """T3's own record, and the native ids of the sessions it drove so they aren't read twice."""
    if not path.exists():
        return [], set()
    db = sqlite3.connect(f"file:{path}?mode=ro", uri=True)
    roots = dict(db.execute("SELECT project_id, workspace_root FROM projection_projects"))
    sessions = {}
    for thread, project, provider in db.execute(
        "SELECT thread_id, project_id, default_provider FROM orchestration_v2_projection_threads"
    ):
        sessions[thread] = Session("t3-code", thread, roots.get(project) or project)
    driven = set()
    for (payload,) in db.execute("SELECT payload_json FROM orchestration_v2_projection_provider_threads"):
        native = (json.loads(payload).get("nativeThreadRef") or {}).get("nativeId")
        if native:
            driven.add(native)
    for thread, payload in db.execute("SELECT thread_id, payload_json FROM orchestration_v2_projection_messages WHERE role = 'user'"):
        m = json.loads(payload)
        typed = m.get("createdBy") == "user" and m.get("creationSource") in ("web", "mobile")
        if thread in sessions:
            sessions[thread].add(ms(m.get("createdAt")), "human" if typed else "injected")
    tools = {"command_execution": "shell", "file_change": "edit", "file_search": "search",
             "web_search": "web", "dynamic_tool": "other", "subagent": "subagent"}
    for item, thread, kind, payload in db.execute(
        "SELECT turn_item_id, thread_id, type, payload_json FROM orchestration_v2_projection_turn_items"
    ):
        session = sessions.get(thread)
        if session is None:
            continue
        p = json.loads(payload)
        start, end = ms(p.get("startedAt")), ms(p.get("completedAt"))
        if kind in tools:
            session.add(start, "tool_start", (item, tools[kind]))
            session.add(end, "tool_end", (item, "error" if p.get("status") == "failed" else "ok"))
        elif kind in ("assistant_message", "reasoning"):
            session.add(start or end, "activity")
            session.add(end, "activity")
        elif kind == "run_interrupt_request":
            session.add(start, "interrupt")
        elif kind == "user_input_request" and p.get("status") == "completed" and p.get("questionAnswer"):
            session.add(end, "human")
        elif kind == "approval_request" and p.get("status") == "completed" and p.get("fullAccessOverride") is False:
            session.add(end, "approve")
    return [s for s in sessions.values() if s.items], driven


def runs_of(session):
    """Turns: from the first sign of the agent working to the last, split by prompts and long silences."""
    runs, current, open_tools = [], None, set()
    for at, kind, detail in sorted(session.items, key=lambda i: i[0]):
        # A long silence ends the turn, unless it was one tool running that long and now reporting back.
        long_tool = kind == "tool_end" and detail[0] in open_tools and current is not None
        quiet = (current is not None and at - current["end"] > IDLE_MS
                 and not (long_tool and at - current["end"] < 6 * 3_600_000))
        if current is not None and (quiet or kind in ("human", "injected", "interrupt")):
            current["status"] = "interrupted" if kind == "interrupt" else "completed"
            runs.append(current)
            current, open_tools = None, set()
        if kind not in ("activity", "tool_start", "tool_end"):
            continue
        if current is None:
            if kind == "tool_end":
                continue
            current = {"start": at, "end": at, "items": [], "status": "unknown"}
        current["end"] = at
        current["items"].append((at, kind, detail))
        if kind == "tool_start":
            open_tools.add(detail[0])
        elif kind == "tool_end":
            open_tools.discard(detail[0])
    if current is not None:
        runs.append(current)
    return runs


def events_of(sessions):
    device, boot = ident("device"), ident("boot")
    out = []

    def event(session, at, kind, actor, payload, run=None):
        row = {
            "schema_version": 1, "event_id": ident("event", len(out)), "device_id": device, "boot_id": boot,
            "source_id": session.source, "source_version": "local-import", "sequence": len(out) + 1,
            "event_type": kind, "actor": actor,
            "actor_basis": "observed_interaction" if actor == "human" else "native_agent_event",
            "project_id": ident("project", session.project), "project_basis": "workspace",
            "session_id": opaque("session", session.native), "root_task_id": opaque("session", session.native),
            "occurred_at_ms": at, "payload": payload,
        }
        if run is not None:
            row["run_id"] = run
        out.append(row)

    for session in sessions:
        for at, kind, _ in session.items:
            if kind == "human":
                event(session, at, "human.prompt.submit", "human", {"turn_id": opaque("turn", session.native, at)})
            elif kind in ("interrupt", "approve"):
                event(session, at, "human.intervention", "human", {"kind": kind})
        for number, run in enumerate(runs_of(session)):
            rid = opaque("run", session.native, number)
            event(session, run["start"], "agent.run.start", "agent", {"harness": session.source}, rid)
            names = {}
            for at, kind, detail in run["items"]:
                if kind == "tool_start":
                    names[detail[0]] = detail[1]
                    event(session, at, "agent.tool.start", "agent",
                          {"tool": detail[1], "operation_id": opaque("op", detail[0])}, rid)
                elif kind == "tool_end" and detail[0] in names:
                    tool = names.pop(detail[0])
                    event(session, at, "agent.tool.end", "agent",
                          {"tool": tool, "operation_id": opaque("op", detail[0]), "result": detail[1]}, rid)
                    if tool == "edit" and detail[1] == "ok":
                        event(session, at, "artifact.change", "agent", {"category": "source"}, rid)
            event(session, max(run["end"], run["start"] + 1), "agent.run.end", "agent", {"status": run["status"]}, rid)
    out.sort(key=lambda e: (e["occurred_at_ms"], e["sequence"]))
    for number, row in enumerate(out):
        row["sequence"] = number + 1
    return out


def union(spans):
    merged = []
    for start, end in sorted(spans):
        if merged and start <= merged[-1][1]:
            merged[-1][1] = max(merged[-1][1], end)
        else:
            merged.append([start, end])
    return merged


def hours(spans):
    return round(sum(end - start for start, end in spans) / 3_600_000, 2)


def without(spans, cover):
    """The parts of `spans` outside `cover`; both are merged and sorted."""
    out = []
    for start, end in spans:
        for left, right in cover:
            if right <= start or left >= end:
                continue
            if left > start:
                out.append([start, left])
            start = right
            if start >= end:
                break
        if start < end:
            out.append([start, end])
    return out


def percentile(values, q):
    ordered = sorted(values)
    return ordered[min(len(ordered) - 1, int(q * len(ordered)))] if ordered else None


def summarize(sessions, events):
    typed = sorted(at for s in sessions for at, kind, _ in s.items if kind in ("human", "approve", "interrupt"))
    executing, by_source, lengths = [], collections.defaultdict(list), []
    followed = unattended_runs = 0
    for session in sessions:
        mine = sorted(at for at, kind, _ in session.items if kind in ("human", "approve", "interrupt"))
        for run in runs_of(session):
            start, end = run["start"], run["end"]
            if end <= start:
                continue
            executing.append((start, end))
            by_source[session.source].append((start, end))
            lengths.append((end - start) / 60_000)
            # Nobody typed anything anywhere from ten minutes before the run ended until it ended.
            if not any(end - 10 * 60_000 <= at <= end for at in typed):
                unattended_runs += 1
                followed += any(end < at <= end + 86_400_000 for at in mine)
    executing = union(executing)
    sources = {}
    for source in sorted({s.source for s in sessions}):
        mine = [s for s in sessions if s.source == source]
        sources[source] = {
            "sessions": len(mine),
            "typed_prompts": sum(kind == "human" for s in mine for _, kind, _ in s.items),
            "agent_or_system_prompts": sum(kind == "injected" for s in mine for _, kind, _ in s.items),
            "tool_calls": sum(kind == "tool_start" for s in mine for _, kind, _ in s.items),
            "execution_hours": hours(union(by_source[source])),
        }
    apart = {}
    for minutes in (5, 10, 30):
        attended = union((at, at + minutes * 60_000) for at in typed)
        apart[f"no_input_for_{minutes}_min"] = hours(without(executing, attended))
    active = union((e["occurred_at_ms"], e["occurred_at_ms"] + 5 * 60_000) for e in events)
    stamp = lambda t: datetime.fromtimestamp(t / 1000).strftime("%Y-%m-%d")
    return {
        "from": stamp(events[0]["occurred_at_ms"]) if events else None,
        "to": stamp(events[-1]["occurred_at_ms"]) if events else None,
        "sources": sources,
        "events": len(events),
        "events_by_type": dict(collections.Counter(e["event_type"] for e in events).most_common()),
        "events_per_active_hour": round(len(events) / max(hours(active), 0.01)),
        "execution_hours": hours(executing),
        "execution_hours_without_input": apart,
        "runs": len(lengths),
        "run_minutes_p50_p90_p99": [round(percentile(lengths, q), 2) if lengths else None for q in (0.5, 0.9, 0.99)],
        "runs_ending_unattended": unattended_runs,
        "of_those_followed_by_input_in_the_same_session_within_a_day": followed,
        "limits": [
            "no editor, terminal, test, browser, focus or lock events: only what agent logs record",
            "reading an agent's work leaves no trace here, so assessment is badly undercounted",
            "a run is inferred as the activity between two prompts, split after 15 silent minutes",
            "one person on their own machines: not labelled, not representative",
        ],
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--names", action="store_true", help="also write the folder name of each project")
    args = parser.parse_args()
    out = args.out.resolve()
    if any((parent / ".git").exists() for parent in [out, *out.parents]):
        sys.exit("choose a folder outside any repository: this is a record of your own work")
    sessions, driven = t3(HOME / ".t3/userdata/statev2.sqlite")
    for found in (
        claude_like("claude-code", HOME / ".claude/projects"),
        claude_like("qoder", HOME / ".qoder/projects"),
        codex(HOME / ".codex/sessions"),
        opencode(HOME / ".local/share/opencode/opencode.db"),
        copilot(HOME / ".copilot/session-state"),
        claude_like("cline", HOME / ".cline/data/sessions"),
        omp(HOME / ".omp/agent/session-transcripts"),
    ):
        sessions += [s for s in found if s.items and s.native not in driven]
    events = events_of(sessions)
    summary = summarize(sessions, events)
    out.mkdir(parents=True, exist_ok=True)
    os.chmod(out, 0o700)
    with open(out / "events.jsonl.part", "w") as handle:
        for row in events:
            handle.write(json.dumps(row) + "\n")
    os.replace(out / "events.jsonl.part", out / "events.jsonl")
    (out / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
    if args.names:
        names = {ident("project", s.project): Path(str(s.project)).name for s in sessions}
        (out / "names.json").write_text(json.dumps(names, indent=2) + "\n")
    else:
        (out / "names.json").unlink(missing_ok=True)
    print(json.dumps(summary, indent=2))


if __name__ == "__main__":
    main()
