#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Label stretches of your own work and train a model on them, entirely on this computer.

    python3 research/local_traces.py --out ~/tandem-traces --names     # refresh what happened
    python3 research/personal.py label ~/tandem-traces                  # answer a few questions
    python3 research/personal.py train ~/tandem-traces                  # train, sign and score

The model is marked personal: it learned from one person, so it is served only where unrepresentative models are
allowed, and its scores say nothing about anyone else. `label` samples across the last week, spreading evaluation
questions across available days and prioritizing unattended work in training.

Two kinds of label go into training. Yours are the truth. A few rules also label what they can: the two minutes
before a prompt you typed are your work if the agent was silent then, and a long stretch where only the agent did anything is time away. Those
are guesses, they are only ever used to train, and they never score a model.
"""

import argparse
import bisect
import collections
import json
import os
import random
import shutil
import subprocess
import sys
from datetime import date, datetime
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
STRETCH_MS = 10 * 60_000
ANSWERS = {
    "w": ("eligible_human", "working on it myself: editing, reading, testing, thinking"),
    "d": ("eligible_delegated", "the agent was doing my task while I did something else, and I used the result"),
    "r": ("routine", "waiting or busy-work that should not count"),
    "n": ("routine", "the agent ran, but nothing useful came out of it (a loop, a dead end, a wait)"),
    "k": ("eligible_human", "quiet work: reading docs, thinking, reviewing, with little typing"),
    "x": ("unrelated", "doing something unrelated"),
    "a": ("absence", "away"),
}
# Fewer held-out answers than this and a split keeps its made-up days: a score from a handful of answers misleads.
ENOUGH_HELD_OUT = 12
BEFORE_PROMPT_MS = 2 * 60_000
AWAY_MS = 45 * 60_000


def read_events(folder):
    path = folder / "events.jsonl"
    if not path.exists():
        sys.exit(f"no events in {folder}: run research/local_traces.py --out {folder} first")
    with open(path) as handle:
        return [json.loads(line) for line in handle if line.strip()]


def read_labels(folder):
    path = folder / "labels.json"
    return json.loads(path.read_text()) if path.exists() else []


def save(path, value):
    part = path.with_suffix(".part")
    part.write_text(json.dumps(value, indent=1) + "\n")
    os.replace(part, path)


def clock(ms, form="%H:%M"):
    return datetime.fromtimestamp(ms / 1000).strftime(form)


def day_of(ms):
    return datetime.fromtimestamp(ms / 1000).date()


def split_of(day):
    """Whole days are held out, so a stretch is never scored beside its own neighbours."""
    return ("train", "train", "train", "calibration", "test")[day.toordinal() % 5]


def stretches(events, since_ms, taken):
    """Ten-minute stretches with something in them that nobody has answered about."""
    slots = collections.defaultdict(list)
    for event in events:
        at = event["occurred_at_ms"]
        if at >= since_ms:
            slots[at // STRETCH_MS * STRETCH_MS].append(event)
    return {at: found for at, found in slots.items()
            if not any(l["from_ms"] < at + STRETCH_MS and at < l["to_ms"] for l in taken)}


def describe(start, found, typed, names):
    kinds = collections.Counter(e["event_type"] for e in found)
    tools = collections.Counter(e["payload"].get("tool", "other") for e in found if e["event_type"] == "agent.tool.start")
    projects = sorted({names.get(e.get("project_id"), "unnamed project") for e in found})
    before = bisect.bisect_left(typed, start)
    after = bisect.bisect_left(typed, start + STRETCH_MS)
    inside = [clock(e["occurred_at_ms"]) for e in found if e["actor"] == "human"]
    lines = [
        f"{clock(start, '%a %d %b %H:%M')} to {clock(start + STRETCH_MS)}   {', '.join(projects)}",
        f"  you typed or approved: {', '.join(inside) if inside else 'nothing'}",
        f"  agent: {sum(tools.values())} tool calls"
        + (f" ({', '.join(f'{k} {v}' for k, v in tools.most_common(4))})" if tools else "")
        + (f", {kinds['artifact.change']} file edits" if kinds["artifact.change"] else ""),
        "  your last input before: " + (clock(typed[before - 1], "%a %H:%M") if before else "none recorded")
        + "   next after: " + (clock(typed[after], "%a %H:%M") if after < len(typed) else "none recorded"),
    ]
    return "\n".join(lines)


def unattended(found):
    """An agent stretch with no input from you: the kind of ten minutes that is easy to credit and easy to get wrong."""
    return sum(e["actor"] == "agent" for e in found) >= 5 and not any(e["actor"] == "human" for e in found)


def choose(pool, count):
    """Spread evaluation across days. Target unattended work only in training to avoid biasing scores."""
    by_split = collections.defaultdict(list)
    for at in sorted(pool):
        by_split[split_of(day_of(at))].append(at)
    chosen = []
    for split, share in (("test", 0.3), ("calibration", 0.2)):
        days = collections.defaultdict(list)
        for at in by_split[split]:
            days[day_of(at)].append(at)
        remaining = round(count * share)
        while days and remaining:
            for day in random.sample(list(days), min(len(days), remaining)):
                slots = days[day]
                chosen.append(slots.pop(random.randrange(len(slots))))
                remaining -= 1
                if not slots:
                    del days[day]
    quiet = [at for at in by_split["train"] if unattended(pool[at])]
    chosen += random.sample(quiet, min(count // 3, len(quiet), count - len(chosen)))
    rest = sorted(set(by_split["train"]) - set(chosen))
    chosen += random.sample(rest, min(count - len(chosen), len(rest)))
    others = sorted(set(pool) - set(chosen))
    chosen += random.sample(others, min(count - len(chosen), len(others)))
    random.shuffle(chosen)
    return chosen


CONSENT_VERSION = 1
CONSENT_TEXT = """Before you answer, here is exactly what this does.

  Stored here, in this folder, on this computer only:
    your answers (a ten-minute span and one of a few classes), the spans you skipped, and the model trained from them.
  Not stored by this tool: anything you typed, prompts, replies, commands, file names, file contents or web addresses.
  Sent anywhere: nothing. Nothing in this tool uses the network, and the answers are not part of any upload.
  Used for: training a model that is marked personal and scored on your own held-out days. It does not change the hours
    Tandem reports, which follow fixed rules.
  Voluntary: skip any question, stop at any time, and take it all back with `personal.py forget`, which deletes your
    answers and the model. Your traces and your signing key are separate and are not touched by it.
"""


def consent(folder, ask=True):
    """Informed consent, once per folder, recorded with the wording's version. Without it nothing is asked or trained."""
    path = folder / "consent.json"
    if path.exists() and json.loads(path.read_text()).get("version") == CONSENT_VERSION:
        return True
    if not ask:
        return False
    print(CONSENT_TEXT)
    try:
        agreed = input("Type yes to agree, anything else to stop > ").strip().lower() == "yes"
    except EOFError:
        agreed = False
    if agreed:
        save(path, {"version": CONSENT_VERSION, "agreed_on": date.today().isoformat()})
    else:
        print("Nothing was stored.")
    return agreed


def label(folder, count, days):
    if not consent(folder):
        return
    events = read_events(folder)
    labels = read_labels(folder)
    skipped_path = folder / "skipped.json"
    skipped = json.loads(skipped_path.read_text()) if skipped_path.exists() else []
    names_path = folder / "names.json"
    names = json.loads(names_path.read_text()) if names_path.exists() else {}
    newest = max(e["occurred_at_ms"] for e in events)
    pool = stretches(events, newest - days * 86_400_000, labels + skipped)
    if not pool:
        sys.exit("nothing new to ask about in that window; refresh the traces or raise --days")
    typed = sorted(e["occurred_at_ms"] for e in events if e["actor"] == "human")
    print("Answers stay in this folder on this computer. `personal.py forget` deletes them. Skip anything you do not remember.")
    print("What were you doing? Answer for most of the ten minutes.")
    for key, (_, meaning) in ANSWERS.items():
        print(f"  {key}  {meaning}")
    print("  s  don't remember (skip)\n  q  stop\n")
    asked = 0
    for start in choose(pool, count):
        print(describe(start, pool[start], typed, names))
        answer = ""
        while answer not in (*ANSWERS, "s", "q"):
            try:
                answer = input("  > ").strip().lower()
            except EOFError:
                answer = "q"
        if answer == "q":
            break
        span = {"from_ms": start, "to_ms": start + STRETCH_MS}
        if answer == "s":
            skipped.append(span)
            save(skipped_path, skipped)
        else:
            labels.append({**span, "class": ANSWERS[answer][0]})
            save(folder / "labels.json", sorted(labels, key=lambda l: l["from_ms"]))
            asked += 1
        print()
    held = sum(split_of(day_of(l["from_ms"])) == "test" for l in labels)
    print(f"saved {asked} new answers; {len(labels)} in all, {held} on days held out for scoring")


def forget(folder, confirmed):
    """Delete your answers and what was built from them. The traces stay: `local_traces.py` owns those."""
    names = ["labels.json", "skipped.json", "consent.json", "rows.jsonl", "tree.json", "parity.json", "report.json", "dataset", "bundle", "neural.npz", "neural.part"]
    found = [folder / n for n in names if (folder / n).exists()]
    if not found:
        print("nothing to forget")
        return
    for path in found:
        print(f"  {path.name}")
    if not confirmed:
        try:
            if input("delete these? type yes > ").strip().lower() != "yes":
                print("kept")
                return
        except EOFError:
            print("kept")
            return
    if (folder / ".neural.lock").exists():
        import fcntl
        lock = (folder / ".neural.lock").open("a")
        fcntl.flock(lock, fcntl.LOCK_EX)
    else:
        lock = None
    try:
        for name in names:
            path = folder / name
            if path.is_dir():
                shutil.rmtree(path)
            else:
                path.unlink(missing_ok=True)
    finally:
        if lock:
            lock.close()
    print(f"deleted {len(found)} items, which withdraws your consent; your signing key and traces were not touched")


def without(start, end, taken):
    """The parts of [start, end) outside the taken spans."""
    parts = [(start, end)]
    for low, high in taken:
        parts = [piece for a, b in parts for piece in ((a, min(b, low)), (max(a, high), b)) if piece[1] > piece[0]]
    return parts


def guesses(events, answered):
    """What the rules can say. They abstain everywhere else."""
    out, taken = [], [(l["from_ms"], l["to_ms"]) for l in answered]
    human = sorted(e["occurred_at_ms"] for e in events if e["actor"] == "human")

    def add(start, end, name):
        for a, b in without(start, end, taken):
            out.append({"from_ms": a, "to_ms": b, "class": name})
            taken.append((a, b))

    # Only where the agent was silent: otherwise the rule would teach that an agent's work is yours.
    agent = sorted(e["occurred_at_ms"] for e in events if e["actor"] == "agent")
    for e in events:
        if e["event_type"] == "human.prompt.submit":
            at = e["occurred_at_ms"]
            if bisect.bisect_left(agent, at - BEFORE_PROMPT_MS) == bisect.bisect_left(agent, at):
                add(at - BEFORE_PROMPT_MS, at, "eligible_human")
    for before, after in zip(human, human[1:]):
        if after - before >= AWAY_MS:
            # The ends are left alone: reading the last result and coming back both look like silence.
            add(before + 10 * 60_000, after - 10 * 60_000, "absence")
    return sorted(out, key=lambda l: l["from_ms"])


def run(*args):
    done = subprocess.run([str(a) for a in args], capture_output=True, text=True)
    if done.returncode:
        sys.exit(f"{Path(str(args[0])).name} failed:\n{done.stderr.strip()[-2000:]}")
    return done.stdout


def pieces(found, limit=15 << 20):
    """A day's events as lines, in parts no larger than one session may be."""
    part, size = [], 0
    for e in found:
        line = json.dumps(e, separators=(",", ":"))
        if part and size + len(line) + 1 > limit:
            yield part
            part, size = [], 0
        part.append((e["occurred_at_ms"], line))
        size += len(line) + 1
    yield part


def personal_sessions(events, answered, work):
    """Your days as dataset sessions. Your answers and the rules' guesses are kept apart, so each gets its own say."""
    by_day = collections.defaultdict(list)
    for e in events:
        by_day[day_of(e["occurred_at_ms"])].append(e)
    sessions, held = [], collections.Counter()
    guessed = collections.defaultdict(list)
    for g in guesses(events, answered):
        guessed[day_of(g["from_ms"])].append(g)
    for day, found in sorted(by_day.items()):
        split = split_of(day)
        mine = [l for l in answered if day_of(l["from_ms"]) == day]
        groups = [("me", mine)]
        if split == "train":
            groups.append(("rules", guessed[day]))
        parts = list(pieces(found))
        for builder, labels in groups:
            if builder == "me":
                held[split] += len(labels)
            for number, part in enumerate(parts):
                # Each part answers only for its own stretch of the day, so no label is used twice.
                low = part[0][0] if number else 0
                high = parts[number + 1][0][0] if number + 1 < len(parts) else float("inf")
                inside = [{**l, "from_ms": max(l["from_ms"], low), "to_ms": int(min(l["to_ms"], high))}
                          for l in labels if l["from_ms"] < high and l["to_ms"] > low]
                if not inside:
                    continue
                stem = f"{builder}-{day.isoformat()}-{number}"
                (work / f"{stem}.events.jsonl").write_text("\n".join(line for _, line in part))
                (work / f"{stem}.labels.json").write_text(json.dumps(inside))
                sessions.append({
                    "builder": builder, "split": split, "events": f"{stem}.events.jsonl",
                    "labels": f"{stem}.labels.json", "cutoff_ms": part[-1][0] + 86_400_000,
                })
    return sessions, held


def train(folder, bin_dir, name):
    if not consent(folder, ask=False):
        sys.exit("no consent recorded for this folder: run `personal.py label` first, which explains and asks")
    events = read_events(folder)
    answered = read_labels(folder)
    research, server = bin_dir / "tandem-research", bin_dir / "tandem-server"
    for tool in (research, server):
        if not tool.exists():
            sys.exit(f"{tool} is not built: cargo build --release -p tandem-server -p tandem-research")
    work = folder / "dataset"
    shutil.rmtree(work, ignore_errors=True)
    run(research, "model", "synthetic", work, "--seed", "1", "--builders", "40", "--days", "3")
    dataset = json.loads((work / "dataset.json").read_text())
    sessions, held = personal_sessions(events, answered, work)
    scored_on_you = held["test"] >= ENOUGH_HELD_OUT
    for split in ("calibration", "test"):
        if held[split] >= ENOUGH_HELD_OUT:
            dataset["sessions"] = [s for s in dataset["sessions"] if s["split"] != split]
        else:
            # Too few of your own to stand alone: leave them out of this split rather than mix them in.
            sessions = [s for s in sessions if s["split"] != split]
    dataset["sessions"] += sessions
    dataset.update(name=f"personal-{date.today().isoformat()}", data="personal",
                   consent_reference="the owner's own sessions, used on their own computer")
    (work / "dataset.json").write_text(json.dumps(dataset))

    rows, tree, parity, bundle = (folder / n for n in ("rows.jsonl", "tree.json", "parity.json", "bundle"))
    run(server, "export-features", work, "--out", rows)
    builders = {s["builder"] for s in sessions if s["split"] == "train"}
    shares = [f"--share={b}={v}" for b, v in (("me", 0.5), ("rules", 0.2)) if b in builders]
    print(run(sys.executable, REPO / "research/train.py", rows, "--out", tree, "--parity", parity, *shares).strip())
    keys = folder / "key"
    if not (keys / "signing.seed").exists():
        run(research, "model", "keygen", keys)
    # The model in use is replaced only once the new one verifies.
    fresh, fresh_report = folder / "bundle.new", folder / "report.new.json"
    shutil.rmtree(fresh, ignore_errors=True)
    fresh_report.unlink(missing_ok=True)
    run(research, "model", "package", "--rows", rows, "--tree", tree, "--parity", parity, "--key", keys / "signing.seed",
        "--out", fresh, "--name", name, "--delegation", "--report", fresh_report)
    run(research, "model", "verify", fresh, "--trust", keys / "trust.json")
    shutil.rmtree(bundle, ignore_errors=True)
    os.replace(fresh, bundle)
    os.replace(fresh_report, folder / "report.json")
    report = json.loads((folder / "report.json").read_text())
    print(json.dumps(report, indent=2))
    print(f"\nyour answers: {len(answered)}; held out for scoring: {held['test']}")
    if scored_on_you:
        test = [l for l in answered if split_of(day_of(l["from_ms"])) == "test"]
        days = len({day_of(l["from_ms"]) for l in test})
        print(f"scored on {days} held-out day(s)")
        if all(l["class"] in ("eligible_human", "eligible_delegated") for l in test):
            print("No negative examples in this test. It cannot measure false credit for unrelated or absent time.")
    else:
        print(f"scores are still on MADE-UP days: {ENOUGH_HELD_OUT} held-out answers are needed to score on yours")
    replay = run(server, "replay", folder / "events.jsonl", "--model-dir", bundle, "--model-trust", keys / "trust.json")
    print(replay.strip())
    print(f"\nTo see it in your own dashboard, start the server with:\n  TANDEM_MODEL_DIR={bundle}\n"
          f"  TANDEM_MODEL_TRUST={keys / 'trust.json'}\n  TANDEM_MODEL_ALLOW_SYNTHETIC=true\n"
          "  TANDEM_MODEL_MEMBERS=<your member id, the \"id\" in /api/v1/me>")


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = parser.add_subparsers(dest="command", required=True)
    gone = sub.add_parser("forget", help="delete your answers and the model built from them")
    gone.add_argument("folder", type=Path)
    gone.add_argument("--yes", action="store_true", help="do not ask first")
    ask = sub.add_parser("label", help="answer questions about recent stretches of your work")
    ask.add_argument("folder", type=Path)
    ask.add_argument("--count", type=int, default=10)
    ask.add_argument("--days", type=int, default=7, help="how far back to ask about; recent is easier to remember")
    fit = sub.add_parser("train", help="train, sign and score a model from your answers")
    fit.add_argument("folder", type=Path)
    fit.add_argument("--bin", type=Path, default=REPO / "target/release")
    fit.add_argument("--name", default="personal")
    args = parser.parse_args()
    folder = args.folder.expanduser().resolve()
    if any((parent / ".git").exists() for parent in [folder, *folder.parents]):
        sys.exit("keep this outside any repository: it is a record of your own work")
    if args.command == "label":
        if args.count <= 0 or args.days <= 0:
            parser.error("--count and --days must be positive")
        label(folder, args.count, args.days)
    elif args.command == "forget":
        forget(folder, args.yes)
    else:
        train(folder, args.bin.resolve(), args.name)


if __name__ == "__main__":
    main()
