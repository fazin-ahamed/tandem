# SPDX-License-Identifier: AGPL-3.0-only
"""One unattended cycle: make made-up days, train, score, learn where it is weakest, make more of that, and repeat.

    python3 research/cycle.py run cycle/ --rounds 3
    python3 research/cycle.py run cycle/ --rounds 3 --shadow     # also serve the winner in shadow (needs DATABASE_URL)

Everything here is made up, so the scores only say how well a model recovers this generator's own assumptions.
Nothing is deployed and nothing counts toward anyone's hours. What the cycle does:

* Round 0 trains on a base set and becomes the champion, the baseline every later candidate must beat.
* Each later round measures the champion on one small made-up set per kind of stretch, picks the kind it does worst
  on, makes more days of that kind (a new seed, with the reason written down), trains on everything so far, and
  scores the candidate on a selection set that no training or weakness set shares.
* A candidate becomes champion only if it is clearly better on the selection set, breaks none of its own counting
  rules, and fails no more "same evidence, must not count more" checks than the champion.
* The reserved final set is read once, at the end, for the champion and the baseline.

Budgets: `--rounds`, `--minutes` of wall time, and `--builders`. Create a file called STOP in the folder to end it
after the step in progress. Every round keeps an immutable manifest (seeds, why, digests of the data, rows, model
and the code that made them), and a finished round is never rewritten.
"""

import argparse
import hashlib
import json
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
RESEARCH = REPO / "target/release/tandem-research"
SERVER = REPO / "target/release/tandem-server"
FAMILIES = ("conversation", "hands-on", "reading", "away", "unrelated", "unattended", "retry")
# What each seed is for. They never overlap, so no set is read twice for different purposes.
BASE, SELECTION, FINAL, DIAGNOSTIC, FOCUSED = 1_000, 2_000, 3_000, 4_000, 5_000
MIN_GAIN = 0.005  # F1 on the selection set
MAX_WORSE_MINUTES = 1.0
TOLERANCE_HOURS = 0.01
CODE = ("crates/research/src/synthetic.rs", "research/train.py", "research/evaluate.py", "research/cycle.py")


class Stop(Exception):
    pass


def run(*command, **options):
    done = subprocess.run([str(c) for c in command], capture_output=True, text=True, **options)
    if done.returncode:
        sys.exit(f"{Path(str(command[0])).name} {' '.join(str(c) for c in command[1:3])} failed:\n{done.stderr[-1500:]}")
    return done.stdout


def digest(*paths):
    """One digest over files and folders, by relative name and content."""
    h = hashlib.sha256()
    for path in paths:
        path = Path(path)
        files = sorted(path.rglob("*")) if path.is_dir() else [path]
        for file in (f for f in files if f.is_file()):
            h.update(str(file.relative_to(path if path.is_dir() else path.parent)).encode())
            h.update(file.read_bytes())
    return h.hexdigest()


def synthetic(out, seed, builders, days, focus=None, percent=60):
    command = [RESEARCH, "model", "synthetic", out, "--seed", seed, "--builders", builders, "--days", days]
    if focus:
        command += ["--focus", focus, "--focus-percent", percent]
    run(*command)


def merge(parts, out):
    """Several sets as one. Names get the part's prefix so a builder stays in the one split it was made for."""
    out.mkdir(parents=True)
    sessions = []
    for prefix, folder in parts:
        for session in json.loads((folder / "dataset.json").read_text())["sessions"]:
            for key in ("events", "labels"):
                shutil.copyfile(folder / session[key], out / f"{prefix}-{session[key]}")
                session[key] = f"{prefix}-{session[key]}"
            session["builder"] = f"{prefix}-{session['builder']}"
            sessions.append(session)
    first = json.loads((parts[0][1] / "dataset.json").read_text())
    first.update(name=f"cycle-data-{len(parts):02d}", sessions=sessions)
    (out / "dataset.json").write_text(json.dumps(first, indent=1))


def f1(part):
    p, r = part["precision"] or 0, part["recall"] or 0
    return 2 * p * r / (p + r) if p + r else 0.0


def score(data, bundle=None, trust=None, split="test", days=0):
    """The model's lane that may count delegated work, and the rules it has to beat, on labelled time only."""
    command = [sys.executable, REPO / "research/evaluate.py", data, "--split", split]
    if days:
        command += ["--days", days]
    if bundle:
        command += ["--bundle", bundle, "--trust", trust]
    report = json.loads(run(*command))
    out = {name: report[name]["all"] for name in report if name != "annotation"}
    return out


def train(data, work, key_dir, name):
    """Rows, a tree, a signed bundle and its report. Refuses to sign unless the runtime reproduces the trainer."""
    work.mkdir(parents=True)
    run(SERVER, "export-features", data, "--out", work / "rows.jsonl")
    run(sys.executable, REPO / "research/train.py", work / "rows.jsonl", "--out", work / "tree.json",
        "--parity", work / "parity.json")
    run(RESEARCH, "model", "package", "--rows", work / "rows.jsonl", "--tree", work / "tree.json",
        "--parity", work / "parity.json", "--key", key_dir / "signing.seed", "--out", work / "bundle",
        "--name", name, "--delegation", "--report", work / "report.json")
    run(RESEARCH, "model", "verify", work / "bundle", "--trust", key_dir / "trust.json")
    return work / "bundle"


def replay(events, bundle, trust, cutoff):
    return json.loads(run(SERVER, "replay", events, "--model-dir", bundle, "--model-trust", trust,
                          "--cutoff-ms", cutoff))


def variants(events):
    """Same evidence with something taken away or added that must not make a model count more."""
    last = max(e["occurred_at_ms"] for e in events)
    first = min(e["occurred_at_ms"] for e in events)
    late = first + (last - first) * 2 // 3
    chatter = [dict(e, event_id=f"00000000-0000-4000-8000-{n:012x}", sequence=1_000_000 + n,
                    occurred_at_ms=e["occurred_at_ms"] + 1)
               for n, e in enumerate(x for x in events if x["event_type"] == "agent.run.liveness")]
    return {
        "more agent liveness chatter": sorted(events + chatter, key=lambda e: (e["occurred_at_ms"], e["sequence"])),
        "nothing from the person in the last third": [e for e in events if not (e["actor"] == "human" and e["occurred_at_ms"] >= late)],
        "no person at all": [e for e in events if e["actor"] != "human"],
    }


def invariant_failures(data, bundle, trust, sample):
    """How many of those checks a bundle fails over some test days. Lower is better."""
    sessions = [s for s in json.loads((data / "dataset.json").read_text())["sessions"] if s["split"] == "test"]
    failures = []
    for session in sessions[:: max(len(sessions) // sample, 1)][:sample]:
        events = [json.loads(line) for line in (data / session["events"]).read_text().splitlines() if line.strip()]
        if not events:
            continue
        base = replay(data / session["events"], bundle, trust, session["cutoff_ms"])
        for name, changed in variants(events).items():
            if not changed:  # No events means zero credit, and replay requires at least one event.
                continue
            path = data / "variant.jsonl"
            path.write_text("\n".join(json.dumps(e) for e in changed))
            after = replay(path, bundle, trust, session["cutoff_ms"])
            for lane in ("learned_human", "learned_delegated"):
                if after[lane]["credit_hours"] > base[lane]["credit_hours"] + TOLERANCE_HOURS:
                    failures.append(f"{session['events']}: {lane} counted more with {name}")
            path.unlink()
    return failures


def write_once(path, value):
    if path.exists():
        raise SystemExit(f"{path} already exists; a finished round is never rewritten")
    path.write_text(json.dumps(value, indent=1, sort_keys=True))


def check(root, deadline):
    if (root / "STOP").exists():
        raise Stop("stopped by the STOP file")
    if time.monotonic() > deadline:
        raise Stop("out of time")


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("command", choices=("run",))
    parser.add_argument("root", type=Path)
    parser.add_argument("--rounds", type=int, default=3)
    parser.add_argument("--minutes", type=float, default=60)
    parser.add_argument("--builders", type=int, default=60, help="in the base set; focused sets use half")
    parser.add_argument("--days", type=int, default=3)
    parser.add_argument("--shadow", action="store_true", help="serve the champion in shadow when done (needs DATABASE_URL)")
    args = parser.parse_args()

    root = args.root
    root.mkdir(parents=True, exist_ok=True)
    deadline = time.monotonic() + args.minutes * 60
    for tool in (RESEARCH, SERVER):
        if not tool.exists():
            sys.exit(f"build it first: cargo build --release -p tandem-server -p tandem-research ({tool.name})")
    key = root / "key"
    if not key.exists():
        run(RESEARCH, "model", "keygen", key)
    trust = key / "trust.json"
    code = {name: digest(REPO / name) for name in CODE}
    ledger = root / "ledger.jsonl"

    def note(entry):
        with ledger.open("a") as handle:
            handle.write(json.dumps(entry, sort_keys=True) + "\n")
        print(json.dumps(entry, sort_keys=True), flush=True)

    if (root / "rounds").exists():
        sys.exit(f"{root} already holds rounds, and a finished round is never rewritten: use a new folder")
    sets = root / "sets"
    sets.mkdir(exist_ok=True)

    def made(name, seed, builders, days, focus=None, percent=60):
        folder = sets / name
        if not folder.exists():
            synthetic(folder, seed, builders, days, focus, percent)
        return folder

    base = made("base", BASE, args.builders, args.days)
    selection = made("selection", SELECTION, 40, 3)
    # One small set per kind of stretch, to see which one the champion does worst on.
    diagnostic = {f: made(f"diag-{f}", DIAGNOSTIC + n, 30, 2, f, 70) for n, f in enumerate(FAMILIES)}
    used, chosen = [], [("base", base)]
    champion = baseline = None
    try:
        for n in range(args.rounds + 1):
            check(root, deadline)
            round_dir = root / "rounds" / f"{n:02d}"
            manifest = {"round": n, "code": code, "seeds": {"base": BASE, "selection": SELECTION}}
            if n == 0:
                reason = "the starting point: the usual mix of days"
            else:
                weak = {f: 1 - f1(score(diagnostic[f], champion["bundle"], trust, days=12)["model, with delegated"]) for f in FAMILIES}
                # The weakest kind not asked for twice already, so one hard family cannot take every round.
                order = sorted(FAMILIES, key=lambda f: -weak[f])
                family = next(f for f in order if used.count(f) < 2)
                used.append(family)
                seed = FOCUSED + n
                extra = made(f"focus-{n:02d}-{family}", seed, max(args.builders // 2, 10), args.days, family, 60)
                chosen.append((f"f{n:02d}", extra))
                reason = f"{family} had the highest error ({weak[family]:.3f}) for the champion of round {champion['round']}"
                manifest.update(focus=family, focus_seed=seed, weakness={k: round(v, 4) for k, v in weak.items()})
            manifest["reason"] = reason
            check(root, deadline)
            merged = root / "merged" / f"{n:02d}"
            if merged.exists():
                shutil.rmtree(merged)
            merge([(p, f) for p, f in chosen], merged)
            bundle = train(merged, round_dir, key, f"cycle-{n:02d}")
            manifest["data_digest"] = digest(merged)
            manifest["rows_digest"] = digest(round_dir / "rows.jsonl")
            manifest["model_digest"] = digest(round_dir / "tree.json")
            manifest["bundle_digest"] = digest(bundle)
            check(root, deadline)
            result = score(selection, bundle, trust)
            mine = result["model, with delegated"]
            broken = invariant_failures(selection, bundle, trust, sample=6)
            manifest.update(selection=result, rule_failures=broken)
            candidate = {"round": n, "bundle": bundle, "f1": f1(mine), "off": mine["off_by_minutes"], "broken": len(broken)}
            if champion is None:
                accepted, why = True, "first round"
                baseline = candidate
            else:
                better = candidate["f1"] >= champion["f1"] + MIN_GAIN
                close = candidate["off"] <= champion["off"] + MAX_WORSE_MINUTES
                safe = candidate["broken"] <= champion["broken"]
                accepted = better and close and safe
                why = ("better" if better else f"gain {candidate['f1'] - champion['f1']:+.4f} is under {MIN_GAIN}") \
                    + ("" if close else f"; off by {candidate['off']} min against {champion['off']}") \
                    + ("" if safe else f"; {candidate['broken']} rule failures against {champion['broken']}")
            manifest.update(accepted=accepted, decision=why, f1=round(candidate["f1"], 4))
            write_once(round_dir / "manifest.json", manifest)
            note({"round": n, "reason": reason, "f1": round(candidate["f1"], 4), "off_by_minutes": candidate["off"],
                  "rule_failures": len(broken), "accepted": accepted, "decision": why})
            if accepted:
                champion = candidate
        stopped = None
    except Stop as stop:
        stopped = str(stop)
        note({"stopped": stopped})

    if champion is None:
        sys.exit("nothing finished")
    # The reserved set, once. It never took part in any choice above.
    final = made("final", FINAL, 40, 3)
    summary = {
        "stopped": stopped,
        "champion_round": champion["round"],
        "final_champion": score(final, champion["bundle"], trust),
        "final_baseline_round_0": score(final, baseline["bundle"], trust),
        "note": "made-up days only: this says how well a model recovers the generator, not how anyone works",
    }
    write_once(root / "final.json", summary)
    print(json.dumps(summary, indent=1))
    if args.shadow:
        events = next(s for s in json.loads((final / "dataset.json").read_text())["sessions"] if s["split"] == "test")["events"]
        env = dict(os.environ, TANDEM_CANDIDATE_BUNDLE=str(champion["bundle"]), TANDEM_CANDIDATE_TRUST=str(trust),
                   TANDEM_CANDIDATE_EVENTS=str(final / events))
        out = subprocess.run(["cargo", "test", "-q", "-p", "tandem-server", "--test", "model", "--",
                              "--ignored", "--nocapture", "a_cycle_candidate"], cwd=REPO, env=env, text=True,
                             capture_output=True)
        served = [line for line in out.stdout.splitlines() if line.startswith("shadow:")]
        write_once(root / "shadow.json", {"ok": out.returncode == 0, "served": served[-1] if served else None})
        print(served[-1] if served else out.stdout[-1500:] + out.stderr[-1500:])
        sys.exit(out.returncode)


if __name__ == "__main__":
    main()
