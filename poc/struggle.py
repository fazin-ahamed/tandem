# SPDX-License-Identifier: AGPL-3.0-only
"""Problem loops: how a failing check got worked through.

A loop opens when a test, build or lint check fails. An attempt is a change followed by another run of that check.
It is yours when you did part of it: edited by hand, sent your agent a prompt, or ran the check yourself. A loop is
solved when what failed passes, and left open when the check has not run for LOOP_GAP_MS.

Loops add no time. They say what happened during time the ledger already counted.
"""

LOOP_GAP_MS = 30 * 60_000
CHECK_KINDS = ("check_pass", "check_fail", "check_ran")
CHANGE_KINDS = ("edit", "human_turn", "agent_start")
LOOP_KINDS = (*CHECK_KINDS, *CHANGE_KINDS, "agent_stop")
EDITOR_SOURCES = ("vscode", "vscode-unclear")
# At one timestamp: a finished turn first, then changes, then the check that saw them.
_ORDER = {"agent_stop": 0, **dict.fromkeys(CHANGE_KINDS, 1), **dict.fromkeys(CHECK_KINDS, 2)}


def check_session(category, tool, target, broad):
    return f"{category}|{tool}|{target}|{int(broad)}"


def attempted(run):
    return bool(run["edits"] or run["prompts"] or run["agent"])


def yours(run):
    return attempted(run) and bool(run["edits"] or run["prompts"] or run["by"] == "you")


def problem_loops(events, until_ms):
    """Loops from LOOP_KINDS events (anything with source, kind, project, session and observed_ms)."""
    current, loops, turns = {}, [], {}

    def close(key, outcome):
        loop = current.pop(key)
        del loop["failing"], loop["since"]
        loop["outcome"] = outcome
        loop["active"] = outcome == "open" and until_ms - loop["end_ms"] <= LOOP_GAP_MS
        # One failed run with nothing after it is not yet a loop, unless you may still be on it.
        if len(loop["runs"]) > 1 or loop["active"]:
            loops.append(loop)

    wanted = (event for event in events if event.kind in _ORDER and event.observed_ms <= until_ms)
    for event in sorted(wanted, key=lambda event: (event.observed_ms, _ORDER[event.kind])):
        project, now = event.project, event.observed_ms
        running = turns.setdefault(project, {})
        turn = event.source, event.session
        if event.kind == "agent_stop":
            running.pop(turn, None)
            continue
        if event.kind in CHANGE_KINDS:
            if event.kind == "agent_start":
                running[turn] = now
            for key, loop in current.items():
                if key[0] == project:
                    since = loop["since"]
                    if event.kind == "edit":
                        since["edits"] += 1
                    elif event.kind == "human_turn":
                        since["prompts"] += 1
                    else:
                        since["agent"] = True
            continue
        category, tool, target, broad = event.session.split("|")
        busy = any(now - started <= LOOP_GAP_MS for started in running.values())
        if event.source not in EDITOR_SOURCES:
            by = "agent"
        elif event.source == "vscode" and not busy:
            by = "you"
        else:
            # Agents also run commands in editor terminals.
            by = "unclear"
        key = project, tool
        if key in current and now - current[key]["end_ms"] > LOOP_GAP_MS:
            close(key, "open")
        loop = current.get(key)
        result = event.kind.removeprefix("check_")
        if loop is None:
            if result != "fail":
                continue
            loop = current[key] = {"project": project, "tool": tool, "category": category, "start_ms": now,
                                   "end_ms": now, "runs": [], "failing": set(), "since": None}
            changes = {"edits": 0, "prompts": 0, "agent": False}
        else:
            changes = loop["since"]
            changes["agent"] = changes["agent"] or busy
        loop["runs"].append({"at_ms": now, "result": result, "by": by, **changes})
        loop["since"] = {"edits": 0, "prompts": 0, "agent": False}
        loop["end_ms"] = now
        if result == "fail":
            loop["failing"].add(target)
        elif result == "pass":
            # A pass of the whole suite clears everything. A narrower one clears only its own target.
            if broad == "1":
                loop["failing"].clear()
            else:
                loop["failing"].discard(target)
            if not loop["failing"]:
                close(key, "solved")
    for key in list(current):
        close(key, "open")
    return sorted(loops, key=lambda loop: loop["start_ms"])


def _union_ms(parts):
    total, end = 0, None
    for left, right in sorted(parts):
        if end is None or left > end:
            total, end = total + right - left, right
        elif right > end:
            total, end = total + right - end, right
    return total


def measure(loops, timeline):
    """Adds each loop's attempt counts and the ledger time inside it, and returns your struggle time by project.

    timeline: (start_ms, end_ms, project or None, state, agent projects) parts that don't overlap, in order.
    Your struggle time is your counted time inside loops where at least one attempt was yours. Loops that overlap
    share it, so a second is never counted twice.
    """
    spent = {}
    for loop in loops:
        attempts = [run for run in loop["runs"][1:] if attempted(run)]
        loop["attempts"] = len(attempts)
        loop["your_attempts"] = sum(yours(run) for run in attempts)
        mine, alone = [], 0
        for start, end, project, state, agents in timeline:
            left, right = max(start, loop["start_ms"]), min(end, loop["end_ms"])
            if left >= right:
                continue
            if project == loop["project"]:
                mine.append((left, right))
            elif state == "agent_only_observed" and loop["project"] in agents:
                alone += right - left
        loop["your_ms"] = sum(right - left for left, right in mine)
        loop["agent_alone_ms"] = alone
        if loop["your_attempts"]:
            spent.setdefault(loop["project"], []).extend(mine)
    return {project: _union_ms(parts) for project, parts in spent.items()}
