# SPDX-License-Identifier: AGPL-3.0-only
"""Evaluate pinned baselines against two-annotator D1 ground truth."""

import argparse
from dataclasses import dataclass
import json
import math
from pathlib import Path
import random
import shlex
import statistics

from phase0.baselines import hackatime_unique_intervals, kairos_credit_v9

STATES = {"engaged", "not_engaged", "unseen"}
MIN_SESSIONS = 40
MIN_PARTICIPANTS = 20
MIN_SESSION_SECONDS = 7200
MIN_OS_PARTICIPANTS = 4
MIN_LOW_SPEC_PARTICIPANTS = 4
MIN_ACCESSIBILITY_PARTICIPANTS = 4
MIN_OBSERVED_AGREEMENT = 0.80
MIN_COHENS_KAPPA = 0.60
REQUIRED_OS = {"windows", "macos", "linux"}
REQUIRED_SKILLS = {"novice", "expert"}
GOVERNANCE_FIELDS = ("consent_confirmed", "recordings_deleted", "labeling_blinded", "independent_annotations")
SIDECAR_KEYS = {"schema_version", "session_id", "participant_id", "provenance", "duration_seconds", "strata", "annotations"}
PRIVATE_KEYS = {
    "keyidentity", "keycontent", "typedtext", "sourcecode", "prompt", "prompttext",
    "response", "responsetext", "modelresponse", "screenshot", "screenshots", "webcam",
    "clipboard", "clipboardcontents", "windowtitle", "windowtitles", "url", "urls",
    "screenrecording", "recording", "keypress", "keystroke", "keytimings", "keystrokedynamics",
}


def _number(value):
    if isinstance(value, bool) or not isinstance(value, (int, float)) or not math.isfinite(value):
        raise ValueError(f"expected a finite number, got {value!r}")
    return float(value)


def _reject_private_content(value):
    if isinstance(value, list):
        for child in value:
            _reject_private_content(child)
        return
    if not isinstance(value, dict):
        return
    for key, child in value.items():
        normalized = "".join(character for character in key.lower() if character.isalpha())
        if normalized in PRIVATE_KEYS:
            raise ValueError(f"private content field is not allowed: {key}")
        _reject_private_content(child)


def _interval(interval):
    if len(interval) != 2:
        raise ValueError("interval needs start and end")
    start, end = map(_number, interval)
    if end < start:
        raise ValueError("interval ends before it starts")
    return start, end


def union_intervals(intervals):
    ordered = sorted(_interval(interval) for interval in intervals)
    merged = []
    for start, end in ordered:
        if end == start:
            continue
        if merged and start <= merged[-1][1]:
            merged[-1] = (merged[-1][0], max(end, merged[-1][1]))
        else:
            merged.append((start, end))
    return merged


def total_seconds(intervals):
    return sum(end - start for start, end in intervals)


def intersection_seconds(left, right):
    a, b = union_intervals(left), union_intervals(right)
    total = 0.0
    i = j = 0
    while i < len(a) and j < len(b):
        total += max(0.0, min(a[i][1], b[j][1]) - max(a[i][0], b[j][0]))
        if a[i][1] < b[j][1]:
            i += 1
        else:
            j += 1
    return total


@dataclass(frozen=True)
class Consensus:
    truth: list[tuple[float, float]]
    not_truth: list[tuple[float, float]]
    excluded_seconds: float
    observed_agreement: float
    cohens_kappa: float | None
    compared_seconds: float


def consensus_annotations(annotations):
    if len(annotations) != 2:
        raise ValueError("exactly two independent annotations are required")
    names = [item.get("annotator") for item in annotations]
    if not all(names) or names[0] == names[1]:
        raise ValueError("annotators need distinct identities")
    window_maps = []
    for annotation in annotations:
        mapping = {}
        for window in annotation.get("windows", []):
            start, end = _interval((window["start"], window["end"]))
            state = window.get("state")
            if state not in STATES or end == start:
                raise ValueError("invalid annotation window")
            key = (start, end)
            if key in mapping:
                raise ValueError("duplicate annotation window")
            mapping[key] = state
        window_maps.append(mapping)
    if not window_maps[0] or set(window_maps[0]) != set(window_maps[1]):
        raise ValueError("annotators must label identical windows")

    truth = []
    not_truth = []
    excluded = agreed = compared = 0.0
    durations = [{state: 0.0 for state in STATES}, {state: 0.0 for state in STATES}]
    for key in sorted(window_maps[0]):
        start, end = key
        duration = end - start
        states = (window_maps[0][key], window_maps[1][key])
        compared += duration
        agreed += duration if states[0] == states[1] else 0.0
        for index, state in enumerate(states):
            durations[index][state] += duration
        if states == ("engaged", "engaged"):
            truth.append(key)
        elif states == ("not_engaged", "not_engaged"):
            not_truth.append(key)
        else:
            excluded += duration

    expected = sum(
        (durations[0][state] / compared) * (durations[1][state] / compared)
        for state in STATES
    )
    observed = agreed / compared
    kappa = None if expected == 1 else (observed - expected) / (1 - expected)
    return Consensus(union_intervals(truth), union_intervals(not_truth), excluded, observed, kappa, compared)


def percentile(values, probability):
    ordered = sorted(values)
    if not ordered:
        raise ValueError("percentile needs values")
    if not 0 <= probability <= 1:
        raise ValueError("probability must be between zero and one")
    position = (len(ordered) - 1) * probability
    lower = math.floor(position)
    fraction = position - lower
    if lower == len(ordered) - 1:
        return ordered[-1]
    return ordered[lower] + fraction * (ordered[lower + 1] - ordered[lower])


def participant_ratios(sessions, matched_key):
    pooled = {}
    for session in sessions:
        participant = session["participant_id"]
        truth = _number(session["truth_seconds"])
        matched = _number(session[matched_key])
        entry = pooled.setdefault(participant, [0.0, 0.0])
        entry[0] += matched
        entry[1] += truth
    if any(truth <= 0 for _, truth in pooled.values()):
        raise ValueError("every participant needs positive ground-truth engaged time")
    return {participant: matched / truth for participant, (matched, truth) in pooled.items()}


def participant_false_credit(sessions, method):
    pooled = {}
    for session in sessions:
        participant = session["participant_id"]
        matched = _number(session[f"{method}_matched_seconds"])
        false = _number(session[f"{method}_false_credited_seconds"])
        if matched < 0 or false < 0:
            raise ValueError("credited seconds cannot be negative")
        entry = pooled.setdefault(participant, [0.0, 0.0])
        entry[0] += false
        entry[1] += matched + false
    return {participant: false / total for participant, (false, total) in pooled.items() if total > 0}


def bootstrap_intervals(ratios, iterations=5000, seed=20261126):
    if iterations <= 0:
        raise ValueError("bootstrap iterations must be positive")
    participants = sorted(ratios)
    rng = random.Random(seed)
    samples = {"median": [], "p10": [], "mean": []}
    for _ in range(iterations):
        draw = [ratios[participants[rng.randrange(len(participants))]] for _ in participants]
        samples["median"].append(statistics.median(draw))
        samples["p10"].append(percentile(draw, 0.10))
        samples["mean"].append(statistics.mean(draw))
    return {name: (percentile(values, 0.025), percentile(values, 0.975))
            for name, values in samples.items()}


def _method_summary(ratios, iterations, seed):
    values = list(ratios.values())
    return {
        "median": statistics.median(values),
        "p10": percentile(values, 0.10),
        "mean": statistics.mean(values),
        "ci95": bootstrap_intervals(ratios, iterations=iterations, seed=seed),
    }


def _false_credit_summary(sessions, method, iterations, seed):
    ratios = participant_false_credit(sessions, method)
    if not ratios:
        return {"median": None, "p10": None, "mean": None, "ci95": None, "participants": 0}
    summary = _method_summary(ratios, iterations, seed)
    summary["participants"] = len(ratios)
    return summary


def recovery_report(sessions, iterations=5000, seed=20261126):
    hackatime = participant_ratios(sessions, "hackatime_matched_seconds")
    kairos = participant_ratios(sessions, "kairos_matched_seconds")
    if set(hackatime) != set(kairos):
        raise ValueError("methods need identical participants")
    paired = {participant: kairos[participant] - hackatime[participant] for participant in hackatime}
    return {
        "sessions": len(sessions),
        "participants": len(hackatime),
        "methods": {
            "hackatime": {
                **_method_summary(hackatime, iterations, seed),
                "false_credit": _false_credit_summary(sessions, "hackatime", iterations, seed + 3),
            },
            "kairos": {
                **_method_summary(kairos, iterations, seed + 1),
                "false_credit": _false_credit_summary(sessions, "kairos", iterations, seed + 4),
            },
        },
        "paired_kairos_minus_hackatime": _method_summary(paired, iterations, seed + 2),
    }


def session_recovery(session, kairos_runner=None):
    if session.get("schema_version") != 1:
        raise ValueError("unsupported session schema")
    if session.get("provenance") not in {"synthetic", "consented_d1"}:
        raise ValueError("session provenance must be synthetic or consented_d1")
    duration = _number(session.get("duration_seconds"))
    if duration <= 0:
        raise ValueError("session duration must be positive")
    consensus = consensus_annotations(session.get("annotations", []))
    heartbeats = [item.get("time") if isinstance(item, dict) else item for item in session.get("heartbeats", [])]
    hackatime = hackatime_unique_intervals(heartbeats)
    credits = kairos_credit_v9(session.get("kairos_events", []), runner=kairos_runner)
    kairos = [(credit["start"], credit["end"]) for credit in credits]
    truth_seconds = total_seconds(consensus.truth)
    if truth_seconds <= 0:
        raise ValueError("session has no consensused engaged time")
    return {
        "session_id": session["session_id"],
        "participant_id": session["participant_id"],
        "provenance": session["provenance"],
        "strata": session.get("strata", {}),
        "governance": session.get("governance", {}),
        "duration_seconds": duration,
        "compared_seconds": consensus.compared_seconds,
        "annotators": [item["annotator"] for item in session["annotations"]],
        "truth_seconds": truth_seconds,
        "hackatime_matched_seconds": intersection_seconds(hackatime, consensus.truth),
        "kairos_matched_seconds": intersection_seconds(kairos, consensus.truth),
        "hackatime_false_credited_seconds": intersection_seconds(hackatime, consensus.not_truth),
        "kairos_false_credited_seconds": intersection_seconds(kairos, consensus.not_truth),
        "hackatime_credited_seconds": total_seconds(hackatime),
        "kairos_credited_seconds": total_seconds(kairos),
        "observed_agreement": consensus.observed_agreement,
        "cohens_kappa": consensus.cohens_kappa,
        "excluded_seconds": consensus.excluded_seconds,
    }


def _valid_ci95(summary):
    if not isinstance(summary, dict) or not isinstance(summary.get("ci95"), dict):
        return False
    for name in ("median", "p10", "mean"):
        bounds = summary["ci95"].get(name)
        if not isinstance(bounds, (list, tuple)) or len(bounds) != 2:
            return False
        if any(isinstance(value, bool) or not isinstance(value, (int, float)) or not math.isfinite(value) for value in bounds):
            return False
    return True


def phase0_gate(sessions, report):
    failures = set()
    participants = {session.get("participant_id") for session in sessions if session.get("participant_id")}
    real = [session for session in sessions if session.get("provenance") == "consented_d1"]
    if len(sessions) < MIN_SESSIONS:
        failures.add(f"needs at least {MIN_SESSIONS} sessions, found {len(sessions)}")
    if len(participants) < MIN_PARTICIPANTS:
        failures.add(f"needs at least {MIN_PARTICIPANTS} participants, found {len(participants)}")
    if len(real) != len(sessions):
        failures.add("synthetic or mixed data cannot pass Phase 0")
    for method in ("hackatime", "kairos"):
        if not _valid_ci95(report.get("methods", {}).get(method, {})):
            failures.add(f"{method} needs 95 percent participant-bootstrap intervals")

    os_participants = {name: set() for name in REQUIRED_OS}
    low_spec = set()
    accessibility = set()
    harnesses = set()
    skills = set()
    agreements = []
    kappas = []
    for session in sessions:
        identity = session.get("session_id", "unknown session")
        participant = session.get("participant_id")
        if not participant:
            failures.add(f"{identity}: missing participant")
        annotators = session.get("annotators", [])
        if len(annotators) != 2 or len(set(annotators)) != 2:
            failures.add(f"{identity}: needs two distinct annotators")
        governance = session.get("governance", {})
        for field in GOVERNANCE_FIELDS:
            if governance.get(field) is not True:
                failures.add(f"{identity}: missing governance attestation {field}")
        duration = session.get("duration_seconds")
        compared = session.get("compared_seconds")
        if not isinstance(duration, (int, float)) or duration < MIN_SESSION_SECONDS:
            failures.add(f"{identity}: session is shorter than {MIN_SESSION_SECONDS} seconds")
        if duration != compared:
            failures.add(f"{identity}: annotations do not cover the complete session exactly once")
        observed = session.get("observed_agreement")
        kappa = session.get("cohens_kappa")
        if isinstance(observed, (int, float)) and math.isfinite(observed) and isinstance(compared, (int, float)) and compared > 0:
            agreements.append((observed, compared))
        else:
            failures.add(f"{identity}: invalid observed agreement")
        if isinstance(kappa, (int, float)) and math.isfinite(kappa):
            kappas.append(kappa)
        else:
            failures.add(f"{identity}: Cohen's kappa is undefined")

        strata = session.get("strata", {})
        operating_system = strata.get("os")
        if operating_system not in REQUIRED_OS:
            failures.add(f"{identity}: unsupported OS stratum {operating_system!r}")
        else:
            os_participants[operating_system].add(participant)
        harness = strata.get("harness")
        if not harness or harness in {"unknown", "not_measured", "synthetic"}:
            failures.add(f"{identity}: missing harness stratum")
        else:
            harnesses.add(harness)
        skill = strata.get("skill")
        if skill not in REQUIRED_SKILLS:
            failures.add(f"{identity}: missing novice or expert skill stratum")
        else:
            skills.add(skill)
        if strata.get("hardware") == "low_spec":
            low_spec.add(participant)
        if strata.get("accessibility") not in {None, "", "none", "not_measured", "synthetic"}:
            accessibility.add(participant)

    for operating_system, values in sorted(os_participants.items()):
        if len(values) < MIN_OS_PARTICIPANTS:
            failures.add(f"{operating_system} needs {MIN_OS_PARTICIPANTS} participants, found {len(values)}")
    if len(low_spec) < MIN_LOW_SPEC_PARTICIPANTS:
        failures.add(f"needs {MIN_LOW_SPEC_PARTICIPANTS} low-spec participants, found {len(low_spec)}")
    if len(accessibility) < MIN_ACCESSIBILITY_PARTICIPANTS:
        failures.add(f"needs {MIN_ACCESSIBILITY_PARTICIPANTS} accessibility participants, found {len(accessibility)}")
    if len(harnesses) < 3 or "none" not in harnesses:
        failures.add("needs three harness classes including no agent")
    if skills != REQUIRED_SKILLS:
        failures.add("needs novice and expert participants")
    if agreements:
        cohort_agreement = sum(value * weight for value, weight in agreements) / sum(weight for _, weight in agreements)
        if cohort_agreement < MIN_OBSERVED_AGREEMENT:
            failures.add(f"cohort observed agreement {cohort_agreement:.3f} is below {MIN_OBSERVED_AGREEMENT:.2f}")
    if kappas and statistics.median(kappas) < MIN_COHENS_KAPPA:
        failures.add(f"cohort median Cohen's kappa {statistics.median(kappas):.3f} is below {MIN_COHENS_KAPPA:.2f}")

    verdict = "unresolved_without_consented_d1"
    hackatime = report.get("methods", {}).get("hackatime", {})
    if len(real) == len(sessions) and real and _valid_ci95(hackatime):
        lower, upper = hackatime["ci95"]["median"]
        verdict = ("consistent_with_one_third_deflation_not_proven"
                   if lower <= 2 / 3 <= upper else "inconsistent_with_one_third_deflation")
    return {
        "pass": not failures,
        "failures": sorted(failures),
        "one_third_verdict": verdict,
        "coverage": {
            "sessions": len(sessions),
            "participants": len(participants),
            "consented_sessions": len(real),
            "low_spec_participants": len(low_spec),
            "accessibility_participants": len(accessibility),
            "harnesses": sorted(harnesses),
        },
    }


def _merge_sidecars(base, documents):
    if base.get("annotations") not in (None, []):
        raise ValueError("sidecar merging requires a base session with no annotations")
    if len(documents) != 2:
        raise ValueError("exactly two independent label sidecars are required")
    annotations = []
    for document in documents:
        if set(document) != SIDECAR_KEYS or document.get("schema_version") != 1:
            raise ValueError("invalid label-only sidecar schema")
        for key in ("session_id", "participant_id", "provenance", "duration_seconds", "strata"):
            if document.get(key) != base.get(key):
                raise ValueError(f"sidecar {key} does not match the base session")
        if len(document.get("annotations", [])) != 1:
            raise ValueError("each sidecar must contain exactly one annotation")
        annotations.append(document["annotations"][0])
    if len({item.get("annotator") for item in annotations}) != 2:
        raise ValueError("sidecar annotators must be distinct")
    merged = dict(base)
    merged["annotations"] = annotations
    return merged


def _load_manifest_session(manifest_path, entry):
    path = Path(manifest_path)
    if isinstance(entry, str):
        session = json.loads((path.parent / entry).read_text(encoding="utf-8"))
        _reject_private_content(session)
        return session
    if not isinstance(entry, dict) or set(entry) != {"session", "annotations"}:
        raise ValueError("manifest entries need a session string or session and annotations paths")
    base = json.loads((path.parent / entry["session"]).read_text(encoding="utf-8"))
    documents = [json.loads((path.parent / relative).read_text(encoding="utf-8")) for relative in entry["annotations"]]
    _reject_private_content(base)
    _reject_private_content(documents)
    return _merge_sidecars(base, documents)


def evaluate_manifest(manifest_path, kairos_runner=None, allow_synthetic=False, iterations=5000):
    path = Path(manifest_path)
    manifest = json.loads(path.read_text(encoding="utf-8"))
    if manifest.get("schema_version") != 1:
        raise ValueError("unsupported manifest schema")
    sessions = []
    for entry in manifest.get("sessions", []):
        session = _load_manifest_session(path, entry)
        if session.get("provenance") == "synthetic" and not allow_synthetic:
            raise ValueError("synthetic sessions cannot support a Phase 0 recovery report")
        sessions.append(session_recovery(session, kairos_runner=kairos_runner))
    if not sessions:
        raise ValueError("manifest has no sessions")
    real = [session for session in sessions if session["provenance"] == "consented_d1"]
    report = recovery_report(sessions, iterations=iterations)
    gate = phase0_gate(sessions, report)
    report.update({
        "schema_version": 1,
        "data_kind": "consented_d1" if len(real) == len(sessions) else "synthetic_or_mixed",
        "phase0_exit": gate["pass"] and len(real) == len(sessions),
        "phase0_exit_reason": "all executable gate checks passed" if gate["pass"] else "; ".join(gate["failures"]),
        "one_third_verdict": gate["one_third_verdict"],
        "gate": gate,
        "source_manifest": str(path),
        "bootstrap_iterations": iterations,
        "consented_sessions": len(real),
        "session_results": sessions,
    })
    return report


def _interval_text(bounds):
    return f"[{bounds[0]:.3f}, {bounds[1]:.3f}]" if bounds else "not available"


def _metric_text(value, signed=False):
    if value is None:
        return "not available"
    return f"{value:+.3f}" if signed else f"{value:.3f}"


def render_markdown(report):
    synthetic = report["data_kind"] != "consented_d1"
    passed = report["phase0_exit"]
    lines = [
        "# Phase 0 baseline report",
        "",
        "Status: **passed**. The executable Phase 0 gate is satisfied." if passed else "Status: **not passed**. D1 and release gates remain open.",
        "",
        f"Dataset: {report['sessions']} sessions, {report['participants']} participants, "
        f"{report['consented_sessions']} consented D1 sessions.",
        "",
    ]
    if synthetic:
        lines += [
            "The available data is synthetic or mixed. Values below are correctness checks only. "
            "They are not honest-recovery estimates and cannot confirm or correct the one-third claim.",
            "",
        ]
    lines += [
        "Recovery is matched credited seconds divided by consensused engaged seconds. False credit is credited seconds on known non-engaged windows divided by all credited seconds on known labels. Disagreements and unseen windows are excluded from both denominators.",
        "",
        "| Comparison | Median recovery | Median 95% interval | p10 recovery | p10 95% interval |",
        "|---|---:|---:|---:|---:|",
    ]
    for name in ("hackatime", "kairos"):
        method = report["methods"][name]
        lines.append(
            f"| {name} | {_metric_text(method['median'])} | {_interval_text(method['ci95']['median'])} "
            f"| {_metric_text(method['p10'])} | {_interval_text(method['ci95']['p10'])} |"
        )
    paired = report["paired_kairos_minus_hackatime"]
    lines.append(
        f"| paired Kairos minus Hackatime | {_metric_text(paired['median'], signed=True)} "
        f"| {_interval_text(paired['ci95']['median'])} | {_metric_text(paired['p10'], signed=True)} "
        f"| {_interval_text(paired['ci95']['p10'])} |"
    )
    lines += [
        "",
        "| Method | Median false credit | Median 95% interval | p10 false credit | Participants measured |",
        "|---|---:|---:|---:|---:|",
    ]
    for name in ("hackatime", "kairos"):
        false = report["methods"][name]["false_credit"]
        lines.append(
            f"| {name} | {_metric_text(false['median'])} | {_interval_text(false['ci95']['median']) if false['ci95'] else 'not available'} "
            f"| {_metric_text(false['p10'])} | {false['participants']} |"
        )
    lines += [
        "",
        "Intervals are deterministic participant-bootstrap percentile intervals. Small samples and synthetic fixtures do not support population claims.",
        "",
        f"One-third deflation verdict: `{report['one_third_verdict']}`. The estimand is one minus per-participant Hackatime recovery; consistency uses whether the median recovery interval contains 2/3.",
        "",
        "## Exit review",
        "",
    ]
    failures = report.get("gate", {}).get("failures", [])
    if failures:
        lines.extend(f"- {failure}." for failure in failures)
    else:
        lines.append("- All executable coverage, provenance, labeling, governance and interval checks passed.")
    command = (
        f"python -m phase0.evaluate {shlex.quote(report['source_manifest'])} "
        f"--bootstrap {report['bootstrap_iterations']}"
    )
    if synthetic:
        command += " --allow-synthetic"
    lines += [
        "",
        "## Reproduce",
        "",
        "```sh",
        "cargo build --release --manifest-path phase0/kairos-replay/Cargo.toml",
        command,
        "```",
        "",
        "Source pins: [pinned upstream behavior](source-pins.md). Human decisions: [open questions](open-questions.md).",
        "",
    ]
    return "\n".join(lines)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manifest")
    parser.add_argument("--kairos-runner")
    parser.add_argument("--allow-synthetic", action="store_true")
    parser.add_argument("--bootstrap", type=int, default=5000)
    parser.add_argument("--output")
    args = parser.parse_args()
    report = evaluate_manifest(
        args.manifest,
        kairos_runner=args.kairos_runner,
        allow_synthetic=args.allow_synthetic,
        iterations=args.bootstrap,
    )
    text = render_markdown(report)
    if args.output:
        Path(args.output).write_text(text, encoding="utf-8")
    print(text)


if __name__ == "__main__":
    main()
