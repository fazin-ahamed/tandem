# SPDX-License-Identifier: AGPL-3.0-only
import unittest
from pilot import BINS, evaluate, sample


class Pilot(unittest.TestCase):
    def test_blind_balanced_reproducible_including_neither(self):
        rows = [(i * 1000, bool(i & 2), bool(i & 1)) for i in range(120)]
        blind, key, counts = sample(rows, per_bin=3, seed=42)
        self.assertEqual((blind, key, counts), sample(rows, per_bin=3, seed=42))
        self.assertEqual(set(blind), set(key))
        self.assertEqual(len(blind), 12)
        for name in BINS:
            self.assertEqual(counts[name], 30)
            self.assertEqual(list(key.values()).count(name), 3)
        with self.assertRaises(ValueError):
            sample([rows[0], rows[0]], per_bin=1, seed=42)

    def test_abstentions_and_wrong_projects_are_distinct(self):
        key = {i * 1000: "both" for i in range(6)}
        labels = {0: ("quiet_work", "a"), 1000: ("away", None), 2000: ("project_switch", None),
                  3000: ("typing", "b"), 4000: ("dictation", "a")}
        rows = {0: (550, "b"), 1000: (900, "b"), 4000: (0, None)}
        result = evaluate(key, labels, rows, {0: (1000, "a"), 1000: (0, None), 4000: (1000, "a")})["both"]
        self.assertEqual(result["baseline"], dict(correct_project_ms=0, missed_correct_project_ms=2000, missed_ms=1450, incorrect_addition_ms=900,
                         wrong_project_ms=550, unknown_label_ms=2000, unknown_capture_ms=1000, unpaired_ms=0, evaluated_ms=3000))
        self.assertEqual(result["candidate"]["evaluated_ms"], 3000)
        unpaired = evaluate(key, labels, rows, {})["both"]
        self.assertEqual(unpaired["baseline"]["unpaired_ms"], 3000)
        self.assertEqual(unpaired["baseline"]["evaluated_ms"], 0)
        self.assertEqual(unpaired["candidate"]["unknown_capture_ms"], 4000)
        self.assertEqual(result["candidate"]["missed_ms"], 0)

    def test_wrong_project_cannot_improve_correct_recovery(self):
        key = {0: "both", 1000: "both", 2000: "both"}
        labels = {0: ("typing", "a", ["multi_device", "project_switch"]),
                  1000: ("away", None, ["multi_device"]), 2000: ("project_switch", "a")}
        base = {0: (0, None), 1000: (0, None), 2000: (0, None)}
        result = evaluate(key, labels, base, {**base, 0: (1000, "b")})["both"]
        for trial in result.values():
            self.assertEqual(trial["correct_project_ms"], 0)
            self.assertEqual(trial["missed_correct_project_ms"], 1000)
            self.assertEqual(trial["unknown_label_ms"], 1000)
        self.assertEqual(result["candidate"]["wrong_project_ms"], 1000)
        self.assertEqual(evaluate(key, labels, base, {**base, 0: (800, "a")})["both"]["candidate"]["correct_project_ms"], 800)
        with self.assertRaises(ValueError):
            evaluate(key, {0: ("typing", "a", ["away"])}, base, base)


class ContextBreakdown(unittest.TestCase):
    def test_context_cannot_establish_work_or_hide_a_wrong_project(self):
        from pilot import by_context
        key = {0: "neither", 1000: "neither"}
        labels = {0: ("typing", "a", ["ime", "project_switch"]),
                  1000: ("uncertain", None, ["assistive_input"])}
        result = by_context(key, labels, {0: (0, None)}, {0: (1000, "b")})
        for tag in ("overall", "ime", "project_switch"):
            row = result[tag]["neither"]["candidate"]
            self.assertEqual(row["wrong_project_ms"], 1000)
            self.assertEqual(row["missed_correct_project_ms"], 1000)
        self.assertEqual(result["assistive_input"]["neither"]["candidate"]["unknown_label_ms"], 1000)
