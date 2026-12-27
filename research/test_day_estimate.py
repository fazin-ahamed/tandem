# SPDX-License-Identifier: AGPL-3.0-only
import unittest

import numpy as np

from day_estimate import labelled_minutes, features, fit, predict
from evaluate import retry_heavy


def event(at, kind, actor="agent", task="a"):
    return dict(occurred_at_ms=at, event_type=kind, actor=actor, device_id="d",
                project_id="p", root_task_id=task, run_id="r")


class DayEstimate(unittest.TestCase):
    def test_declared_label_window_is_exact_and_distinct_from_replay_cutoff(self):
        good = {"from_ms": 10, "to_ms": 60010, "class": "eligible_human"}
        session = dict(cutoff_ms=99999, label_window_ms=[10, 60010])
        self.assertEqual(labelled_minutes([good], session)["eligible_human"], 1)
        for bad in ([], [good, good], [dict(good, from_ms=11)], [dict(good, to_ms=60011)],
                    [dict(good, to_ms=60009)], [{**good, "class": "typo"}], [{**good, "class": "unknown"}]):
            with self.assertRaises(ValueError):
                labelled_minutes(bad, session)

    def test_no_human_evidence_keeps_the_reference(self):
        events = [event(0, "agent.run.start"), event(60000, "agent.run.end")]
        base = np.zeros(2)
        obs = features(events, base)
        self.assertIsNone(obs)
        np.testing.assert_array_equal(predict(None, obs, base), base)

    def test_only_a_matching_prompt_links_execution_or_a_retry(self):
        events = [event(0, "human.prompt.submit", "human"), event(1000, "agent.run.start"),
                  event(61000, "agent.run.end"), event(62000, "human.prompt.submit", "human")]
        sparse, _, x = features(events, np.zeros(5))
        self.assertTrue(sparse)
        np.testing.assert_array_equal(x[5:9], [0, 1, 1, 1])
        events[1]["root_task_id"] = events[2]["root_task_id"] = "b"
        np.testing.assert_array_equal(features(events, np.zeros(5))[2][5:9], [1, 0, 0, 0])

    def test_routing_uses_only_completed_runs_before_cutoff(self):
        events = [event(0, "human.prompt.submit", "human")]
        for at in (1000, 2000, 3000):
            events.extend([event(at, "agent.run.start"), event(at+100, "agent.run.end"),
                           event(at+200, "human.prompt.submit", "human")])
        for i, e in enumerate(events):
            e["event_id"] = i
        self.assertFalse(retry_heavy(events, 3200))
        self.assertTrue(retry_heavy(events[::-1], 3201))
        events[-1]["project_id"] = "other"
        self.assertFalse(retry_heavy(events, 3201))

    def test_correction_is_bounded_and_separate_by_coverage(self):
        base = np.array([1., 2.])
        rows = [((sparse, 5., np.array([1.])), base, target)
                for sparse, target in ((False, [40., 4.]), (True, [0., 0.]))]
        weights = fit(rows)
        np.testing.assert_array_equal(predict(weights, rows[0][0], base), [5., 5.])
        np.testing.assert_allclose(predict(weights, rows[1][0], base), [.75, 1.5])
