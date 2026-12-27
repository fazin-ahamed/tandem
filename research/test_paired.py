# SPDX-License-Identifier: AGPL-3.0-only
import json
from pathlib import Path
import tempfile
import unittest

from paired import prepare


class Paired(unittest.TestCase):
    def test_same_labels_and_builder_without_holdout_augmentation(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            prompt = '{"actor":"human","event_type":"human.prompt.submit"}\n'
            edit = '{"actor":"human","event_type":"human.activity.span"}\n'
            (root / "both").write_text(prompt + edit)
            (root / "only").write_text(prompt)
            (root / "labels").write_text("[]")
            rows = [dict(builder=s, events=e, labels="labels", split=s, cutoff_ms=100)
                    for s in ("train", "calibration", "test") for e in ("both", "only")]
            (root / "dataset.json").write_text(json.dumps(dict(
                data="synthetic", schema="tandem.dataset.v1", name="sample", sessions=rows)))
            for mode in ("augment", "original", "masked"):
                out = root / mode
                prepare(root, out, mode)
                result = json.loads((out / "dataset.json").read_text())["sessions"]
                if mode == "augment":
                    self.assertEqual(len(result), 7)
                    self.assertEqual(result[-1], dict(result[0], events="0.masked.jsonl"))
                    self.assertEqual((out / result[-1]["events"]).read_text(), prompt)
                    self.assertEqual((out / result[4]["events"]).read_text(), prompt + edit)
                else:
                    self.assertEqual(len(result), 5)
                    self.assertEqual(result[-1]["split"], "test")
                    self.assertEqual((out / result[-1]["events"]).read_text(),
                                     prompt if mode == "masked" else prompt + edit)
