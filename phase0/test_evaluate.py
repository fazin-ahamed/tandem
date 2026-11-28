# SPDX-License-Identifier: AGPL-3.0-only
import copy
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from phase0.evaluate import (
    bootstrap_intervals,
    consensus_annotations,
    evaluate_manifest,
    intersection_seconds,
    participant_ratios,
    percentile,
    phase0_gate,
    recovery_report,
    session_recovery,
    union_intervals,
)


class IntervalTests(unittest.TestCase):
    def test_union_merges_touching_and_overlapping_intervals(self):
        self.assertEqual(union_intervals([(5, 8), (0, 2), (2, 5)]), [(0.0, 8.0)])

    def test_intersection_does_not_double_count_overlap(self):
        credited = [(0, 60), (30, 90)]
        truth = [(45, 120)]
        self.assertEqual(intersection_seconds(credited, truth), 45)


class LabelTests(unittest.TestCase):
    def test_consensus_requires_two_matching_engaged_labels(self):
        annotations = [
            {"annotator": "a", "windows": [
                {"start": 0, "end": 60, "state": "engaged"},
                {"start": 60, "end": 120, "state": "engaged"},
                {"start": 120, "end": 180, "state": "not_engaged"},
            ]},
            {"annotator": "b", "windows": [
                {"start": 0, "end": 60, "state": "engaged"},
                {"start": 60, "end": 120, "state": "not_engaged"},
                {"start": 120, "end": 180, "state": "unseen"},
            ]},
        ]
        result = consensus_annotations(annotations)
        self.assertEqual(result.truth, [(0.0, 60.0)])
        self.assertEqual(result.excluded_seconds, 120)
        self.assertEqual(result.observed_agreement, 1 / 3)

    def test_distinct_annotator_ids_are_required(self):
        with self.assertRaises(ValueError):
            consensus_annotations([{"annotator": "same", "windows": []}, {"annotator": "same", "windows": []}])

    def test_known_non_engaged_time_is_not_excluded_from_false_credit(self):
        annotations = [
            {"annotator": "a", "windows": [
                {"start": 0, "end": 60, "state": "engaged"},
                {"start": 60, "end": 120, "state": "not_engaged"},
                {"start": 120, "end": 180, "state": "unseen"},
            ]},
            {"annotator": "b", "windows": [
                {"start": 0, "end": 60, "state": "engaged"},
                {"start": 60, "end": 120, "state": "not_engaged"},
                {"start": 120, "end": 180, "state": "unseen"},
            ]},
        ]
        result = consensus_annotations(annotations)
        self.assertEqual(result.truth, [(0.0, 60.0)])
        self.assertEqual(result.not_truth, [(60.0, 120.0)])
        self.assertEqual(result.excluded_seconds, 60)
        self.assertEqual(result.compared_seconds, 180)

    def test_kappa_marginals_use_seconds_for_unequal_windows(self):
        annotations = [
            {"annotator": "a", "windows": [
                {"start": 0, "end": 80, "state": "engaged"},
                {"start": 80, "end": 90, "state": "engaged"},
                {"start": 90, "end": 100, "state": "not_engaged"},
            ]},
            {"annotator": "b", "windows": [
                {"start": 0, "end": 80, "state": "engaged"},
                {"start": 80, "end": 90, "state": "not_engaged"},
                {"start": 90, "end": 100, "state": "not_engaged"},
            ]},
        ]
        result = consensus_annotations(annotations)
        expected = 0.9 * 0.8 + 0.1 * 0.2
        self.assertAlmostEqual(result.cohens_kappa, (0.9 - expected) / (1 - expected))


class SessionRecoveryTests(unittest.TestCase):
    @patch("phase0.evaluate.kairos_credit_v9", return_value=[{"start": 0, "end": 180}])
    def test_identical_baselines_report_matched_and_false_credited_seconds(self, _runner):
        windows = [
            {"start": 0, "end": 60, "state": "engaged"},
            {"start": 60, "end": 120, "state": "not_engaged"},
            {"start": 120, "end": 180, "state": "unseen"},
        ]
        session = {
            "schema_version": 1,
            "session_id": "clipped",
            "participant_id": "u1",
            "provenance": "synthetic",
            "duration_seconds": 180,
            "heartbeats": [0, 60, 120, 180],
            "kairos_events": [],
            "annotations": [{"annotator": "a", "windows": windows}, {"annotator": "b", "windows": windows}],
        }
        result = session_recovery(session)
        self.assertEqual(result["truth_seconds"], 60)
        self.assertEqual(result["hackatime_matched_seconds"], 60)
        self.assertEqual(result["kairos_matched_seconds"], 60)
        self.assertEqual(result["hackatime_false_credited_seconds"], 60)
        self.assertEqual(result["kairos_false_credited_seconds"], 60)
        self.assertEqual(result["excluded_seconds"], 60)


class ReportTests(unittest.TestCase):
    def test_participant_sessions_are_pooled_before_user_statistics(self):
        sessions = [
            {"participant_id": "u1", "matched_seconds": 30, "truth_seconds": 60},
            {"participant_id": "u1", "matched_seconds": 30, "truth_seconds": 60},
            {"participant_id": "u2", "matched_seconds": 20, "truth_seconds": 100},
        ]
        ratios = participant_ratios(sessions, "matched_seconds")
        self.assertEqual(ratios, {"u1": 0.5, "u2": 0.2})
        self.assertEqual(percentile([0.2, 0.5], 0.5), 0.35)

    def test_bootstrap_is_deterministic_and_has_ordered_bounds(self):
        first = bootstrap_intervals({"u1": 0.8, "u2": 0.6, "u3": 1.0}, iterations=200, seed=19)
        second = bootstrap_intervals({"u1": 0.8, "u2": 0.6, "u3": 1.0}, iterations=200, seed=19)
        self.assertEqual(first, second)
        for bounds in first.values():
            self.assertLessEqual(bounds[0], bounds[1])

    def test_recovery_report_exposes_median_p10_and_intervals(self):
        report = recovery_report([
            {"participant_id": "u1", "truth_seconds": 100, "hackatime_matched_seconds": 90, "kairos_matched_seconds": 95, "hackatime_false_credited_seconds": 10, "kairos_false_credited_seconds": 5},
            {"participant_id": "u2", "truth_seconds": 100, "hackatime_matched_seconds": 50, "kairos_matched_seconds": 80, "hackatime_false_credited_seconds": 50, "kairos_false_credited_seconds": 20},
        ], iterations=100, seed=7)
        self.assertEqual(report["sessions"], 2)
        self.assertEqual(report["participants"], 2)
        self.assertIn("hackatime", report["methods"])
        self.assertIn("kairos", report["methods"])
        self.assertIn("paired_kairos_minus_hackatime", report)
        self.assertAlmostEqual(report["methods"]["hackatime"]["false_credit"]["median"], 0.30)
        self.assertAlmostEqual(report["methods"]["kairos"]["false_credit"]["median"], 0.125)


def valid_result(index):
    participant_index = index % 20
    if participant_index < 4:
        operating_system = "windows"
    elif participant_index < 8:
        operating_system = "macos"
    else:
        operating_system = "linux"
    return {
        "session_id": f"session-{index}",
        "participant_id": f"participant-{participant_index}",
        "provenance": "consented_d1",
        "duration_seconds": 7200,
        "compared_seconds": 7200,
        "truth_seconds": 3600,
        "hackatime_matched_seconds": 2400,
        "kairos_matched_seconds": 3000,
        "hackatime_false_credited_seconds": 0,
        "kairos_false_credited_seconds": 0,
        "observed_agreement": 0.9,
        "cohens_kappa": 0.75,
        "annotators": ["annotator-a", "annotator-b"],
        "strata": {
            "os": operating_system,
            "harness": ["none", "claude-code", "codex"][index % 3],
            "hardware": "low_spec" if participant_index < 4 else "standard",
            "accessibility": "voice" if participant_index < 4 else "none",
            "skill": "novice" if index % 2 else "expert",
        },
        "governance": {
            "consent_confirmed": True,
            "recordings_deleted": True,
            "labeling_blinded": True,
            "independent_annotations": True,
        },
    }


class PhaseZeroGateTests(unittest.TestCase):
    def test_complete_cohort_passes_and_evaluates_the_deflation_claim(self):
        sessions = [valid_result(index) for index in range(40)]
        gate = phase0_gate(sessions, recovery_report(sessions, iterations=50, seed=9))
        self.assertTrue(gate["pass"], gate["failures"])
        self.assertEqual(gate["one_third_verdict"], "consistent_with_one_third_deflation_not_proven")

    def test_synthetic_incomplete_unblinded_and_short_sessions_cannot_pass(self):
        cases = {
            "synthetic": ("provenance", "synthetic"),
            "incomplete": ("compared_seconds", 3600),
            "short": ("duration_seconds", 60),
            "unblinded": ("governance", {"consent_confirmed": True, "recordings_deleted": True, "labeling_blinded": False, "independent_annotations": True}),
            "not_deleted": ("governance", {"consent_confirmed": True, "recordings_deleted": False, "labeling_blinded": True, "independent_annotations": True}),
            "undefined_kappa": ("cohens_kappa", None),
            "unknown_os": ("strata", {"os": "other", "harness": "none", "hardware": "standard", "accessibility": "none", "skill": "expert"}),
        }
        for name, (key, value) in cases.items():
            with self.subTest(name=name):
                sessions = [valid_result(index) for index in range(40)]
                sessions[0][key] = value
                gate = phase0_gate(sessions, recovery_report(sessions, iterations=20, seed=4))
                self.assertFalse(gate["pass"])
        sessions = [valid_result(index) for index in range(40)]
        for session in sessions:
            session["observed_agreement"] = 0.5
        self.assertFalse(phase0_gate(sessions, recovery_report(sessions, iterations=20))["pass"])

    def test_session_participant_coverage_and_interval_minima_are_enforced(self):
        sessions = [valid_result(index) for index in range(39)]
        self.assertFalse(phase0_gate(sessions, recovery_report(sessions, iterations=20))["pass"])
        sessions = [valid_result(index) for index in range(40)]
        for session in sessions:
            session["participant_id"] = "one-person"
        self.assertFalse(phase0_gate(sessions, recovery_report(sessions, iterations=20))["pass"])
        sessions = [valid_result(index) for index in range(40)]
        report = recovery_report(sessions, iterations=20)
        del report["methods"]["hackatime"]["ci95"]
        self.assertFalse(phase0_gate(sessions, report)["pass"])

    def test_recovery_interval_above_two_thirds_rejects_the_deflation_claim(self):
        sessions = [valid_result(index) for index in range(40)]
        for session in sessions:
            session["hackatime_matched_seconds"] = 3600
        gate = phase0_gate(sessions, recovery_report(sessions, iterations=20))
        self.assertEqual(gate["one_third_verdict"], "inconsistent_with_one_third_deflation")


class ManifestTests(unittest.TestCase):
    def write_sidecar(self, directory, base, annotator):
        windows = [
            {"start": 0, "end": 60, "state": "engaged", "struggle": "S1"},
            {"start": 60, "end": 120, "state": "not_engaged", "struggle": ""},
            {"start": 120, "end": 180, "state": "unseen", "struggle": ""},
        ]
        sidecar = {
            "schema_version": 1,
            "session_id": base["session_id"],
            "participant_id": base["participant_id"],
            "provenance": base["provenance"],
            "duration_seconds": base["duration_seconds"],
            "strata": base["strata"],
            "annotations": [{"annotator": annotator, "windows": windows}],
        }
        target = directory / f"{annotator}.json"
        target.write_text(json.dumps(sidecar), encoding="utf-8")
        return target.name

    @patch("phase0.evaluate.kairos_credit_v9", return_value=[{"start": 0, "end": 180}])
    def test_manifest_merges_two_independent_label_sidecars(self, _runner):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            base = {
                "schema_version": 1,
                "session_id": "sidecar-session",
                "participant_id": "u1",
                "provenance": "synthetic",
                "duration_seconds": 180,
                "strata": {"os": "linux"},
                "heartbeats": [0, 60, 120, 180],
                "kairos_events": [],
                "annotations": [],
            }
            (directory / "session.json").write_text(json.dumps(base), encoding="utf-8")
            first = self.write_sidecar(directory, base, "a")
            second = self.write_sidecar(directory, base, "b")
            manifest = directory / "manifest.json"
            manifest.write_text(json.dumps({"schema_version": 1, "sessions": [{"session": "session.json", "annotations": [first, second]}]}), encoding="utf-8")
            report = evaluate_manifest(manifest, allow_synthetic=True, iterations=20)
            self.assertEqual(report["session_results"][0]["annotators"], ["a", "b"])
            self.assertEqual(report["session_results"][0]["hackatime_false_credited_seconds"], 60)
            self.assertFalse(report["phase0_exit"])
            with self.assertRaisesRegex(ValueError, "synthetic sessions"):
                evaluate_manifest(manifest, iterations=20)
            private = json.loads((directory / first).read_text(encoding="utf-8"))
            private["annotations"][0]["windows"][0]["prompt_text"] = "private"
            (directory / first).write_text(json.dumps(private), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "private content"):
                evaluate_manifest(manifest, allow_synthetic=True, iterations=20)


if __name__ == "__main__":
    unittest.main()
