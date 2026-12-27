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


class PairedBounds(unittest.TestCase):
    def test_midsecond_project_switch_and_unknown_truth(self):
        from pilot import interval_bounds
        old = [(0, 1000, "A", 1_000_000)]
        new = [(0, 450, "A", 1_000_000), (450, 1000, "B", 1_000_000)]
        for options, low in [({"B"}, 550), ({"A", "B"}, -550)]:
            r = interval_bounds(0, 1000, [(0, 450, {"A"}), (450, 1000, options)], old, new)
            self.assertEqual((r["lower_ms"], r["upper_ms"]), (low, 550))

    def test_silence_does_not_identify_a_gain(self):
        from pilot import interval_bounds
        r = interval_bounds(0, 91_000, [(0, 91_000, {None, "A"})],
                            [(0, 91_000, None, 0)], [(0, 91_000, "A", 1_000_000)])
        self.assertEqual((r["lower_ms"], r["upper_ms"]), (-91_000, 91_000))

    def test_no_rescaling_at_a_cut_and_no_imputation_of_missing_inputs(self):
        from pilot import interval_bounds
        r = interval_bounds(1, 6, [(1, 2, {"A"}), (2, 5, {"A"})],
                            [(0, 4, None, 0)], [(0, 5, "A", 500_000)])
        self.assertEqual((r["lower_ms"], r["upper_ms"], r["unpaired_ms"], r["unlabelled_ms"]), (2, 2, 1, 1))
        for bad in ([(0, 5, "A", 1), (2, 4, "B", 1)], [(1, 1, "A", 1)], [(1, 3, None, 1)]):
            with self.assertRaises(ValueError):
                interval_bounds(0, 5, [], bad, [])

    def test_integer_extrema_match_exhaustive_assignments(self):
        from itertools import product
        from random import Random
        from pilot import interval_bounds
        rng = Random(4628)
        for _ in range(1000):
            truth = [rng.sample([None, "A", "B"], rng.randrange(1, 4)) for _ in range(4)]
            old, new = [[rng.choice([None, "A", "B"]) for _ in truth] for _ in range(2)]
            def ledger(seq):
                return [(i, i+1, p, 1_000_000 if p else 0) for i,p in enumerate(seq)]
            r = interval_bounds(0, 4, [(i, i+1, labels) for i,labels in enumerate(truth)], ledger(old), ledger(new))
            gains = [sum((a != t) - (b != t) for a, b, t in zip(old, new, possible))
                     for possible in product(*truth)]
            self.assertEqual((r["lower_ms"], r["upper_ms"]), (min(gains), max(gains)))
