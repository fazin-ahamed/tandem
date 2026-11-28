# SPDX-License-Identifier: AGPL-3.0-only
"""Compare fixed reference intervals with Tandem and a two-minute heartbeat cap."""

from contextlib import closing
from itertools import pairwise
from pathlib import Path
from tempfile import TemporaryDirectory

from tandem_core import (DAY_MS, VIEWPORT_IDLE_MS, append_events, connect, explicit_interaction, harness_event, heartbeat,
                    initialize, presence_event, read_report, settings, week_summary)

SECOND = 1000
# Noon UTC so each comparison uses one daily bucket.
ORIGIN = 20_000 * DAY_MS + 12 * 3_600 * SECOND


def ticks(project, start, end, spacing):
    return [(stamp, project) for stamp in range(start, end + 1, spacing)]


def claude(start, stop):
    runs = [(start, "A", "UserPromptSubmit")]
    if stop is not None:
        runs.append((stop, "A", "Stop"))
    return runs


CASES = [
    ("Five minutes of active editing", [(0, 300, "A")],
     ticks("A", 0, 300, 30), ticks("A", 0, 300, 10), [], []),
    ("Twenty-minute edit, read, and agent session", [(0, 600, "A"), (660, 900, "A"), (960, 1200, "B")],
     ticks("A", 0, 480, 30) + ticks("A", 600, 960, 30) + ticks("B", 960, 1200, 30),
     ticks("A", 0, 480, 15) + ticks("A", 660, 900, 15) + ticks("B", 960, 1200, 15), claude(600, 960), []),
    ("Quiet reading with 180-second heartbeat gap", [(0, 300, "A")],
     [(0, "A"), (180, "A"), (300, "A")], [], [],
     [(stamp, "A", "d" * 32) for stamp in range(0, 301, 30)]),
    ("Unattended observed agent", [],
     ticks("A", 0, 300, 30), [], claude(0, 300), []),
    ("Unattended agent with no connected hook", [],
     ticks("A", 0, 300, 30), [], [], []),
    ("Brief project switch between heartbeats", [(0, 60, "A"), (60, 70, "B"), (70, 120, "A")],
     [(0, "A"), (30, "A"), (90, "A"), (120, "A")],
     [(0, "A", "a" * 32), (30, "A", "a" * 32), (60, "B", "b" * 32), (69, "B", "b" * 32),
      (70, "A", "c" * 32), (90, "A", "c" * 32), (120, "A", "c" * 32)], [], []),
    ("Second prompt after interrupted agent", [(0, 30, "A"), (210, 300, "A")],
     [(0, "A"), (30, "A"), (210, "A"), (240, "A"), (270, "A"), (300, "A"), (330, "A")],
     [], claude(30, None) + claude(300, 330), []),
    ("Edit B between AI replies on A", [(120, 160, "B")], [],
     ticks("B", 120, 160, 20), claude(0, 100) + claude(200, 210), []),
    ("Return to A and review before replying", [(120, 160, "B"), (175, 200, "A")], [],
     ticks("B", 120, 160, 20) + [(175, "A")], claude(0, 100) + claude(200, 210), []),
    # Identical receipts, different ground truth: both gaps must stay inferred.
    ("Read the response silently", [(100, 200, "A")], [], [], claude(0, 100) + claude(200, 210), []),
    ("Step away and return to reply", [], [], [], claude(0, 100) + claude(200, 210), []),
    ("Read with focused scrolls and no editor heartbeat", [(0, 18, "A")], [], [], [], [],
     [(0, "A", "a" * 32), (9, "A", "a" * 32), (18, "A", "a" * 32)]),
]


def heartbeat_baseline(points):
    # Hackatime daily summary groups the capped gap under the earlier heartbeat.
    return [(start, min(end, start + 120), project)
            for (start, project), (end, _) in pairwise(sorted(points)) if end > start]


def score(reference, recorded):
    ends = sorted({stamp for start, end, _ in reference + recorded for stamp in (start, end)})
    matched = missed = idle = wrong_project = 0
    for start, end in pairwise(ends):
        expected = [project for left, right, project in reference if left <= start < right]
        actual = [project for left, right, project in recorded if left <= start < right]
        assert len(expected) <= 1 and len(actual) <= 1, "Overlapping intervals in reference or recorded ledger"
        elapsed = end - start
        if expected and expected == actual:
            matched += elapsed
        elif expected and not actual:
            missed += elapsed
        elif actual and not expected:
            idle += elapsed
        elif actual:
            wrong_project += elapsed
    return matched, missed, idle, wrong_project


def replay(root, heartbeats, interactions, hooks, presence=(), viewport=()):
    paths = {project: root / project for project in ("A", "B")}
    for folder in paths.values():
        folder.mkdir()
    state = root / "state"
    initialize(state, paths.items())
    with closing(connect(state)) as db:
        token, projects = settings(db)
        names = {project: name for project, name, _ in projects}
        events = []
        for stamp, name in heartbeats:
            when = ORIGIN + stamp * SECOND
            event = heartbeat({"time": when // SECOND, "type": "file", "entity": str(paths[name] / "main.py")}, projects, when)
            events.append((when, [event]))
        for stamp, name, *focus in interactions:
            when = ORIGIN + stamp * SECOND
            event = explicit_interaction({"file": str(paths[name] / "main.py")}, projects, when, *focus)
            events.append((when, [event]))
        for stamp, name, *focus in presence:
            when = ORIGIN + stamp * SECOND
            event = explicit_interaction({"file": str(paths[name] / "main.py")}, projects, when, *focus)
            events.append((when, [presence_event(event, 0)]))
        for stamp, name, focus in viewport:
            when = ORIGIN + stamp * SECOND
            event = explicit_interaction({"file": str(paths[name] / "main.py")}, projects, when, focus)
            events.append((when, [presence_event(event, 0, maximum=VIEWPORT_IDLE_MS, kind="viewport")]))
        for stamp, name, hook in hooks:
            when = ORIGIN + stamp * SECOND
            payload = {"hook_event_name": hook, "session_id": "fixture-session", "cwd": str(paths[name])}
            events.append((when, harness_event(payload, "claude", projects, token, when)))
        for when, batch in sorted(events, key=lambda item: item[0]):
            assert all(batch)
            append_events(db, batch, when)
        received = max(stamp for stamp, _ in events) + SECOND
        report = read_report(db, received)
        bounds = tuple((ORIGIN // DAY_MS + i) * DAY_MS for i in range(8))
        weekly = week_summary(db, bounds, received)
        assert [(p["id"], p["tracked_ms"], p["human_supported_ms"]) for p in report["projects"]] == [
            (p["id"], sum(p["tracked_ms"]), sum(p["human_supported_ms"])) for p in weekly["projects"]]
        spans = [((row["start_ms"] - ORIGIN) // SECOND, (row["end_ms"] - ORIGIN) // SECOND, names[row["project"]])
                 for row in report["intervals"] if row["project"]]
        assert sum(end - start for start, end, _ in spans) * SECOND == sum(p["tracked_ms"] for p in report["projects"])
        return spans


def main():
    assert score([(0, 10, "A")], [(5, 7, "A"), (7, 10, "B"), (10, 12, "A")]) == (2, 5, 2, 3)
    assert heartbeat_baseline([(0, "A"), (200, "B")]) == [(0, 120, "A")]
    print("| Scenario | Reference work (s) | Capped heartbeats | Tandem |")
    print("|---|---:|---|---|")
    for name, expected, heartbeats, interactions, hooks, presence, *viewport in CASES:
        with TemporaryDirectory(prefix="tandem-pilot-") as directory:
            tandem = replay(Path(directory), heartbeats, interactions, hooks, presence, *viewport)
        truth = sum(end - start for start, end, _ in expected)
        baseline = score(expected, heartbeat_baseline(heartbeats))
        result = score(expected, tandem)
        print(f"| {name} | {truth} | {' / '.join(map(str, baseline))} | {' / '.join(map(str, result))} |")

    print("\n| 30-minute fixture | Reference work (s) | Tandem tracked (s) | Flat AI rule applied to session (s) |")
    print("|---|---:|---:|---:|")
    for name, human_seconds, has_agent in (
        ("Manual implementation and checking", 1_440, False),
        ("AI assistance with ongoing human checking", 1_440, True),
        ("AI assistance followed by unattended execution", 360, True),
    ):
        expected = [(0, human_seconds, "A")]
        points = ticks("A", 0, human_seconds, 20)
        with TemporaryDirectory(prefix="tandem-parity-") as directory:
            tracked = replay(Path(directory), points, points, claude(360, 1_800) if has_agent else [])
        assert score(expected, tracked) == (human_seconds, 0, 0, 0), name
        print(f"| {name} | {human_seconds} | {human_seconds} | {'600' if has_agent else '—'} |")


if __name__ == "__main__":
    main()
