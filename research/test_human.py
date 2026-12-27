# SPDX-License-Identifier: AGPL-3.0-only
import unittest

import numpy as np

from human import context, observed, select


class Human(unittest.TestCase):
    def test_sparse_budget_uses_duration_and_stops_at_low_confidence(self):
        spans = np.array([1., 2., 1.])
        prob = np.array([.1, .8, .9])
        picked = select(prob, spans, False)
        np.testing.assert_allclose(picked, [0., .8, 1.])
        self.assertAlmostEqual(picked @ spans, prob @ spans)
        self.assertFalse(select(np.full(3, .6), spans, False).any())
        np.testing.assert_array_equal(select(prob, spans, True), [False, True, True])

    def test_human_features_respect_cutoff_and_task_identity(self):
        prompt = dict(occurred_at_ms=0, actor="human", event_type="human.prompt.submit",
                      project_id="a", root_task_id="same")
        again = dict(prompt, occurred_at_ms=2000)
        edit = dict(prompt, event_type="human.activity.span", payload=dict(activity="edit"),
                    duration_ms=3000, occurred_at_ms=5000)
        _, original = context([prompt, again], 5000)
        _, replay = observed([edit, again, prompt], 5000)
        np.testing.assert_array_equal(original, replay[0])
        self.assertFalse(replay[3])
        _, other = context([prompt, dict(again, project_id="b")], 5000)
        self.assertFalse(np.array_equal(original, other))
        self.assertTrue(observed([edit], 6000)[1][3])
        self.assertFalse(observed([dict(prompt, actor="agent", event_type="agent.run.start")], 5000)[1][2])
