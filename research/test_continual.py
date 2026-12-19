# SPDX-License-Identifier: AGPL-3.0-only
import json
import sqlite3
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import local_traces as traces
import personal

try:
    import numpy as np
except ImportError:
    np = None
else:
    import continual as c
    import shared_seed


class TranscriptTests(unittest.TestCase):
    def test_opencode_child_and_synthetic_are_not_typed(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "opencode.db"
            db = sqlite3.connect(path)
            db.executescript("""
                CREATE TABLE session(id,directory,parent_id);
                CREATE TABLE message(id,session_id,time_created,data);
                CREATE TABLE part(id,message_id,session_id,data);
                INSERT INTO session VALUES(1,'private',NULL),(2,'private',1);
                INSERT INTO message VALUES(1,1,100,'{"role":"user"}'),(2,1,120,'{"role":"user"}'),
                    (3,2,130,'{"role":"user"}');
                INSERT INTO part VALUES(1,1,1,'{"type":"text","text":"private"}'),
                    (2,2,1,'{"type":"text","synthetic":true}'),(3,3,2,'{"type":"text"}');
            """)
            db.close()
            sessions = traces.opencode(path)
            self.assertEqual(sum(kind == "human" for s in sessions for _, kind, _ in s.items), 1)
            self.assertNotIn("private", json.dumps(traces.events_of(sessions)))

    def test_cline_user_role_tool_result_is_not_a_prompt(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "s"
            root.mkdir()
            for mode in ("user", "subagent"):
                data = dict(origin=dict(mode=mode), sessionId=mode, messages=[
                    dict(role="user", ts=1, content=[dict(type="text", text="private")]),
                    dict(role="user", ts=2, content=[dict(type="tool_result", tool_use_id="x")])])
                (root / f"{mode}.messages.json").write_text(json.dumps(data))
            events = traces.events_of(traces.claude_like("cline", root.parent))
            self.assertEqual([e["event_type"] for e in events], ["human.prompt.submit"])

    def test_copilot_child_and_failed_edit(self):
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp) / "s"
            folder.mkdir()
            items = [("session.start", {"sessionId": "hidden"}),
                     ("user.message", {"parentAgentTaskId": "hidden"}),
                     ("tool.execution_start", {"toolName": "edit", "toolCallId": "hidden"}),
                     ("tool.execution_complete", {"toolCallId": "hidden", "success": False})]
            (folder / "events.jsonl").write_text("\n".join(
                json.dumps(dict(timestamp=i+1, type=kind, data=data)) for i, (kind, data) in enumerate(items)))
            events = traces.events_of(list(traces.copilot(Path(tmp))))
            self.assertNotIn("hidden", json.dumps(events))
            self.assertEqual([e["event_type"] for e in events],
                             ["agent.run.start", "agent.tool.start", "agent.tool.end", "agent.run.end"])


@unittest.skipIf(np is None, "NumPy required for local neural training")
class ContinualTests(unittest.TestCase):
    def test_shared_features_match_server_and_skip_gaps(self):
        events = [dict(actor=actor, event_type=kind, occurred_at_ms=at) for actor, kind, at in [
            ("human", "human.activity.span", 300000), ("agent", "agent.tool.start", 310000),
            ("agent", "agent.tool.end", 320000), ("agent", "agent.run.start", 600000),
            ("human", "human.prompt.submit", 1800000)]]
        [(x, y)] = shared_seed.examples(events)
        np.testing.assert_allclose(x, [np.log(2)/8, np.log(3)/8, 0, np.log(2)/8, .1, .5, 1])
        self.assertEqual(y, 0)

    def test_gaps_and_midnight_are_censored(self):
        import datetime
        end = int(datetime.datetime(2026, 12, 10).timestamp() * 1000)
        rows = list(c.windows(c.aggregate((end+i*c.STEP, "human.prompt.submit", "human", None)
                                         for i in (-1, 0, 1, 3))))
        self.assertEqual([q for _, _, q in rows], [-1, 1, -1, -1])
        self.assertFalse(rows[1][1][c.WIDTH//2:].any())

    def test_no_promotion_without_negatives(self):
        y = np.eye(3)[[0, 1] * 10]
        self.assertFalse(c.gate(None, None, None, y, np.arange(20) * 86400000))

    def test_positive_gate_and_regression(self):
        x = np.eye(3).repeat(6, axis=0)
        times = np.arange(len(x)) * 86400000
        good = [np.eye(3), np.zeros(3), np.eye(3, 4) * 5, np.zeros(4)]
        bad = [*good[:2], -good[2], good[3]]
        self.assertTrue(c.gate(bad, good, x, x, times))
        self.assertFalse(c.gate(good, bad, x, x, times))

    def test_low_load_restart_and_exactly_once(self):
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            personal.save(folder / "consent.json", {"version":personal.CONSENT_VERSION})
            db = sqlite3.connect(":memory:")
            db.executescript("""CREATE TABLE meta(key); CREATE TABLE events(seq INTEGER PRIMARY KEY,
                occurred_at_ms, event_type, body, sent, rejected);""")
            at = next(i*c.STEP for i in range(2000) if personal.split_of(personal.day_of(i*c.STEP)) == "train"
                      and personal.day_of(i*c.STEP) == personal.day_of((i+2)*c.STEP))
            for i in range(3):
                db.execute("INSERT INTO events VALUES(?,?,'human.prompt.submit',?,1,NULL)",
                           (i, at+i*c.STEP, '{"actor":"human"}'))
            state = dict(times=np.array([], dtype=int), x=np.empty((0,c.WIDTH)), future=np.array([]),
                         sx=np.ones((4,c.WIDTH)), sy=np.eye(3)[[0,1,2,0]], labels="", validation="",
                         generation=0, cursor=at, updates=0, prior=.25, online_n=0, online_loss=0., prior_loss=0.)
            for i, a in enumerate([np.ones((c.WIDTH,16))*.01, np.zeros(16), np.zeros((16,4)), np.zeros(4)]):
                state[f"net{i}"] = a
                state[f"best{i}"] = a.copy()
            now = at + 5*c.STEP
            db.execute("UPDATE events SET sent=0")
            self.assertFalse(c.quiet(db, now))
            db.execute("UPDATE events SET sent=1")
            with patch.object(c, "quiet", return_value=True):
                c.tick(folder,state,db,now)
                with np.load(folder/"neural.npz",allow_pickle=False) as saved:
                    loaded = dict(saved)
                self.assertEqual(loaded["generation"],1)
                self.assertEqual(loaded["online_n"], 2)
                self.assertEqual(loaded["online_loss"], 0.5)
                self.assertTrue(loaded["net2"].any())
                self.assertFalse(loaded["best2"].any())
                c.tick(folder,loaded,db,now+c.STEP)
                self.assertEqual(loaded["generation"],1)
                self.assertEqual(len(loaded["times"]),3)
            db.close()


if __name__ == "__main__":
    unittest.main()
