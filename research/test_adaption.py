# SPDX-License-Identifier: AGPL-3.0-only
import json
from pathlib import Path
import tempfile
import unittest

from adaption import convert, parse


def record(split="train", builder="b", session="s", kind="human_edit"):
    data = dict(schema_version="tandem.synthetic.activity.v1", synthetic=True, start_ms=100, end_ms=200,
                session_id=session, builder_id=builder, events=[
                    dict(timestamp_ms=100, event_type=kind, actor="human", project_id="private-project",
                         device_id="private-device", duration_ms=50)])
    output = dict(metadata=dict(split=split), labels=[{"from_ms": 100, "to_ms": 200, "class": "eligible_human"}],
                  totals_ms={"eligible_human": 100, "absence": 0})
    return dict(enhanced_prompt="Infer\n" + json.dumps(data),
                enhanced_completion=json.dumps(dict(input=json.dumps(data), output=output)))


class Adaption(unittest.TestCase):
    def test_compact_prompt_example(self):
        prompt = Path(__file__).resolve().parents[1] / "models/adaption-v1/next-batch.md"
        inputs, output = [line for line in prompt.read_text().splitlines() if line.startswith("{")]
        row = dict(enhanced_prompt=inputs, enhanced_completion=output)
        session, labels, _ = parse(json.dumps(row))
        self.assertEqual([s["from_ms"] for s in labels], [0, 5000, 60000])
        self.assertEqual(labels[-1]["to_ms"], session["end_ms"])
        for bad_end in (5000, 120001):
            answer = json.loads(output)
            answer["labels"][1]["to_ms"] = bad_end
            with self.assertRaises(ValueError):
                parse(json.dumps(dict(row, enhanced_completion=answer)))

    def test_reject_invalid_supervision(self):
        for error in ("gap", "totals", "prompt", "actual"):
            row = record()
            answer = json.loads(row["enhanced_completion"])
            if error == "gap":
                answer["output"]["labels"][0]["from_ms"] += 1
            elif error == "totals":
                answer["output"]["totals_ms"]["absence"] = 1
            elif error == "prompt":
                row["enhanced_prompt"] = row["enhanced_prompt"].replace("human_edit", "human_prompt")
            else:
                answer["input"] = json.loads(answer["input"])
                answer["input"]["synthetic"] = False
                row["enhanced_prompt"] = json.dumps(answer["input"])
            row["enhanced_completion"] = json.dumps(answer)
            with self.subTest(error=error), self.assertRaises(ValueError):
                parse(json.dumps(row))

    def test_missing_calibration_reserves_whole_training_builders(self):
        rows = [record(builder="c", session="c1", kind="human_prompt"),
                record(builder="c", session="c2", kind="human_terminal"),
                record(builder="a", session="a1"),
                record(builder="a", session="a2", kind="human_prompt"),
                record("test", "d", "d1", "project_focus")]
        with tempfile.TemporaryDirectory() as folder:
            out = Path(folder) / "data"
            counts = convert(map(json.dumps, rows), out)
            self.assertEqual(counts, {"calibration": 2, "train": 1, "test": 1, "split overlap": 1})
            sessions = json.loads((out / "dataset.json").read_text())["sessions"]
            self.assertEqual([s["events"] for s in sessions], [f"{i}.events.jsonl" for i in (5, 1, 2, 3)])

    def test_holdout_wins_over_duplicates_and_matching_patterns(self):
        rows = [record(), record(), record(builder="held", session="bad-builder"),
                record(session="test-id"), record(session="bad-pattern", kind="human_prompt"),
                record("calibration", "cal", "cal-id", "human_terminal"),
                record("test", "held", "test-id", "human_prompt")]
        with tempfile.TemporaryDirectory() as folder:
            out = Path(folder) / "data"
            convert(map(json.dumps, rows), out)
            sessions = json.loads((out / "dataset.json").read_text())["sessions"]
            self.assertEqual([s["split"] for s in sessions], ["test", "calibration", "train"])
            text = (out / sessions[-1]["events"]).read_text()
            self.assertNotIn("private", text)
            self.assertEqual(json.loads(text)["duration_ms"], 50)
