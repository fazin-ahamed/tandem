# SPDX-License-Identifier: AGPL-3.0-only
"""The labelling workflow: answers persist, a stopped session resumes, skips are not asked again, forgetting deletes.

    python3 -I research/test_personal.py
"""

import builtins
import contextlib
import io
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import personal  # noqa: E402

BASE = 1_760_000_000_000


def events(stretches=40):
    out = []
    for i in range(stretches):
        at = BASE + i * personal.STRETCH_MS
        out += [{"occurred_at_ms": at + n * 1000, "event_type": "agent.tool.start", "actor": "agent", "payload": {"tool": "bash"}, "project_id": "p"} for n in range(6)]
        if i % 4 == 0:
            out.append({"occurred_at_ms": at + 500, "event_type": "human.prompt.submit", "actor": "human", "payload": {}, "project_id": "p"})
    return out


def run(folder, answers, count=10):
    feed = iter(answers)

    def fake(_prompt=""):
        try:
            return next(feed)
        except StopIteration:
            raise EOFError

    with mock.patch.object(builtins, "input", fake), contextlib.redirect_stdout(io.StringIO()) as out:
        personal.label(folder, count, days=365)
    return out.getvalue()


class Labelling(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.folder = Path(self.dir.name)
        (self.folder / "events.jsonl").write_text("\n".join(json.dumps(e) for e in events()))
        (self.folder / "consent.json").write_text(json.dumps({"version": personal.CONSENT_VERSION}))

    def tearDown(self):
        self.dir.cleanup()

    def labels(self):
        return personal.read_labels(self.folder)

    def test_answers_are_saved_with_the_right_class(self):
        run(self.folder, ["w", "d", "n", "k", "x", "a", "r", "q"])
        classes = sorted(l["class"] for l in self.labels())
        self.assertEqual(classes, sorted(["eligible_human", "eligible_delegated", "routine", "eligible_human", "unrelated", "absence", "routine"]))

    def test_a_stopped_session_resumes_without_repeating_a_stretch(self):
        run(self.folder, ["w", "w", "q"])
        first = {l["from_ms"] for l in self.labels()}
        run(self.folder, ["d", "d", "q"])
        again = self.labels()
        self.assertEqual(len(again), 4)
        self.assertEqual(len({l["from_ms"] for l in again}), 4)
        self.assertTrue(first <= {l["from_ms"] for l in again})

    def test_skips_are_remembered_and_never_become_labels(self):
        run(self.folder, ["s", "s", "q"])
        self.assertEqual(self.labels(), [])
        skipped = json.loads((self.folder / "skipped.json").read_text())
        self.assertEqual(len(skipped), 2)
        run(self.folder, ["w"] * 40)
        asked = {l["from_ms"] for l in self.labels()}
        self.assertFalse(asked & {s["from_ms"] for s in skipped})

    def test_end_of_input_stops_cleanly_and_keeps_what_was_answered(self):
        run(self.folder, ["w", "w"])
        self.assertEqual(len(self.labels()), 2)

    def test_unattended_agent_stretches_come_first(self):
        pool = personal.stretches(personal.read_events(self.folder), 0, [])
        quiet = {at for at, found in pool.items() if personal.unattended(found)}
        picked = personal.choose(pool, 9)
        self.assertGreaterEqual(len(quiet & set(picked)), 3)

    def test_holdout_spans_different_days_even_when_one_day_is_busy(self):
        pool = {BASE + day * 86_400_000 + slot * personal.STRETCH_MS: []
                for day in range(15) for slot in range(30 if day < 5 else 1)}
        picked = personal.choose(pool, 10)
        self.assertEqual(len(set(picked)), 10)
        for split, expected in (("test", 3), ("calibration", 2)):
            days = {personal.day_of(at) for at in picked if personal.split_of(personal.day_of(at)) == split}
            self.assertEqual(len(days), expected)

    def test_forget_deletes_answers_and_keeps_traces(self):
        run(self.folder, ["w", "q"])
        with contextlib.redirect_stdout(io.StringIO()):
            with mock.patch.object(builtins, "input", lambda _="": "no"):
                personal.forget(self.folder, confirmed=False)
        self.assertTrue((self.folder / "labels.json").exists())
        with contextlib.redirect_stdout(io.StringIO()):
            personal.forget(self.folder, confirmed=True)
        self.assertFalse((self.folder / "labels.json").exists())
        self.assertTrue((self.folder / "events.jsonl").exists())

    def test_nothing_is_asked_or_stored_without_consent(self):
        (self.folder / "consent.json").unlink()
        out = run(self.folder, ["no", "w", "w"])
        self.assertIn("Nothing was stored", out)
        self.assertEqual(self.labels(), [])
        self.assertFalse((self.folder / "consent.json").exists())
        self.assertFalse((self.folder / "labels.json").exists())

    def test_consent_is_recorded_once_and_withdrawn_by_forgetting(self):
        (self.folder / "consent.json").unlink()
        run(self.folder, ["yes", "w", "q"])
        self.assertTrue((self.folder / "consent.json").exists())
        self.assertEqual(len(self.labels()), 1)
        out = run(self.folder, ["q"])
        self.assertNotIn("Before you answer", out, "it does not ask again")
        with contextlib.redirect_stdout(io.StringIO()):
            personal.forget(self.folder, confirmed=True)
        self.assertFalse((self.folder / "consent.json").exists())
        self.assertIn("Before you answer", run(self.folder, ["no"]))

    def test_training_refuses_without_consent(self):
        (self.folder / "consent.json").unlink()
        with self.assertRaises(SystemExit):
            personal.train(self.folder, Path("/nonexistent"), "personal")

    def test_a_folder_inside_a_repository_is_refused(self):
        repo = Path(personal.REPO)
        with mock.patch.object(sys, "argv", ["personal.py", "label", str(repo)]):
            with self.assertRaises(SystemExit):
                personal.main()


if __name__ == "__main__":
    unittest.main()
