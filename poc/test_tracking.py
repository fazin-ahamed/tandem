# SPDX-License-Identifier: AGPL-3.0-only
"""Accounting and intake rules for coding agents: reply time, automated prompts, AI heartbeats, project discovery."""

from contextlib import closing
import base64
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import unittest
from unittest.mock import patch
from urllib.request import Request, urlopen

import tandem_core as tandem

S = 1000


def event(kind, seconds, project="a", session="s", source="claude"):
    return tandem.Event(source, kind, project, session, seconds * S)


def turn(prompt, done, **extra):
    return [event("human_turn", prompt, **extra), event("agent_start", prompt, **extra), event("agent_stop", done, **extra)]


class ReplyTimeTests(unittest.TestCase):
    def totals(self, events, end=10_000):
        totals, timeline = tandem.summarize(events, end * S)
        return totals, timeline

    def test_reply_to_a_finished_agent_counts_as_inferred_time(self):
        totals, timeline = self.totals(turn(0, 600) + turn(840, 900))
        self.assertEqual(totals["a"]["tracked_ms"], 240 * S)
        self.assertEqual(totals["a"]["human_supported_ms"], 0)
        self.assertEqual(totals["a"]["agent_observed_ms"], 660 * S)
        self.assertEqual([row["state"] for row in timeline if row["project"]], ["tracked_uncertain"])

    def test_agent_run_alone_and_late_replies_count_nothing(self):
        totals, _ = self.totals(turn(0, 600) + turn(901, 960))
        self.assertEqual(totals["a"]["tracked_ms"], 0)

    def test_one_shot_runs_in_new_sessions_never_chain(self):
        events = turn(0, 30, session="one") + turn(60, 90, session="two") + turn(120, 150, session="three")
        self.assertEqual(self.totals(events)[0]["a"]["tracked_ms"], 0)

    def test_steering_a_running_agent_counts_between_close_prompts(self):
        events = [event("human_turn", 0), event("agent_start", 0), event("human_turn", 100),
                  event("human_turn", 300), event("agent_stop", 400)]
        totals, _ = self.totals(events)
        self.assertEqual(totals["a"]["tracked_ms"], 100 * S)

    def test_pause_breaks_reply_time(self):
        totals, _ = tandem.summarize(turn(0, 100) + turn(200, 250), 1000 * S, pauses=(150 * S,))
        self.assertEqual(totals["a"]["tracked_ms"], 0)

    def test_parallel_replies_on_two_projects_are_left_unallocated(self):
        events = (turn(0, 100) + turn(200, 210)
                  + turn(0, 100, project="b", session="t") + turn(200, 210, project="b", session="t"))
        totals, timeline = self.totals(events)
        self.assertEqual(sum(row["tracked_ms"] for row in totals.values()), 0)
        self.assertIn("project_conflict", {row["state"] for row in timeline})

    def test_switch_breaks_reply_inference_and_preserves_direct_editor_work(self):
        events = turn(0, 100) + turn(200, 210)
        events += [event("interaction", second, project="b", session="focus", source="vscode") for second in (120, 140, 160)]
        totals, _ = self.totals(events)
        self.assertEqual(totals["b"]["human_supported_ms"], 40 * S)
        self.assertEqual(totals["a"]["tracked_ms"], 0)

    def test_reply_can_restart_at_an_observed_return_within_the_original_cap(self):
        for kind in ("interaction", "presence", "human_turn"):
            with self.subTest(kind=kind):
                elsewhere = event(kind, 120, project="b", session="other")
                back = event("interaction", 175, source="vscode")
                for reply, expected in ((200, 25), (400, 225), (401, 0)):
                    events = turn(0, 100) + [elsewhere, back] + turn(reply, reply + 10)
                    self.assertEqual(self.totals(reversed(events))[0]["a"]["tracked_ms"], expected * S)

    def test_background_events_do_not_interrupt_a_reply(self):
        elsewhere = [event(kind, stamp, project="b") for kind, stamp in
                     (("agent_start", 115), ("editor", 130), ("agent_stop", 150))]
        self.assertEqual(self.totals(turn(0, 100) + elsewhere + turn(200, 210))[0]["a"]["tracked_ms"], 100 * S)

    def test_simultaneous_project_observations_cannot_establish_a_return(self):
        for stamp in (100, 150):
            also = [event("presence", stamp, project=project) for project in ("a", "b")]
            for data in (also, reversed(also)):
                self.assertEqual(self.totals(turn(0, 100) + list(data) + turn(200, 210))[0]["a"]["tracked_ms"], 0)

    def test_silent_gap_syncs_only_as_inferred_even_when_followed_by_a_real_prompt(self):
        totals, timeline = self.totals(turn(0, 100) + turn(200, 210))
        self.assertEqual(totals["a"]["human_supported_ms"], 0)
        self.assertEqual(tandem.tandem_sync.day_buckets(timeline, {"a": "remote"}, 210, 0)[0], [
            {"start_s": 100, "end_s": 200, "project": "remote", "human_supported": False},
        ])


class IntakeTests(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.root = Path(self.directory.name).resolve()
        self.repo = self.root / "repo"
        (self.repo / ".git").mkdir(parents=True)
        self.state = self.root / "state"
        tandem.initialize(self.state, [("Repo", self.repo)])

    def kinds(self, payload, source):
        with closing(tandem.connect(self.state)) as db:
            token, projects = tandem.settings(db)
        return [item.kind for item in tandem.harness_event(payload, source, projects, token, 5000)]

    def test_command_hooks_map_to_prompts_and_stops(self):
        base = {"session_id": "abc", "cwd": str(self.repo)}
        for source, start, stop in [("claude", "UserPromptSubmit", "Stop"), ("codex", "UserPromptSubmit", "Interrupt"),
                                    ("copilot", "UserPromptSubmit", "Stop"), ("droid", "UserPromptSubmit", "SessionEnd"),
                                    ("qwen", "UserPromptSubmit", "Stop"), ("gemini", "BeforeAgent", "AfterAgent"),
                                    ("hermes", "pre_llm_call", "post_llm_call")]:
            with self.subTest(source=source):
                self.assertEqual(self.kinds({**base, "hook_event_name": start}, source), ["human_turn", "agent_start"])
                self.assertEqual(self.kinds({**base, "hook_event_name": stop}, source), ["agent_stop"])
                self.assertEqual(self.kinds({**base, "hook_event_name": "PreToolUse"}, source), [])

    def test_plugin_events_and_subagent_payloads(self):
        base = {"session_id": "abc", "cwd": str(self.repo)}
        for source in ("pi", "omp", "opencode", "kilo", "amp"):
            self.assertEqual([self.kinds({**base, "event": name}, source) for name in ("prompt", "start", "stop")],
                             [["human_turn"], ["agent_start"], ["agent_stop"]])
        self.assertEqual(self.kinds({**base, "hook_event_name": "UserPromptSubmit", "agent_id": "child"}, "codex"), [])
        self.assertEqual(self.kinds({"hook_event_name": "pre_llm_call", "session_id": "x", "cwd": str(self.repo),
                                     "extra": {"parent_session_id": "p"}}, "hermes"), [])

    def test_automated_prompts_start_the_agent_without_a_human_turn(self):
        base = {"hook_event_name": "UserPromptSubmit", "session_id": "abc", "cwd": str(self.repo)}
        for prompt in ("<task-notification>\n<task-id>1</task-id>", "[SYSTEM NOTIFICATION - NOT USER INPUT]\nx"):
            self.assertEqual(self.kinds({**base, "prompt": prompt}, "claude"), ["agent_start"])
        self.assertEqual(self.kinds({**base, "tandem_automated": True}, "claude"), ["agent_start"])
        self.assertEqual(self.kinds({**base, "prompt": "fix the <div> layout"}, "claude"), ["human_turn", "agent_start"])

    def test_ai_heartbeats_from_wakatime_never_count_as_editor_work(self):
        with closing(tandem.connect(self.state)) as db:
            _, projects = tandem.settings(db)
        entity = str(self.repo / "main.py")
        human = {"type": "file", "entity": entity, "time": 5, "category": "coding", "ai_line_changes": None}
        self.assertIsNotNone(tandem.heartbeat(human, projects, 5000))
        for marker in ({"category": "ai coding"}, {"ai_session": "s1"}, {"ai_line_changes": -3},
                       {"ai_input_tokens": 10}, {"ai_output_tokens": 4}, {"ai_prompt_length": 12}):
            self.assertIsNone(tandem.heartbeat({**human, **marker}, projects, 5000), marker)


class DiscoveryTests(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.home = Path(self.directory.name).resolve() / "home"
        self.home.mkdir()
        patched = patch.dict(os.environ, {"HOME": str(self.home), "USERPROFILE": str(self.home)})
        patched.start()
        self.addCleanup(patched.stop)
        self.state = self.home.parent / "state"
        tandem.initialize(self.state, [])
        with closing(tandem.connect(self.state)) as db, db:
            tandem.set_preference(db, "auto_projects", "on")

    def repo(self, relative):
        path = self.home / relative
        (path / ".git").mkdir(parents=True)
        (path / "src").mkdir()
        return path

    def locate(self, path):
        with closing(tandem.connect(self.state)) as db:
            _, projects = tandem.settings(db)
            project = tandem.locate(db, str(path), projects)
            labels = [row[1] for row in tandem.settings(db)[1]]
        return project, labels

    def test_a_git_project_registers_itself_once(self):
        repo = self.repo("code/rocket")
        first, labels = self.locate(repo / "src" / "main.py")
        self.assertIsNotNone(first)
        self.assertEqual(self.locate(repo)[0], first)
        self.assertEqual(labels, ["rocket"])
        other, labels = self.locate(self.repo("play/rocket"))
        self.assertNotEqual(other, first)
        self.assertEqual(sorted(labels), ["rocket", "rocket 2"])

    def test_discovery_skips_home_hidden_vendored_ignored_and_plain_folders(self):
        (self.home / ".git").mkdir()
        (self.home / "notes").mkdir()
        hidden = self.repo(".local/share/nvim/lazy/plugin")
        vendored = self.repo("code/app/node_modules/dep")
        ignored = self.repo("code/secret")
        with closing(tandem.connect(self.state)) as db, db:
            tandem.set_preference(db, "ignored_roots", json.dumps([str(ignored)]))
        for path in (self.home / "notes", hidden, vendored, ignored, self.home):
            self.assertIsNone(self.locate(path)[0], path)

    def test_discovery_is_off_by_default_and_while_paused(self):
        repo = self.repo("code/quiet")
        with closing(tandem.connect(self.state)) as db:
            tandem.set_capture_paused(db, True)
        self.assertIsNone(self.locate(repo)[0])
        with closing(tandem.connect(self.state)) as db:
            tandem.set_capture_paused(db, False)
        with closing(tandem.connect(self.state)) as db, db:
            tandem.set_preference(db, "auto_projects", "off")
        self.assertIsNone(self.locate(repo)[0])

    def test_linked_worktrees_belong_to_their_main_project(self):
        repo = self.repo("code/engine")
        worktree = self.home / ".t3" / "worktrees" / "engine" / "feature"
        admin = repo / ".git" / "worktrees" / "feature"
        admin.mkdir(parents=True)
        worktree.mkdir(parents=True)
        (worktree / ".git").write_text(f"gitdir: {admin}\n", encoding="utf-8")
        main, _ = self.locate(repo)
        branch, labels = self.locate(worktree / "main.py")
        self.assertEqual(branch, main)
        self.assertEqual(labels, ["engine"])
        self.assertIsNone(self.locate(worktree / ".env")[0])


class HookSafetyTests(unittest.TestCase):
    def run_hook(self, *arguments, payload=b"{}", script=None):
        return subprocess.run([sys.executable, script or tandem.__file__, *arguments], input=payload,
                              capture_output=True, timeout=30)

    def test_a_hook_never_blocks_the_harness(self):
        with tempfile.TemporaryDirectory() as directory:
            for arguments in (["--state", directory, "hook", "claude"], ["--state", directory, "hook", "unknown-tool"],
                              ["--state", directory, "hook", "claude", "--brand-new-flag"], ["hook"]):
                done = self.run_hook(*arguments, payload=b"not json")
                self.assertEqual((done.returncode, done.stdout), (0, b""), arguments)


class ServerAndWeekTests(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.root = Path(self.directory.name).resolve()
        (self.root / "repo").mkdir()
        tandem.initialize(self.root / "state", [("Repo", self.root / "repo")])
        with closing(tandem.connect(self.root / "state")) as db:
            self.token, _ = tandem.settings(db)

    def post_prompt(self, idle, preference=None):
        if preference:
            with closing(tandem.connect(self.root / "state")) as db, db:
                tandem.set_preference(db, "presence_check", preference)
        with tandem.Recorder(self.root / "state", 0) as server:
            threading.Thread(target=server.serve_forever, daemon=True).start()
            with patch.object(server, "input_idle_ms", return_value=idle):
                body = json.dumps({"hook_event_name": "UserPromptSubmit", "session_id": f"s{idle}{preference}",
                                   "cwd": str(self.root / "repo")}).encode()
                request = Request(f"http://{server.host}{tandem.HOOK_ACTIVITY}claude", body, {
                    "Authorization": "Basic " + base64.b64encode(self.token.encode()).decode(),
                    "Content-Type": "application/json"})
                with urlopen(request, timeout=10) as response:
                    self.assertEqual(response.status, 201)
            server.shutdown()
        with closing(tandem.connect(self.root / "state")) as db:
            kinds = [kind for kind, in db.execute("SELECT kind FROM events ORDER BY kind")]
        with closing(tandem.connect(self.root / "state")) as db, db:
            db.execute("DELETE FROM events")
        return kinds

    def test_prompts_sent_while_nobody_touches_the_computer_are_not_yours(self):
        self.assertEqual(self.post_prompt(0), ["agent_start", "human_turn"])
        self.assertEqual(self.post_prompt(None), ["agent_start", "human_turn"])
        self.assertEqual(self.post_prompt(600_000), ["agent_start"])
        self.assertEqual(self.post_prompt(600_001, preference="off"), ["agent_start", "human_turn"])

    def test_the_week_view_and_the_report_agree_on_reply_time(self):
        day = tandem.DAY_MS
        left = 40 * day
        with closing(tandem.connect(self.root / "state")) as db:
            _, [(project, _, _)] = tandem.settings(db)
            events = [tandem.Event("pi", kind, project, "s", left + offset * 1000) for kind, offset in (
                ("agent_start", -100), ("agent_stop", -40), ("human_turn", 60), ("agent_start", 60),
                ("agent_stop", 400), ("human_turn", 520))]
            tandem.append_events(db, events, left + day)
            bounds = tuple(left + index * day for index in range(8))
            [row] = tandem.week_summary(db, bounds, left + day)["projects"]
            totals, _ = tandem.summarize(events, left + day)
        # The reply that straddles midnight is split; only its part inside the week shows.
        self.assertEqual(row["tracked_ms"][0], 60_000 + 120_000)
        self.assertEqual(totals[project]["tracked_ms"], 100_000 + 120_000)
        self.assertEqual(row["human_supported_ms"][0], 0)

    def test_ignoring_a_folder_removes_it_and_stops_it_coming_back(self):
        with closing(tandem.connect(self.root / "state")) as db:
            _, [(project, _, root)] = tandem.settings(db)
            now = tandem.now_ms()
            tandem.append_events(db, [tandem.Event("pi", "agent_start", project, "s", now)], now)
            self.assertIn("Removed Repo", tandem.ignore_folder(db, root))
            self.assertEqual(tandem.settings(db)[1], [])
            self.assertEqual(db.execute("SELECT count(*) FROM events").fetchone()[0], 0)
            self.assertIn(str(root), json.loads(tandem.preference(db, "ignored_roots")))


class WaylandIdleTests(unittest.TestCase):
    def test_idle_events_are_read_before_answering(self):
        import presence

        monitor = presence.WaylandInput.__new__(presence.WaylandInput)
        monitor.display, monitor.last_input, monitor.idle_since = 1, 0, None

        class Library:
            def wl_display_roundtrip(self, display):
                # The compositor's "idled" event only reaches us when the connection is read.
                monitor._notification_event(None, 1)
                return 0

            def wl_display_dispatch_pending(self, display):
                return 0

        monitor.library = Library()
        with patch.object(presence.time, "monotonic", side_effect=[100.0, 130.0]):
            self.assertEqual(monitor.idle_ms(), 30_000)
        monitor.library.wl_display_roundtrip = lambda display: -1
        with self.assertRaises(OSError):
            monitor.idle_ms()


class DashboardToolTests(unittest.TestCase):
    def test_the_week_lists_tools_that_reported(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            (root / "repo").mkdir()
            tandem.initialize(root / "state", [("Repo", root / "repo")])
            with closing(tandem.connect(root / "state")) as db:
                _, [(project, _, _)] = tandem.settings(db)
                received = tandem.now_ms()
                tandem.append_events(db, [tandem.Event("omp", "agent_start", project, "x", received - 1000)], received)
            with tandem.Recorder(root / "state", 0) as server:
                threading.Thread(target=server.serve_forever, daemon=True).start()
                day = tandem.DAY_MS
                bounds = ",".join(str(received - 6 * day + index * day) for index in range(8))
                request = Request(f"http://{server.host}/v1/dashboard/week?bounds={bounds}",
                                  headers={"Authorization": f"Bearer {server.dashboard_key}"})
                with urlopen(request, timeout=10) as response:
                    body = json.load(response)
                server.shutdown()
            self.assertEqual(list(body["tools"]), ["omp"])



class UnattendedRunTests(unittest.TestCase):
    def runs(self, events, projects=("a",), start=0, end=10_000, **boundaries):
        _, timeline = tandem.summarize(events, 10_000 * S, **boundaries)
        return tandem.tandem_sync.unattended_runs(timeline, set(projects), start * S, end * S)

    def run_events(self, start, stop, project="a", session="s"):
        return [event("agent_start", start, project, session), event("agent_stop", stop, project, session)]

    def test_a_finished_run_with_no_one_there_is_a_candidate_and_adds_no_tracked_time(self):
        events = self.run_events(100, 700)
        self.assertEqual(self.runs(events), [(100, 700)])
        self.assertEqual(tandem.summarize(events, 1000 * S)[0]["a"]["tracked_ms"], 0)

    def test_your_time_on_any_project_comes_first(self):
        # Direct editor work on another project during the run takes those seconds.
        events = self.run_events(0, 600) + [event("interaction", t, "b", "", "vscode") for t in (200, 230)]
        self.assertEqual(self.runs(sorted(events, key=lambda e: e.observed_ms)), [(0, 200), (230, 600)])

    def test_competing_runs_on_two_projects_stay_unassigned_and_same_project_runs_share_a_clock(self):
        events = sorted(self.run_events(0, 600) + self.run_events(400, 900, "b", "t"), key=lambda e: e.observed_ms)
        self.assertEqual(self.runs(events), [(0, 400)])
        self.assertEqual(self.runs(events, projects=("b",)), [(600, 900)])
        same = sorted(self.run_events(0, 600) + self.run_events(300, 900, session="u"), key=lambda e: e.observed_ms)
        self.assertEqual(self.runs(same), [(0, 900)])

    def test_runs_without_a_stop_or_across_a_pause_never_qualify(self):
        self.assertEqual(self.runs([event("agent_start", 0)]), [])
        self.assertEqual(self.runs(self.run_events(0, 600), pauses=(300 * S,)), [])

    def test_runs_are_clipped_to_the_claim_and_rounded_inward(self):
        events = [tandem.Event("claude", "agent_start", "a", "s", 1_500), tandem.Event("claude", "agent_stop", "a", "s", 9_999)]
        self.assertEqual(self.runs(events), [(2, 9)])
        self.assertEqual(self.runs(self.run_events(0, 600), start=100, end=300), [(100, 300)])

    def test_the_recorder_builds_a_packet_only_for_a_paired_project(self):
        remote = "1a2b3c4d-bcde-fedc-0123-987654321abc"
        submission = "9f8e7d6c-1234-4321-abcd-0123456789ab"
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "repo").mkdir()
            tandem.initialize(root / "state", [("Fixture", root / "repo")])
            with closing(tandem.connect(root / "state")) as db:
                _, [(project, _, _)] = tandem.settings(db)
                tandem.tandem_sync.configure(db, "https://tandem.example", "a" * 43, {project: remote})
                base = tandem.now_ms() // 1000 - 3600
                with db:
                    db.executemany("INSERT INTO events VALUES (?,?,?,?,?,?)", [
                        ("claude", kind, project, "s", (base + offset) * S, (base + offset) * S)
                        for kind, offset in (("agent_start", 60), ("agent_stop", 660))])
                request = {"kind": "unattended", "version": 1, "submission": submission, "project": remote,
                           "start_s": base, "end_s": base + 3000}
                packet = tandem.tandem_sync.evidence_packet(db, request, tandem.now_ms(), tandem.read_report)
                self.assertEqual(packet, {"kind": "unattended", "version": 1, "submission": submission,
                                          "runs": [{"start_s": base + 60, "end_s": base + 660}]})
                for bad in ({**request, "project": "2a2b3c4d-bcde-fedc-0123-987654321abc"},
                            {**request, "end_s": base + 20 * 86_400}, {**request, "extra": 1}):
                    with self.assertRaises(tandem.tandem_sync.SyncError):
                        tandem.tandem_sync.evidence_packet(db, bad, tandem.now_ms(), tandem.read_report)

if __name__ == "__main__":
    unittest.main()
