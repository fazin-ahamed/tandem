# SPDX-License-Identifier: AGPL-3.0-only
import math
import unittest

from phase0.baselines import (
    hackatime_unique_intervals,
    hackatime_unique_seconds,
    wakatime_rate_limit,
)


class HackatimeUniqueSecondsTests(unittest.TestCase):
    def test_empty_and_single_heartbeat_have_no_duration(self):
        self.assertEqual(hackatime_unique_seconds([]), 0)
        self.assertEqual(hackatime_unique_seconds([100.0]), 0)

    def test_exact_threshold_counts(self):
        intervals = hackatime_unique_intervals([0.0, 120.0])
        self.assertEqual(intervals, [(0.0, 120.0)])
        self.assertEqual(hackatime_unique_seconds([0.0, 120.0]), 120)

    def test_above_threshold_drops_gap_instead_of_capping(self):
        self.assertEqual(hackatime_unique_seconds([0.0, 120.000001]), 0)
        self.assertEqual(hackatime_unique_seconds([0.0, 300.0]), 0)

    def test_only_positive_gaps_count_and_order_is_normalized(self):
        points = [120.0, 0.0, 0.0, 60.0, 300.0, 301.0]
        self.assertEqual(hackatime_unique_seconds(points), 121)
        self.assertEqual(hackatime_unique_intervals(points), [(0.0, 60.0), (60.0, 120.0), (300.0, 301.0)])

    def test_total_is_truncated_after_summing_like_ruby_to_i(self):
        self.assertEqual(hackatime_unique_seconds([0.0, 0.75, 1.5]), 1)

    def test_non_finite_timestamps_are_rejected(self):
        for point in (math.nan, math.inf, -math.inf):
            with self.subTest(point=point), self.assertRaises(ValueError):
                hackatime_unique_seconds([point])


class WakaTimeRateLimitTests(unittest.TestCase):
    def test_limit_is_global_and_exact_threshold_is_accepted(self):
        result = wakatime_rate_limit([0.0, 60.0, 120.0, 180.0, 240.0], last_sent_at=-120.0)
        self.assertEqual(result.sent, [0.0, 120.0, 240.0])
        self.assertEqual(result.queued, [60.0, 180.0])

    def test_rate_limited_heartbeats_are_queued_not_dropped(self):
        result = wakatime_rate_limit([0.0, 119.999, 240.0], last_sent_at=-120.0)
        self.assertEqual(result.sent, [0.0, 240.0])
        self.assertEqual(result.queued, [119.999])
        self.assertEqual(sorted(result.sent + result.queued), [0.0, 119.999, 240.0])

    def test_zero_timeout_disables_limiting(self):
        result = wakatime_rate_limit([0.0, 1.0, 2.0], last_sent_at=100.0, timeout=0)
        self.assertEqual(result.sent, [0.0, 1.0, 2.0])
        self.assertEqual(result.queued, [])


if __name__ == "__main__":
    unittest.main()
