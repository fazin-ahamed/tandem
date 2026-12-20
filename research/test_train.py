# SPDX-License-Identifier: AGPL-3.0-only
"""Compare the accelerated trainer with the reference implementation on the same builders."""

import unittest
from unittest.mock import patch

import train


class Training(unittest.TestCase):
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
