# SPDX-License-Identifier: AGPL-3.0-only
"""Compare the accelerated trainer with the reference implementation on the same builders."""

import unittest
from unittest.mock import patch

import train


class Training(unittest.TestCase):
    def test_sparse_counts_keep_positive_splits(self):
        values = [train.MISSING] * 10000 + [0] * 10000 + list(range(1, 101))
        cuts = train.thresholds(values, sparse=True)
        self.assertEqual(cuts[:2], [-0.5, 0.5])
        self.assertGreater(cuts[-1], 90)
        self.assertLessEqual(len(cuts), 64)

    def test_compiled_specialists_match_separate_models(self):
        header = dict(classes=["human", "agent", "away"],
                      features=["edit", "reporting_source_count", "gap"], feature_schema_version=4)
        quiet = [dict(split="train", builder="a", weight_ms=60000, x=[0, 0, i], y=[i, 0, 1-i])
                 for i in (0, 1)]
        observed = [dict(split="train", builder="b", weight_ms=60000, x=[i, 1, 0], y=[i, 1-i, 0])
                    for i in (0, 1)]
        settings = dict(rounds=3, depth=2, rate=0.2, l2=1.0)
        combined, _ = train.train_specialists(header, quiet + observed, **settings)
        scaled, _ = train.train_specialists(header, quiet + observed, score_scales=(2, 1), **settings)
        for rows in (quiet, observed):
            expert, _ = train.train(header, rows, **settings)
            for row in rows:
                self.assertEqual(train.predict(combined, header, row["x"]),
                                 train.predict(expert, header, row["x"]))
                weights = [p ** (2 if rows is quiet else 1) for p in train.predict(expert, header, row["x"])]
                for got, weight in zip(train.predict(scaled, header, row["x"]), weights):
                    self.assertAlmostEqual(got, weight / sum(weights))

    @unittest.skipIf(train.np is None, "optional NumPy accelerator unavailable")
    def test_same_model_with_missing_values_and_early_stopping(self):
        header = dict(classes=["human", "agent", "away"], features=["gap", "edit"], feature_schema_version=4)
        rows = [
            dict(builder=split, split=split, weight_ms=1000 + i, x=[i if i % 5 else None, i % 2],
                 y=[int(i % 3 == k) for k in range(3)])
            for split in ("train", "calibration") for i in range(80)
        ]
        args = header, rows, 12, 3, 0.2, 1.0
        accelerated = train.train(*args, patience=3)
        with patch.object(train, "np", None):
            self.assertEqual(accelerated, train.train(*args, patience=3))


if __name__ == "__main__":
    unittest.main()
