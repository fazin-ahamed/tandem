# SPDX-License-Identifier: AGPL-3.0-only
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

import numpy as np

from evaluate import load
from local_pairs import FAMILIES, generate
from paired import visible
from retrospective import features, records


class LocalPairs(unittest.TestCase):
    def test_grouped_timelines(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp) / "data"
            generate(root, [{10: 1}] * 10, 7, {k: 12 for k in FAMILIES})
            sessions = json.loads((root / "dataset.json").read_text())["sessions"]
            self.assertEqual(len(sessions), 12 * len(FAMILIES))
            self.assertEqual(len(set(s["builder"] for s in sessions)), len(sessions) // 4)
            for i in range(0, len(sessions), 4):
                group = sessions[i:i+4]
                self.assertEqual(len({(s["builder"], s["split"], s["cutoff_ms"]) for s in group}), 1)
                for full, sparse in (group[:2], group[2:]):
                    stream, labels = load(root, full)
                    reduced, truth = load(root, sparse)
                    self.assertEqual(truth, labels)
                    self.assertEqual(labels[0]["from_ms"], 0)
                    self.assertEqual(labels[-1]["to_ms"], full["cutoff_ms"])
                    self.assertEqual([e["event_type"] for e in reduced],
                                     [e["event_type"] for e in stream if visible(e)])
            for split in ("train", "calibration", "test"):
                self.assertEqual(len(list(records(root, split))), sum(s["split"] == split for s in sessions))

    def test_future_reviews_stay_out_of_earlier_cutoffs(self):
        task = dict(project_id="p", root_task_id="t", device_id="d", run_id="r")
        stream = [dict(task, actor=actor, event_type=kind, occurred_at_ms=at, payload={"status": "completed"})
                  for at, actor, kind in [(0, "human", "human.prompt.submit"), (100, "agent", "agent.run.start"),
                                           (30000, "agent", "agent.run.end"), (60000, "human", "human.intervention")]]
        _, early = features(stream, 60000)
        np.testing.assert_array_equal(early, features(stream[:-1], 60000)[1])
        self.assertFalse(early[:, -2].any())
        self.assertTrue(features(stream, 61000)[1][:, -2].any())
        stream[-1]["root_task_id"] = "different"
        self.assertFalse(features(stream, 61000)[1][:, -2].any())
