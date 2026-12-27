# SPDX-License-Identifier: AGPL-3.0-only
"""Add sensor dropout to synthetic training days or replay matched test sessions."""

import argparse
import json
from pathlib import Path


def visible(e):
    return e["actor"] != "human" or e["event_type"] in ("human.prompt.submit", "human.intervention")


def prepare(root, out, mode):
    data = json.loads((root / "dataset.json").read_text())
    if data["schema"] != "tandem.dataset.v1" or data["data"] != "synthetic":
        raise ValueError("expected a synthetic Tandem dataset")
    out.mkdir()
    sessions, extra = [], []
    for i, session in enumerate(data["sessions"]):
        paths = [root / session[k] for k in ("events", "labels")]
        if any(p.parent != root or p.is_symlink() or not p.is_file() for p in paths):
            raise ValueError("expected regular files in the dataset directory")
        events, labels = paths
        original = events.read_text()
        current = dict(session, events=f"{i}.events.jsonl", labels=f"{i}.labels.json")
        if session["split"] == ("train" if mode == "augment" else "test"):
            kept = []
            changed = False
            for line in original.splitlines(keepends=True):
                if not line.strip():
                    continue
                e = json.loads(line)
                if not visible(e):
                    changed = True
                else:
                    kept.append(line)
            if mode == "augment":
                if changed and kept:
                    twin = dict(current, events=f"{i}.masked.jsonl")
                    (out / twin["events"]).write_text("".join(kept))
                    extra.append(twin)
            elif not changed:
                continue
            elif mode == "masked":
                original = "".join(kept)
        (out / current["events"]).write_text(original)
        (out / current["labels"]).write_bytes(labels.read_bytes())
        sessions.append(current)
    data.update(name=f"{data['name']}-{mode}", sessions=sessions + extra)
    (out / "dataset.json").write_text(json.dumps(data))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("data", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("mode", choices=["augment", "original", "masked"])
    args = parser.parse_args()
    prepare(args.data, args.out, args.mode)
