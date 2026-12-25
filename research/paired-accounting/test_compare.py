import unittest
from compare import compare, compare_kairos

class PairedAccountingTests(unittest.TestCase):
    def test_human_classes_use_exact_same_window_and_ignore_identifiers(self):
        rows = [
            dict(start=0.0001, end=0.0002, project="private", **{"class":"typing"}),
            dict(start=0.0002, end=1.5001, project="private", **{"class":"typing"}),
            dict(start=1.5001, end=4, project="private", **{"class":"reading"}),
        ]
        report = compare_kairos([[500, 2000, 500_000]], rows, 0, 3000)
        self.assertEqual(report["below_ms_resolution"], 1)
        self.assertEqual(report["by_class"]["typing"]["both_ms"], 1000)
        self.assertEqual(report["by_class"]["reading"]["b_excess_ms"], 1250)
        self.assertEqual(sum(v["b_excess_ms"] for v in report["by_class"].values()), report["b_excess_ms"])
        self.assertNotIn("private", str(report))

    def test_reject_unknown_and_overlapping_classes(self):
        a = {"start":0, "end":2, "class":"typing"}
        for b in [{"class":"reading"}, {"class":"agent", "start":2, "end":3},
                  {"end":float("inf")}, {"start":False}, {"end":-1}]:
            with self.assertRaises(ValueError):
                compare_kairos([], [a, {**a, **b}], 0, 3000)

    def test_net_four_hours_does_not_mean_four_hours_missing(self):
        h = 3_600_000
        a = [[0, 4*h, 1_000_000]]
        b = [[h, 9*h, 1_000_000]]
        r = compare(a, b, 0, 9*h)
        self.assertEqual((r['a_ms'], r['b_ms']), (4*h, 8*h))
        self.assertEqual((r['a_only_ms'], r['b_only_ms'], r['both_ms']), (h, 5*h, 3*h))
        self.assertEqual(r['net_b_minus_a_ms'], 4*h)

    def test_partial_weights_remain_distinct_from_binary_presence(self):
        r = compare([[0, 2000, 500_000]], [[1000, 3000, 1_000_000]], 0, 4000)
        self.assertEqual((r['a_ms'],r['b_ms']), (1000,2000))
        self.assertEqual((r['a_only_ms'],r['both_ms'],r['b_only_ms'],r['neither_ms']), (1000,1000,1000,1000))
        self.assertEqual((r['a_excess_ms'],r['b_excess_ms']), (500,1500))

    def test_clip_and_touching_and_order(self):
        r = compare([[500, 1500, 1_000_000],[-1000,500,1_000_000]], [], 0, 1000)
        self.assertEqual(r['a_ms'],1000)

    def test_reject_submitted_overlaps(self):
        with self.assertRaises(ValueError):
            compare([[0,600,1_000_000],[500,1000,1_000_000]],[],0,1000)

    def test_randomized_exact_against_independent_millisecond_oracle(self):
        import random
        rng = random.Random(20261225)
        for _ in range(1000):
            a, b = ([rng.choice((0, 1, 25_000, 333_333, 1_000_000))
                      for _ in range(50)] for lane in range(2))
            def spans(weights):
                return [[i, i + 1, w] for i, w in enumerate(weights) if w]
            out = compare(spans(a), list(reversed(spans(b))), 0, len(a))
            self.assertEqual(out["exact_ppm_ms"]["a"], sum(a))
            self.assertEqual(out["exact_ppm_ms"]["b"], sum(b))
            self.assertEqual(out["exact_ppm_ms"]["a_excess"],
                             sum(max(x-y, 0) for x,y in zip(a,b)))
            self.assertEqual(out["exact_ppm_ms"]["b_excess"],
                             sum(max(y-x, 0) for x,y in zip(a,b)))
            self.assertEqual(out["both_ms"], sum(bool(x and y) for x,y in zip(a,b)))
            self.assertEqual(out["neither_ms"], sum(not x and not y for x,y in zip(a,b)))

    def test_empty_and_invalid_input(self):
        r=compare([],[],0,1000)
        self.assertEqual(r['neither_ms'],1000)
        for span in [[0,0,1_000_000],[0,500,1_500_000],[0,500,False]]:
            with self.assertRaises(ValueError):
                compare([span],[],0,1000)

if __name__ == '__main__':
    unittest.main()
