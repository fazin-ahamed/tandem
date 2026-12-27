# SPDX-License-Identifier: AGPL-3.0-only
"""Run with python3 -m unittest discover -s packaging -p 'test_release_references.py'."""
from contextlib import redirect_stderr
from io import StringIO
from pathlib import Path
import shutil
import tempfile
import unittest

import release_references as refs


class ReleaseReferences(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        for path in [refs.DOC, refs.SMOKE, refs.STATIC / "recorder-update.txt",
                     refs.STATIC / "install.sh", refs.STATIC / "windows.txt",
                     "crates/daemon/src/update.rs", "site/index.html", "README.md"]:
            (self.root / path).parent.mkdir(exist_ok=True, parents=True)
            shutil.copyfile(refs.ROOT / path, self.root / path)
        self.tag, self.sums = refs.manifest(self.root)
        self.stderr = self.enterContext(redirect_stderr(StringIO()))

    def change(self, path, before, after):
        file = self.root / path
        text = file.read_text()
        self.assertIn(before, text)
        file.write_text(text.replace(before, after))

    def test_current_and_next_tag_preserve_history_and_regenerate_once(self):
        self.assertEqual(refs.check(self.root), self.tag)
        for path in [refs.DOC, refs.SMOKE]:
            old = (self.root / path).read_text()
            future = refs.refresh(path, old, "v3.22.5-beta.31")
            self.assertNotIn(self.tag, future)
            self.assertEqual(refs.refresh(path, future, self.tag), old)
            if path == refs.DOC:
                self.assertIn("Measured on v3.0.0-beta.5", future)

    def test_windows_expectation_and_linux_version_drift(self):
        self.change(refs.DOC, f"expect `tandem {self.tag}`", "expect `3.0.0-beta.18`")
        self.change(refs.SMOKE, self.tag, "v3.3.3")
        with self.assertRaisesRegex(ValueError, "needs"):
            refs.check(self.root)
        self.assertEqual(refs.check(self.root, write=True), self.tag)
        for path in [refs.DOC, refs.SMOKE]:
            self.assertEqual((self.root / path).read_bytes(), (refs.ROOT / path).read_bytes())

    def test_generator_fails_closed_on_missing_or_duplicate_versions(self):
        smoke = (self.root / refs.SMOKE).read_text()
        for text in ("", smoke + "\n" + smoke):
            with self.assertRaisesRegex(ValueError, "Missing or duplicate"):
                refs.refresh(refs.SMOKE, text, self.tag)

    def test_tampered_manifest_never_generates_references(self):
        before = (self.root / refs.DOC).read_bytes()
        self.change(refs.STATIC / "recorder-update.txt", self.tag, "v3.91.5")
        with self.assertRaisesRegex(ValueError, "signature"):
            refs.check(self.root, write=True)
        self.assertEqual((self.root / refs.DOC).read_bytes(), before)

    def test_stale_hosted_files_fail_and_remain_read_only(self):
        self.change(refs.STATIC / "install.sh", self.sums["install.sh"], "0" * 64)
        self.change(refs.STATIC / "windows.txt", self.tag, "v3.99.9")
        self.change("site/index.html", self.tag, "v3.99.9")
        (self.root / "README.md").write_text("Historical release")
        with self.assertRaises(ValueError) as error:
            refs.check(self.root, write=True)
        for name in ("install.sh", "windows.txt", "site/index.html"):
            self.assertIn(name, str(error.exception))
        self.assertIn("README.md", self.stderr.getvalue())
        self.assertEqual((self.root / "README.md").read_text(), "Historical release")
        self.assertIn("v3.99.9", (self.root / "site/index.html").read_text())
