# SPDX-License-Identifier: AGPL-3.0-only
from itertools import product
from random import Random
from unittest import TestCase
from pilot import constrained_bounds, design_weighted, evaluate, sample


class Constraints(TestCase):
    def test_switch_assumptions_can_decide_the_result(self):
        rows = [(i, i+1, {"A", "B"}) for i in range(12)]
        args = (0, 12, rows, [(0, 12, None, 0)], [(0, 6, "A", 10**6), (6, 12, "B", 10**6)])
        self.assertEqual(constrained_bounds(*args, max_switches=0), (6, 6))
        self.assertEqual(constrained_bounds(*args, max_switches=1), (0, 12))
        # A recorder change does not authorize another independent label.
        self.assertEqual(constrained_bounds(0, 12, [(0, 12, {"A", "B"})], *args[3:],
                                            max_switches=1), (6, 6))
        self.assertIsNone(constrained_bounds(0, 12, rows[:-1], *args[3:], max_switches=0))
        self.assertIsNone(constrained_bounds(0, 12, rows, [], args[-1], max_switches=1))
        self.assertIsNone(constrained_bounds(0, 12, [(0, 6, {"A"}), (6, 12, {"B"})],
                                             *args[3:], max_switches=0))

    def test_exhaustive_contiguous_sessions(self):
        rng = Random(938987)
        for _ in range(1000):
            n = rng.randint(1, 7)
            labels = [rng.sample([None, "A", "B"], rng.randint(1, 3)) for _ in range(n)]
            k = rng.randrange(n)
            truth = [(5*i, 5*i+5, g) for i, g in enumerate(labels)]
            def method():
                return [(i*5, i*5+5, rng.choice(["A", "B"]), rng.randint(0, 5)*200000)
                        for i in range(n)]
            old, new = method(), method()
            def loss(rows, assignment):
                return sum(w//200000 if g is None else 5-(w//200000 if g == p else 0)
                           for (_, _, p, w), g in zip(rows, assignment))
            gains = [loss(old, x)-loss(new, x) for x in product(*labels)
                     if sum(a != b for a, b in zip(x, x[1:])) <= k]
            self.assertEqual(constrained_bounds(0, 5*n, truth, old, new, max_switches=k),
                             (min(gains), max(gains)) if gains else None)

    def test_sampling_weights_recover_direction_and_keep_nonresponse(self):
        frame = [(i*1000, i < 90, False) for i in range(100)]
        _, key, sizes = sample(frame, per_bin=5, seed=49)
        labels = {t: ("away", None) for t in key}
        old = {t: (250, "A") if t < 90000 else (0, None) for t in key}
        new = {t: (0, None) if t < 90000 else (1000, "A") for t in key}
        metric = "incorrect_addition_ms"
        naive = evaluate(key, labels, old, new)
        self.assertEqual(sum(x["baseline"][metric] - x["candidate"][metric]
                             for x in naive.values()), -3750)
        result = design_weighted(key, sizes, labels, old, new)
        self.assertEqual(result["baseline"][metric] - result["candidate"][metric], 12500)
        del labels[min(key)]
        self.assertEqual(design_weighted(key, sizes, labels, old, new)["baseline"]["unknown_label_ms"], 18000)
        with self.assertRaises(ValueError):
            design_weighted({}, sizes, labels, old, new)
