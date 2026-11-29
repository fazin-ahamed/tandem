# SPDX-License-Identifier: AGPL-3.0-only
"""End-to-end checks of `tandem setup` in a throwaway home, with stand-in editor and agent commands."""

from contextlib import closing
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

import tandem_core as tandem

PROJECT = Path(tandem.__file__).resolve().parent.parent
SIGN_IN_ENTRY = ("Library/LaunchAgents/org.tandem.recorder.plist" if sys.platform == "darwin"
                 else ".config/autostart/org.tandem.recorder.desktop")


@unittest.skipIf(sys.platform == "win32", "uses POSIX stand-in commands")
class SetupTests(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.root = Path(self.directory.name).resolve()
        self.home = self.root / "home"
        self.bin = self.root / "bin"
        self.bin.mkdir()
        self.home.mkdir()
        self.calls = self.root / "editor-calls.txt"
        for name in ("claude", "codex", "gemini", "hermes", "omp", "opencode"):
            self.stub(name, "exit 0")
        self.stub("code", f'echo "$@" >> "{self.calls}"; [ "$1" = --list-extensions ] && echo tandem.tandem-recorder; exit 0')
        # Only the stand-ins are on PATH, so no real editor or agent on this machine is touched. (/bin is /usr/bin here.)
        self.data = self.home / ".local/share/tandem"
        # TANDEM_HOME pins the data folder, which otherwise differs between Linux and macOS.
        self.env = {"HOME": str(self.home), "PATH": str(self.bin), "TANDEM_HOME": str(self.data),
                    "XDG_CONFIG_HOME": str(self.home / ".config"), "XDG_DATA_HOME": str(self.home / ".local/share")}
        self.addCleanup(self.cli, "uninstall", "--yes")

    def stub(self, name, body):
        path = self.bin / name
        path.write_text(f"#!/bin/sh\n{body}\n", encoding="utf-8")
        path.chmod(0o755)

    def cli(self, *arguments):
        script = self.data / "app/poc/tandem.py"
        script = script if script.exists() and arguments[0] != "setup" else PROJECT / "poc/tandem.py"
        done = subprocess.run([sys.executable, str(script), *arguments], env=self.env, capture_output=True,
                              text=True, timeout=120, stdin=subprocess.DEVNULL)
        log = self.data / "state/recorder.log"
        if done.returncode and log.is_file():
            done.stdout += f"\nrecorder.log:\n{log.read_text(encoding='utf-8', errors='replace')[-2000:]}"
        return done

    def write(self, relative, text, mode=None):
        path = self.home / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
        if mode:
            path.chmod(mode)
        return path

    def commands_in(self, path):
        found = []
        def walk(node):
            if isinstance(node, dict):
                if isinstance(node.get("command"), str):
                    found.append(node["command"])
                list(map(walk, node.values()))
            elif isinstance(node, list):
                list(map(walk, node))
        walk(json.loads(path.read_text(encoding="utf-8")))
        return found

    def events(self):
        with closing(tandem.connect(self.data / "state")) as db:
            return list(db.execute("SELECT source, kind, label FROM events JOIN projects ON projects.id=project "
                                   "ORDER BY observed_ms, kind"))

    def test_setup_connects_everything_keeps_your_settings_and_uninstalls_cleanly(self):
        mine = {"model": "opus", "hooks": {"Stop": [{"hooks": [{"type": "command", "command": "notify-send done"}]}],
                                           "PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "guard"}]}]}}
        dotfile = self.write("dotfiles/claude.json", json.dumps(mine, indent=4) + "\n", mode=0o640)
        claude = self.home / ".claude/settings.json"
        claude.parent.mkdir()
        claude.symlink_to(dotfile)
        jsonc = '{\n  // my theme\n  "theme": "dark"\n}\n'
        gemini = self.write(".gemini/settings.json", jsonc)
        waka_text = "[settings]\napi_url = https://hackatime.hackclub.com/api/hackatime/v1\napi_key = 00000000-0000-4000-8000-000000000000\n"
        waka = self.write(".wakatime.cfg", waka_text)
        hermes_text = "model: example\n"
        hermes = self.write(".hermes/config.yaml", hermes_text)

        done = self.cli("setup", "--yes")
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertIn("[ok]      Claude Code", done.stdout)
        self.assertIn("is not plain JSON", done.stdout)
        self.assertEqual(gemini.read_text(), jsonc)
        self.assertEqual(waka.read_text(), waka_text)
        self.assertIn("approve the Tandem hooks", done.stdout)
        self.assertTrue(claude.is_symlink())
        self.assertEqual(dotfile.stat().st_mode & 0o777, 0o640)
        self.assertIn("\n    \"model\"", dotfile.read_text())
        commands = self.commands_in(claude)
        # Prompt, stop and session end, then the two shell command results.
        self.assertEqual(sum("hook claude --managed" in command for command in commands), 5)
        installed = json.loads(claude.read_text())["hooks"]
        for event in ("PostToolUse", "PostToolUseFailure"):
            [entry] = installed[event]
            self.assertEqual((entry["matcher"], entry["hooks"][0]["async"]), ("Bash", True))
        self.assertIn("notify-send done", commands)
        self.assertIn("guard", commands)
        self.assertEqual(len(list((self.data / "backups").glob("*claude.json"))), 1)
        self.assertIn("hook codex --managed", " ".join(self.commands_in(self.home / ".codex/hooks.json")))
        for plugin, source in ((".omp/agent/extensions/tandem.ts", "omp"), (".config/opencode/plugins/tandem.js", "opencode")):
            text = (self.home / plugin).read_text()
            self.assertIn(f'"hook", "{source}", "--managed"', text)
            self.assertNotIn("__TANDEM", text)
        self.assertIn("hooks:\n  pre_llm_call:", hermes.read_text())
        self.assertIn("--install-extension", self.calls.read_text())
        self.assertTrue((self.home / SIGN_IN_ENTRY).exists())

        again = self.cli("setup", "--yes")
        self.assertEqual(again.returncode, 0, again.stdout + again.stderr)
        self.assertEqual(self.commands_in(claude), commands)

        # A CI machine gets no keyboard input, so the real recorder would drop the prompt as automated.
        with closing(tandem.connect(self.data / "state")) as db, db:
            tandem.set_preference(db, "presence_check", "off")

        # The installed hook command, run the way a harness runs it, registers the git project and records a turn.
        repo = self.home / "code/rocket"
        (repo / ".git").mkdir(parents=True)
        hook = next(command for command in commands if "hook claude" in command)
        for name in ("UserPromptSubmit", "Stop"):
            payload = {"hook_event_name": name, "session_id": "one", "cwd": str(repo), "prompt": "secret words"}
            ran = subprocess.run(["/bin/sh", "-c", hook], input=json.dumps(payload), env=self.env, capture_output=True,
                                 text=True, timeout=30)
            self.assertEqual((ran.returncode, ran.stdout), (0, ""))
        self.assertEqual(self.events(), [("claude", "agent_start", "rocket"), ("claude", "human_turn", "rocket"),
                                         ("claude", "agent_stop", "rocket")])
        self.assertNotIn(b"secret words", (self.data / "state/tandem.sqlite3").read_bytes())

        report = self.cli("doctor")
        self.assertEqual(report.returncode, 0, report.stdout + report.stderr)
        self.assertRegex(report.stdout, r"Claude Code \(also in T3 Code\)\s+connected\s+last report")
        self.assertRegex(report.stdout, r"Gemini CLI\s+not connected")

        removed = self.cli("uninstall", "--yes")
        self.assertEqual(removed.returncode, 0, removed.stdout + removed.stderr)
        self.assertTrue(claude.is_symlink())
        self.assertEqual(json.loads(dotfile.read_text()), mine)
        self.assertFalse((self.home / ".codex/hooks.json").exists())
        self.assertFalse((self.home / ".omp/agent/extensions/tandem.ts").exists())
        self.assertEqual(hermes.read_text(), hermes_text)
        self.assertEqual(waka.read_text(), waka_text)
        self.assertFalse((self.home / SIGN_IN_ENTRY).exists())
        self.assertFalse((self.data / "app").exists())
        self.assertTrue((self.data / "state/tandem.sqlite3").exists())
        # A harness that still holds the old command is never blocked by it.
        ran = subprocess.run(["/bin/sh", "-c", hook], input="{}", env=self.env, capture_output=True, text=True, timeout=30)
        self.assertEqual(ran.returncode, 0)

    def test_wakatime_is_only_changed_on_request_and_restored_exactly(self):
        for original in ("[settings]\napi_key = 00000000-0000-4000-8000-000000000000\n",
                         "[settings]\nkey = 1\n\n[api_urls]\n^/work/ = https://work.example/api/v1|x\n"):
            with self.subTest(original=original):
                waka = self.write(".wakatime.cfg", original)
                self.assertEqual(self.cli("setup", "--yes", "--only", "wakatime", "--also-wakatime").returncode, 0)
                changed = waka.read_text()
                self.assertIn(".* = http://127.0.0.1:", changed)
                self.assertEqual(changed.count("[api_urls]"), 1)
                self.cli("uninstall", "--yes")
                self.assertEqual(waka.read_text(), original)

    def test_a_new_machine_gets_a_wakatime_file_that_points_at_tandem(self):
        self.assertEqual(self.cli("setup", "--yes", "--only", "wakatime").returncode, 0)
        text = (self.home / ".wakatime.cfg").read_text()
        self.assertTrue(text.startswith("# Managed by tandem setup"))
        self.assertIn("sync_ai_disabled = true", text)
        self.cli("uninstall", "--yes")
        self.assertFalse((self.home / ".wakatime.cfg").exists())

    def test_a_hooks_section_you_wrote_and_a_foreign_plugin_are_left_alone(self):
        hermes_text = "hooks:\n  on_session_start:\n    - command: mine\n"
        hermes = self.write(".hermes/config.yaml", hermes_text)
        foreign = self.write(".omp/agent/extensions/tandem.ts", "// someone else's extension\n")
        done = self.cli("setup", "--yes", "--only", "hermes,omp")
        self.assertIn("already has a hooks section", done.stdout)
        self.assertIn("is not Tandem's", done.stdout)
        self.assertEqual(hermes.read_text(), hermes_text)
        self.assertEqual(foreign.read_text(), "// someone else's extension\n")

    def test_purge_only_deletes_what_tandem_made(self):
        # TANDEM_HOME may point at a folder that holds other things, even the home folder itself.
        self.env["TANDEM_HOME"] = str(self.home)
        self.data = self.home
        keep = [self.write("notes.txt", "mine"), self.write("app/my-own-file.txt", "mine"),
                self.write("state/other.db", "mine"), self.write("backups/photo.jpg", "mine")]
        self.assertEqual(self.cli("setup", "--yes", "--only", "claude").returncode, 0)
        removed = self.cli("uninstall", "--yes", "--purge-data")
        self.assertEqual(removed.returncode, 0, removed.stdout + removed.stderr)
        for path in keep:
            self.assertEqual(path.read_text(), "mine", path)
        self.assertFalse((self.home / "state/tandem.sqlite3").exists())
        self.assertFalse((self.home / "app/poc").exists())
        self.assertEqual(list((self.home / "backups").iterdir()), [self.home / "backups/photo.jpg"])

    def test_dry_run_and_a_run_without_a_terminal_change_nothing(self):
        for arguments in (("setup", "--dry-run"), ("setup",)):
            done = self.cli(*arguments)
            self.assertIn("Found on this computer", done.stdout)
            self.assertFalse(self.data.exists())
            self.assertEqual(sorted(self.home.iterdir()), [])
        self.assertEqual(done.returncode, 1)


if __name__ == "__main__":
    unittest.main()
