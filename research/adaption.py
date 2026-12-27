# SPDX-License-Identifier: AGPL-3.0-only
"""Convert Adaption Labs synthetic activity JSONL to a Tandem research dataset."""

import argparse
from collections import Counter
from hashlib import sha256
import json
from pathlib import Path
from uuid import UUID

CLASSES = {"eligible_human", "eligible_delegated", "routine", "absence", "unknown", "unrelated"}
SPLITS = ("test", "calibration", "train")
PRESENCE = {"device_lock": "lock", "device_unlock": "unlock", "device_idle": "idle", "device_resume": "resume"}
ACTIVITY = {"human_edit": "edit", "human_review": "read", "human_test": "test", "human_preview": "evaluate"}


def unpack(value):
    return json.loads(value) if isinstance(value, str) else value


def parse(line):
    row = json.loads(line)
    answer = unpack(row["enhanced_completion"])
    text = row["enhanced_prompt"]
    prompt, _ = json.JSONDecoder().raw_decode(text[text.index("{"):])
    session = unpack(prompt.get("input", prompt))
    version = session["schema_version"]
    if session["synthetic"] is not True or version not in ("tandem.synthetic.activity.v1", "tandem.synthetic.activity.v2"):
        raise ValueError("wrong schema")
    compact = version == "tandem.synthetic.activity.v2"
    if compact:
        output = answer
    else:
        if unpack(answer["input"]) != session:
            raise ValueError("prompt mismatch")
        output = answer["output"]
    meta = output["metadata"]
    if meta["split"] not in SPLITS or not all(
        isinstance(session[k], str) and session[k] for k in ("builder_id", "session_id")
    ):
        raise ValueError("invalid identity")
    start, end = session["start_ms"], session["end_ms"]
    if type(start) != int or type(end) != int or not 0 <= start < end <= 4102444800000:
        raise ValueError("invalid bounds")
    if not isinstance(session["events"], list) or not isinstance(output["labels"], list):
        raise ValueError("invalid session")
    last = start
    for event in session["events"]:
        at, duration = event["timestamp_ms"], event.get("duration_ms")
        if event["actor"] not in ("human", "agent", "system", "unknown") or not isinstance(event["event_type"], str):
            raise ValueError("invalid event")
        if any(event.get(k) is not None and not isinstance(event[k], str)
               for k in ("device_id", "project_id", "task_id", "operation_id")):
            raise ValueError("invalid event ID")
        if type(at) != int or not last <= at <= end:
            raise ValueError("invalid event time")
        if duration is not None and (type(duration) != int or not 0 <= duration <= min(end - at, 86400000)):
            raise ValueError("invalid duration")
        if event.get("success") is not None and type(event["success"]) != bool:
            raise ValueError("invalid result")
        last = at
    totals, labels = Counter(), []
    for span in output["labels"]:
        a = span.get("from_ms", start) if compact else span["from_ms"]
        b, name = span["to_ms"], span["class"]
        if type(a) != int or type(b) != int or a != start or not a < b <= end or name not in CLASSES:
            raise ValueError("invalid label")
        labels.append({"from_ms": a, "to_ms": b, "class": name})
        totals[name] += b - a
        start = b
    reported = output.get("totals_ms", totals) if compact else output["totals_ms"]
    if (start != end or not reported.keys() <= CLASSES
            or any(type(t) != int for t in reported.values()) or totals != Counter(reported)):
        raise ValueError("inconsistent totals")
    return session, labels, meta


def events(session, number):
    """Translate observed evidence only. No payload text or original IDs leave the importer."""
    ids, runs = {}, {}

    def token(value):
        return ids.setdefault(value, len(ids) + 1)

    for seq, e in enumerate(session["events"], 1):
        kind, actor = e["event_type"], e["actor"]
        duration, success = e.get("duration_ms"), e.get("success")
        project, task = e.get("project_id"), e.get("task_id")
        operation = f"op{token(e['operation_id'])}" if e.get("operation_id") else f"event{seq}"
        key = (project, task)
        if kind in PRESENCE:
            actor, name, payload = "unknown", "presence.change", dict(state=PRESENCE[kind])
        elif not project:
            continue
        elif kind in ("test_end", "build_end"):
            actor = actor if actor in ("human", "agent") else "unknown"
            name = "test.result" if kind == "test_end" else "build.result"
            payload = dict(outcome="ran" if success is None else "pass" if success else "fail")
        elif actor == "human":
            if kind in ACTIVITY and duration:
                surface = "preview" if kind == "human_preview" else "editor"
                name, payload = "human.activity.span", dict(surface=surface, activity=ACTIVITY[kind])
            elif kind in ("human_edit", "artifact_change"):
                name, payload = "artifact.change", dict(category="source")
            elif kind == "human_prompt":
                name, payload = "human.prompt.submit", dict(turn_id=operation)
            elif kind in ("human_terminal", "terminal_activity"):
                name, payload = "terminal.run.start", dict(operation_id=operation)
            elif kind in ("human_review", "human_intervention"):
                name, payload = "human.intervention", dict(kind="review" if kind == "human_review" else "interrupt")
            elif kind in ("project_focus", "project_blur"):
                name, payload = "focus.sample", dict(surface="editor", focused=kind == "project_focus")
            elif kind == "human_preview":
                name, payload = "preview.activity", dict(surface="preview", interaction="view")
            elif kind == "human_test":
                name, payload = "test.result", dict(outcome="ran")
            else:
                continue
        elif actor == "agent":
            if kind == "agent_run_start":
                runs[key] = f"run{seq}"
                name, payload = "agent.run.start", dict(harness="synthetic")
            elif kind == "agent_run_end":
                name = "agent.run.end"
                payload = dict(status="unknown" if success is None else "completed" if success else "failed")
            elif kind in ("agent_file_change", "artifact_change"):
                name, payload = "artifact.change", dict(category="source")
            elif kind in ("agent_tool_start", "agent_tool_end"):
                name, payload = kind.replace("_", "."), dict(tool="other", operation_id=operation)
                if kind == "agent_tool_end":
                    payload["result"] = "unknown" if success is None else "ok" if success else "error"
            else:
                continue
        else:
            continue
        event = dict(schema_version=1, sequence=seq, occurred_at_ms=e["timestamp_ms"],
                     event_id=str(UUID(int=(number << 32) + seq)), boot_id=str(UUID(int=number)),
                     device_id=str(UUID(int=token(e.get("device_id")))), source_version="1.0.0",
                     source_id=actor, event_type=name, actor=actor, payload=payload,
                     actor_basis={"human": "observed_interaction", "agent": "native_agent_event",
                                  "unknown": "unknown"}[actor], project_basis="workspace")
        if kind not in PRESENCE:
            event["project_id"] = str(UUID(int=token(project)))
            if task:
                event["root_task_id"] = f"task{token(task)}"
            if key in runs and (actor == "agent" or name == "human.intervention"):
                event["run_id"] = runs[key]
        if name == "human.activity.span":
            event["duration_ms"] = duration
        if kind == "agent_run_end":
            runs.pop(key, None)
        yield event


def convert(lines, out):
    counts, candidates, versions = Counter(), [], set()
    for n, line in enumerate(lines, 1):
        try:
            session, labels, meta = parse(line)
            observed = list(events(session, n))
            if not observed:
                counts["no mapped events"] += 1
                continue
            keys = {("builder", session["builder_id"]), ("session", session["session_id"]),
                    ("pattern", tuple(e["event_type"] for e in observed))}
            if meta.get("counterfactual_group"):
                keys.add(("group", meta["counterfactual_group"]))
            bucket = sha256(session["builder_id"].encode()).digest()[0]
            versions.add(session["schema_version"])
            candidates.append((meta["split"], bucket, keys, n, session["session_id"],
                               session["end_ms"], observed, labels))
        except (ValueError, KeyError, TypeError, AttributeError, OverflowError):
            counts["invalid"] += 1
    # Some exports omit calibration. Reserve about one fifth of training builders before filtering overlaps.
    reserve = not any(row[0] == "calibration" for row in candidates)
    sessions, held = [], set()
    out.mkdir()
    for split in SPLITS:
        current = set()
        for group, bucket, keys, n, session_id, cutoff, observed, labels in candidates:
            if reserve and group == "train" and bucket < 51:
                group = "calibration"
            if group != split:
                continue
            if keys & held:
                counts["split overlap"] += 1
                continue
            if ("session", session_id) in current:
                counts["reused session"] += 1
                continue
            current.update(keys)
            # One weight per source split so hundreds of short scripts cannot outvote whole days.
            entry = dict(builder=f"adaption-{split}", split=split, events=f"{n}.events.jsonl",
                         labels=f"{n}.labels.json", cutoff_ms=cutoff)
            (out / entry["events"]).write_text("".join(json.dumps(e) + "\n" for e in observed))
            (out / entry["labels"]).write_text(json.dumps(labels))
            sessions.append(entry)
            counts[split] += 1
        held.update(current)
    if not all(counts[s] for s in SPLITS):
        raise ValueError(f"need usable examples in all three splits, got {dict(counts)}")
    version = next(iter(versions)).split(".")[-1] if len(versions) == 1 else "mixed"
    dataset = dict(schema="tandem.dataset.v1", name=f"adaption-{version}", data="synthetic", sessions=sessions)
    (out / "dataset.json").write_text(json.dumps(dataset))
    return counts


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("input", type=Path)
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    with args.input.open() as lines:
        print(json.dumps(convert(lines, args.out)))
