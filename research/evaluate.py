# SPDX-License-Identifier: AGPL-3.0-only
"""How far each way of counting lands from the known answer, day by day.

Reads a labelled dataset (as `tandem-research model synthetic` writes one), replays every held-out day through the
server's own code, up to the same cutoff the feature export used, and judges each count only on labelled time:
unlabelled time, or time labelled "unknown", is neither right nor wrong. It stops if a replay reports a broken
invariant. The simple rule it has to beat is a timeout: count the
gap between two of the person's acts when it is short enough. Its timeout is chosen on the calibration days, so it
gets the same fair chance as the model.

    python3 research/evaluate.py data/ --bundle bundle/ --trust key/trust.json

On made-up days this says how well something recovers the generator's assumptions, and nothing about real work.
"""

import argparse
import json
import subprocess
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
# What counts as the person doing something, as the server's `human_initiated` has it.
ACTS = {
    "human.activity.span",
    "human.prompt.submit",
    "human.intervention",
    "artifact.change",
    "terminal.run.start",
    "test.result",
    "preview.activity",
    "research.activity",
}
TIMEOUTS_MINUTES = (2, 5, 10, 15, 20, 30)
HUMAN = ("eligible_human",)
BOTH = ("eligible_human", "eligible_delegated")
# The name shown, the key in a replay's output, and the classes that method is meant to count.
METHODS = (
    ("strict-v1", "strict-v1", HUMAN),
    ("strict-v2", "strict-v2", HUMAN),
    ("delegated-v2", "delegated-v2", BOTH),
    ("model, person only", "learned_human", HUMAN),
    ("model, with delegated", "learned_delegated", BOTH),
)


def acts(events):
    return sorted(
        (e["occurred_at_ms"], e["occurred_at_ms"] + e.get("duration_ms", 0))
        for e in events
        if e["actor"] == "human" and e["event_type"] in ACTS
    )


def run_history(events):
    """Summarize sorted observations. A fast follow-up needs the same directed task and project."""
    tasks, runs, completed = set(), {}, {}
    execution = [0., 0.]
    prompts = repeats = repeated_minutes = 0
    for e in events:
        at, kind = e["occurred_at_ms"], e["event_type"]
        task = e.get("project_id"), e.get("root_task_id")
        if kind == "human.prompt.submit" and e["actor"] == "human":
            prompts += 1
            if all(task):
                tasks.add(task)
                if task in completed:
                    end, minutes = completed.pop(task)
                    if 0 <= at - end <= 60000:
                        repeats += 1
                        repeated_minutes += minutes
        if e["actor"] == "agent" and e.get("run_id"):
            run = (*task, e["device_id"], e["run_id"])
            if kind == "agent.run.start":
                runs[run] = at, task in tasks
                completed.pop(task, None)
            elif kind == "agent.run.end" and run in runs:
                start, asked = runs.pop(run)
                minutes = (at - start) / 60000
                execution[int(asked)] += minutes
                if asked:
                    completed[task] = at, minutes
    return prompts, len(tasks), execution, repeats, repeated_minutes


def retry_heavy(events, cutoff):
    ordered = sorted((e for e in events if e["occurred_at_ms"] < cutoff),
                     key=lambda e: (e["occurred_at_ms"], e["event_id"]))
    prompts, _, _, repeats, _ = run_history(ordered)
    return repeats >= 3 and repeats * 2 > prompts


def timeout_spans(spans, minutes):
    """The stretches a timeout rule would count."""
    limit, out = minutes * 60_000, []
    for start, end in spans:
        if out and start - out[-1][1] <= limit:
            out[-1][1] = max(out[-1][1], end)
        else:
            out.append([start, end])
    return out


def judged(counted, labels, classes):
    """Right, wrong and missed milliseconds, on labelled time only."""
    right = wrong = missed = 0
    for label in labels:
        if label["class"] == "unknown":
            continue
        got = sum(max(min(b, label["to_ms"]) - max(a, label["from_ms"]), 0) for a, b in counted)
        if label["class"] in classes:
            right += got
            missed += max(label["to_ms"] - label["from_ms"] - got, 0)
        else:
            wrong += got
    return {"right_ms": right, "wrong_ms": wrong, "missed_ms": missed}


def load(root, session):
    events = [json.loads(line) for line in (root / session["events"]).read_text().splitlines() if line.strip()]
    return events, json.loads((root / session["labels"]).read_text())


def summary(days):
    """Per day, on labelled time: how far off the total is, which way, and how much of it sits on the right time."""
    errors = [(d["wrong_ms"] - d["missed_ms"]) / 60_000 for d in days]
    right, wrong, missed = (sum(d[k] for d in days) for k in ("right_ms", "wrong_ms", "missed_ms"))
    return {
        "days": len(days),
        "off_by_minutes": round(sum(map(abs, errors)) / len(errors), 1),
        "bias_minutes": round(sum(errors) / len(errors), 1),
        "counted_over_actual": round((right + wrong) / (right + missed), 3) if right + missed else None,
        "precision": round(right / (right + wrong), 3) if right + wrong else None,
        "recall": round(right / (right + missed), 3) if right + missed else None,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("data", type=Path)
    parser.add_argument("--bundle", type=Path)
    parser.add_argument("--trust", type=Path)
    parser.add_argument("--retry-model", type=Path, help="research bundle and trust directory for rapid follow-ups")
    parser.add_argument("--server", type=Path, default=REPO / "target/release/tandem-server")
    parser.add_argument("--days", type=int, default=0, help="score at most this many days")
    parser.add_argument("--split", default="test", choices=("test", "calibration"),
                        help="which days to score; settle any setting on calibration, then look at test once")
    args = parser.parse_args()
    if args.retry_model and not (args.bundle and args.trust):
        parser.error("--retry-model requires a reference --bundle and --trust")
    routed = 0
    sessions = json.loads((args.data / "dataset.json").read_text())["sessions"]

    tuning = []
    for session in (s for s in sessions if s["split"] == "calibration"):
        events, labels = load(args.data, session)
        tuning.append((acts(events), labels))
    if not tuning:
        sys.exit("the dataset has no calibration days to choose the timeout on")

    def timeout_error(minutes):
        found = (judged(timeout_spans(spans, minutes), labels, HUMAN) for spans, labels in tuning)
        return sum(abs(d["wrong_ms"] - d["missed_ms"]) for d in found)

    best = min(TIMEOUTS_MINUTES, key=timeout_error)

    test = [s for s in sessions if s["split"] == args.split]
    if args.days:
        test = test[:: max(len(test) // args.days, 1)][: args.days]
    results, labelled, observed = {}, 0, 0
    for session in test:
        events, labels = load(args.data, session)
        counted = {f"timeout {best} min": judged(timeout_spans(acts(events), best), labels, HUMAN)}
        # A day on which nothing was recorded counts as nothing, every way.
        if events:
            command = [str(args.server), "replay", str(args.data / session["events"]),
                       "--labels", str(args.data / session["labels"]), "--cutoff-ms", str(session["cutoff_ms"])]
            if args.bundle:
                bundle, trust = args.bundle, args.trust
                if args.retry_model and retry_heavy(events, session["cutoff_ms"]):
                    bundle, trust = args.retry_model / "bundle", args.retry_model / "trust.json"
                    routed += 1
                command += ["--model-dir", str(bundle), "--model-trust", str(trust)]
            replay = json.loads(subprocess.run(command, check=True, capture_output=True, text=True).stdout)
            broken = {name: part["broken"] for name, part in replay.items() if isinstance(part, dict) and part.get("broken")}
            if broken:
                sys.exit(f"{session['events']}: a count broke its own rules: {broken}")
            labelled += replay["annotation"]["labelled_ms"]
            observed += replay["annotation"]["observed_span_ms"]
        else:
            replay = None
        for name, key, classes in METHODS:
            if key.startswith("learned") and not args.bundle:
                continue
            counted[name] = replay[key]["against_labels"] if replay else judged([], labels, classes)
        # The builder's pseudonym ends in what their tools record.
        kind = session["builder"].rsplit("-", 1)[-1]
        for name, day in counted.items():
            results.setdefault(name, {}).setdefault("all", []).append(day)
            results[name].setdefault(kind, []).append(day)

    report = {name: {kind: summary(days) for kind, days in kinds.items()} for name, kinds in results.items()}
    report["annotation"] = {"labelled_over_observed_span": round(labelled / observed, 3) if observed else None}
    if args.retry_model:
        report["annotation"]["retry_sessions"] = routed
    print(json.dumps(report, indent=1))


if __name__ == "__main__":
    main()
