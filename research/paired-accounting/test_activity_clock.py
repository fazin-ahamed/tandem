import unittest
from activity_clock import summarize

M = 60_000

class ActivityClockTests(unittest.TestCase):
    def test_parallel_agents_share_one_clock(self):
        out = summarize([(0,10*M)], [(4*M,22*M), (6*M,22*M)], 0, 24*M)
        self.assertEqual(out["human_supported_ms"],10*M)
        self.assertEqual(out["agent_wall_ms"],18*M)
        self.assertEqual(out["overlap_ms"],6*M)
        self.assertEqual(out["combined_activity_ms"],22*M)
        self.assertEqual(out["agent_outside_human_support_ms"],12*M)
        self.assertIsNone(out["hypothetical_delegated_ceiling_ms"])

    def test_agent_a_while_human_b_does_not_supply_extra_wall_time(self):
        out = summarize([(0,10*M)], [(0,10*M)], 0, 10*M, budget_ms=5*M)
        self.assertEqual(out["combined_activity_ms"],10*M)
        self.assertEqual(out["agent_outside_human_support_ms"],0)
        self.assertEqual(out["hypothetical_delegated_ceiling_ms"],0)

    def test_explicit_program_budget_caps_potential_credit(self):
        out = summarize([(0,M)], [(M, 60*M)], 0,60*M, budget_ms=3*M)
        self.assertEqual(out["agent_outside_human_support_ms"],59*M)
        self.assertEqual(out["hypothetical_delegated_ceiling_ms"],3*M)

    def test_unknown_activity_does_not_fill_gaps(self):
        out = summarize([],[],0,5*M)
        self.assertEqual(out["combined_activity_ms"],0)
        self.assertEqual(out["neither_observed_ms"],5*M)
        self.assertIsNone(out["hypothetical_delegated_ceiling_ms"])

if __name__ == "__main__":
    unittest.main()
