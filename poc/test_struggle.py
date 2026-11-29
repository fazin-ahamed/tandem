# SPDX-License-Identifier: AGPL-3.0-only
"""Check results and problem loops: what counts as working a failing check through."""

from contextlib import closing
import json
from pathlib import Path
import tempfile
import threading
import unittest
from unittest.mock import patch
from urllib.request import Request, urlopen

import checks
import struggle
import tandem_core as tandem
import tandem_sync

M = 60_000


def at(minute, kind, project="a", source="vscode", session=None, tool="npm test", target="t", broad=True):
    if kind.startswith("check_"):
        session = struggle.check_session("test", tool, target, broad)
    return tandem.Event(source, kind, project, session or "s", minute * M)


class ClassifyTests(unittest.TestCase):
    def outcome(self, command, code):
        found = checks.observed(command, code)
        return found and (found["tool"], found["result"], found["broad"])

    def test_known_checks_and_their_results(self):
        for command, code, expected in [
                ("pytest", 0, ("pytest", "pass", True)),
                ("pytest -q tests/test_a.py", 1, ("pytest", "fail", False)),
                ("cd web && npm run test:unit", 1, ("npm test", "fail", False)),
                ("CI=1 npx vitest run", 1, ("vitest", "fail", True)),
                ("go test ./...", 1, ("go test", "fail", True)),
                ("python3 -m unittest", 1, ("unittest", "fail", True)),
                ("./gradlew test", 1, ("gradle test", "fail", True)),
                ("tsc --noEmit > out.txt", 2, ("tsc", "fail", True)),
                ("make", 2, ("make", "fail", True))]:
            with self.subTest(command=command):
                self.assertEqual(self.outcome(command, code), expected)

    def test_an_exit_status_that_proves_nothing_is_only_a_run(self):
        for command, code in [("npm test 2>&1 | tail -20", 0), ("pytest; echo done", 0), ("pytest || true", 0),
                              ("npm test &", 0), ("npm run lint && npm test", 1), ("uv run pytest", 127),
                              ("pytest", 5), ("cargo test", 130)]:
            with self.subTest(command=command):
                self.assertEqual(self.outcome(command, code)[1], "ran")
        self.assertEqual(self.outcome("npm run lint && npm test", 0)[1], "pass")
        self.assertEqual(self.outcome("set -o pipefail; npm test 2>&1 | tail -20", 1)[1], "fail")

    def test_commands_that_only_mention_a_check_are_ignored(self):
        for command in ("git commit -m 'run pytest'", "echo pytest", "grep -r 'npm test' .", "npm install jest",
                        "cat <<EOF\npytest\nEOF", "ls", "echo $(pytest)", None):
            with self.subTest(command=command):
                self.assertIsNone(checks.observed(command, 0))

    def test_nothing_from_the_command_leaves_except_the_tool_name(self):
        found = checks.observed("API_KEY=hunter2 pytest tests/secret_plan.py", 1)
        self.assertNotIn("secret_plan", json.dumps(found))
        self.assertNotIn("hunter2", json.dumps(found))
        self.assertIn(found["tool"], checks.LABELS)


class LoopTests(unittest.TestCase):
    def loops(self, events, until=600):
        return struggle.problem_loops(events, until * M)

    def test_fail_change_rerun_pass_is_one_solved_loop_with_your_attempts(self):
        [loop] = self.loops([
            at(0, "check_fail"),
            at(2, "edit"), at(3, "check_fail"),
            at(4, "human_turn", source="claude"), at(4, "agent_start", source="claude"),
            at(7, "agent_stop", source="claude"), at(8, "check_pass")])
        self.assertEqual((loop["outcome"], loop["start_ms"], loop["end_ms"]), ("solved", 0, 8 * M))
        self.assertEqual([(run["result"], run["by"], run["edits"], run["prompts"], run["agent"]) for run in loop["runs"]],
                         [("fail", "you", 0, 0, False), ("fail", "you", 1, 0, False), ("pass", "you", 0, 1, True)])
        timeline = [(0, 5 * M, "a", "tracked_uncertain", ()), (5 * M, 7 * M, None, "agent_only_observed", ("a",)),
                    (7 * M, 20 * M, "a", "human_supported", ())]
        self.assertEqual(struggle.measure([loop], timeline), {"a": 6 * M})
        self.assertEqual((loop["attempts"], loop["your_attempts"], loop["your_ms"], loop["agent_alone_ms"]),
                         (2, 2, 6 * M, 2 * M))

    def test_an_agent_looping_alone_is_not_your_struggle(self):
        run = lambda minute, kind: at(minute, kind, source="claude")
        [loop] = self.loops([run(0, "human_turn"), run(0, "agent_start"), run(1, "check_fail"),
                             run(2, "check_fail"), run(3, "check_pass"), run(4, "agent_stop")])
        self.assertEqual(loop["outcome"], "solved")
        timeline = [(0, 4 * M, None, "agent_only_observed", ("a",))]
        self.assertEqual(struggle.measure([loop], timeline), {})
        self.assertEqual((loop["attempts"], loop["your_attempts"], loop["agent_alone_ms"]), (2, 0, 2 * M))

    def test_checking_what_the_agent_did_yourself_is_your_attempt(self):
        agent = lambda minute, kind: at(minute, kind, source="claude")
        [loop] = self.loops([at(0, "check_fail"), agent(1, "agent_start"), agent(2, "agent_stop"), at(3, "check_pass")])
        self.assertEqual((loop["runs"][1]["agent"], loop["runs"][1]["by"]), (True, "you"))
        struggle.measure([loop], [])
        self.assertEqual(loop["your_attempts"], 1)

    def test_a_rerun_with_nothing_changed_is_not_an_attempt(self):
        [loop] = self.loops([at(0, "check_fail"), at(1, "check_fail"), at(2, "check_fail")])
        struggle.measure([loop], [])
        self.assertEqual((loop["attempts"], loop["your_attempts"], loop["outcome"]), (0, 0, "open"))

    def test_an_editor_command_during_an_agent_turn_has_no_clear_author(self):
        [loop] = self.loops([at(0, "check_fail"), at(1, "agent_start", source="claude"), at(2, "check_fail"),
                             at(3, "agent_stop", source="claude"), at(4, "check_fail", source="vscode-unclear")])
        self.assertEqual([run["by"] for run in loop["runs"]], ["you", "unclear", "unclear"])

    def test_a_targeted_pass_clears_only_its_target(self):
        events = [at(0, "check_fail", broad=True, target="all"), at(1, "edit"),
                  at(2, "check_fail", broad=False, target="one"), at(3, "edit"),
                  at(4, "check_pass", broad=False, target="one")]
        [loop] = self.loops(events)
        self.assertEqual(loop["outcome"], "open")
        [loop] = self.loops([*events, at(5, "edit"), at(6, "check_pass", broad=True, target="all")])
        self.assertEqual(loop["outcome"], "solved")

    def test_a_long_break_ends_a_loop_and_other_tools_and_projects_stay_apart(self):
        loops = self.loops([at(0, "check_fail"), at(1, "edit"), at(2, "check_fail"),
                            at(3, "check_fail", tool="tsc"), at(4, "edit", project="b"), at(5, "check_pass", tool="tsc"),
                            at(40, "check_pass"), at(50, "check_fail"), at(51, "edit"), at(52, "check_pass")])
        self.assertEqual([(loop["tool"], loop["outcome"], len(loop["runs"])) for loop in loops],
                         [("npm test", "open", 2), ("tsc", "solved", 2), ("npm test", "solved", 2)])
        self.assertEqual(loops[1]["runs"][1]["edits"], 0)

    def test_a_single_failure_shows_only_while_it_may_still_be_worked_on(self):
        self.assertEqual(self.loops([at(0, "check_fail")], until=100), [])
        [loop] = self.loops([at(0, "check_fail")], until=10)
        self.assertTrue(loop["active"])
        self.assertEqual(self.loops([at(0, "check_pass"), at(1, "check_pass")]), [])

    def test_overlapping_loops_never_count_a_second_twice(self):
        loops = self.loops([at(0, "check_fail"), at(1, "check_fail", tool="tsc"), at(2, "edit"),
                            at(6, "check_pass"), at(8, "check_pass", tool="tsc")])
        self.assertEqual(struggle.measure(loops, [(0, 10 * M, "a", "human_supported", ())]), {"a": 8 * M})


class SendTests(unittest.TestCase):
    CLAIM = {"id": "5f0c1d2e-1111-4222-8333-944455556666", "project": "0" * 8 + "-1111-4222-8333-" + "1" * 12,
             "start_s": 600, "end_s": 1800}
    CONFIG = ("https://tandem.example", "k" * 43, json.dumps({"a": CLAIM["project"]}), 0)

    def loop(self, outcome, *runs, project="a"):
        return {"project": project, "tool": "npm test", "outcome": outcome, "runs": [
            {"at_ms": second * 1000, "result": result, "by": "you", "edits": 20_000, "prompts": 0, "agent": False}
            for second, result in runs]}

    def test_only_this_projects_loops_inside_the_claim_are_sent(self):
        loops = [
            self.loop("solved", (500, "fail"), (700, "pass"), (800, "fail"), (900, "pass")),  # starts before the claim
            self.loop("solved", (1000, "fail"), (2000, "pass")),                              # ends after it
            self.loop("solved", (1100, "fail"), (1200, "pass"), project="other"),
            self.loop("open", (1300, "fail")),
            self.loop("solved", *[(1400 + i, "fail") for i in range(60)], (1500, "pass"))]
        packet = tandem_sync.loops_packet(self.CONFIG, self.CLAIM, loops)
        self.assertEqual([(row["outcome"], [run["at_s"] for run in row["runs"]][:2]) for row in packet["loops"]],
                         [("solved", [800, 900]), ("solved", [1400, 1422])])
        long = packet["loops"][1]["runs"]
        self.assertEqual((len(long), long[-1]["at_s"], long[0]["edits"]), (tandem_sync.MAX_LOOP_RUNS, 1500, 10_000))
        self.assertNotIn("project", packet["loops"][0])
        self.assertIsNone(tandem_sync.loops_packet(self.CONFIG, self.CLAIM, []))

    def test_only_a_previewed_claims_packets_are_sent(self):
        claim = self.CLAIM["id"]
        with patch.object(tandem_sync, "server_request") as request:
            self.assertEqual(tandem_sync.send_packets(self.CONFIG, claim, [{"submission": claim}]),
                             {"sent": 1, "url": "https://tandem.example/submissions/" + claim})
            self.assertEqual(request.call_args.args[1], f"/v1/claims/{claim}/evidence")
            for claimed, packets in [("../x", [{"submission": "../x"}]), (claim, []), (claim, [{"submission": "x"}]),
                                     (claim, ["text"]), (claim, [{"submission": claim}] * 4)]:
                with self.assertRaises(tandem_sync.SyncError):
                    tandem_sync.send_packets(self.CONFIG, claimed, packets)
            self.assertEqual(request.call_count, 1)


class CaptureTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name).resolve()
        self.repo = self.root / "repo"
        (self.repo / ".git").mkdir(parents=True)
        self.state = self.root / "state"
        tandem.initialize(self.state, [("Repo", self.repo)])

    def stored(self, payload, source="claude"):
        slim = tandem.slim_payload(payload, source)
        with closing(tandem.connect(self.state)) as db:
            token, projects = tandem.settings(db)
        return slim, tandem.harness_event(slim, source, projects, token, 5000)

    def test_claude_tool_hooks_become_check_results_without_the_command(self):
        base = {"session_id": "abc", "cwd": str(self.repo), "tool_name": "Bash",
                "tool_input": {"command": "pytest tests/private_name.py"}}
        slim, [passed] = self.stored({**base, "hook_event_name": "PostToolUse",
                                      "tool_response": {"stdout": "secret output", "interrupted": False}})
        self.assertEqual((passed.kind, passed.source, passed.session.split("|")[:2]),
                         ("check_pass", "claude", ["test", "pytest"]))
        for text in ("private_name", "secret output"):
            self.assertNotIn(text, json.dumps(slim) + passed.session)
        _, [failed] = self.stored({**base, "hook_event_name": "PostToolUseFailure",
                                   "error": "Exit code 1\nassert False", "is_interrupt": False, "agent_id": "child"})
        self.assertEqual(failed.kind, "check_fail")
        self.assertEqual(failed.session, passed.session)
        for ignored in ({"hook_event_name": "PostToolUseFailure", "is_interrupt": True, "error": "Exit code 130"},
                        {"hook_event_name": "PostToolUse", "tool_response": {"interrupted": True}},
                        {"hook_event_name": "PostToolUse", "tool_name": "Read"},
                        {"hook_event_name": "PostToolUse",
                         "tool_input": {"command": "pytest", "run_in_background": True}}):
            with self.subTest(ignored=ignored):
                self.assertEqual(self.stored({**base, **ignored})[1], [])

    def test_a_payload_cannot_supply_its_own_check(self):
        forged = {"tool": "rm -rf", "category": "test", "id": "0" * 16, "broad": True, "result": "pass"}
        base = {"session_id": "abc", "cwd": str(self.repo), "hook_event_name": "PostToolUse", "tool_name": "Bash",
                "tool_input": {"command": "ls"}, "check": forged}
        self.assertEqual(self.stored(base)[1], [])
        with closing(tandem.connect(self.state)) as db:
            token, [(project, _, _)] = tandem.settings(db)
        self.assertIsNone(tandem.check_event("claude", forged, project, token, 5000))

    def test_editor_commands_tasks_and_hand_edits_reach_the_week(self):
        server = tandem.Recorder(self.state, 0)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        self.addCleanup(thread.join, 5)
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        key = server.editor_code.split(":")[1]
        headers = {"Authorization": f"Bearer {key}", "Content-Type": "application/json"}

        def post(route, body):
            request = Request(f"http://127.0.0.1:{server.server_port}{route}", json.dumps(body).encode(), headers)
            with urlopen(request, timeout=5) as response:
                return response.status

        folder = str(self.repo)
        edited = {"file": str(self.repo / "a.py")}
        with patch.object(server, "input_idle_ms", return_value=500):
            for route, body in [(tandem.CHECK_ACTIVITY, {"folder": folder, "command": "npm test", "exit": 1}),
                                (tandem.HAND_EDIT, edited),
                                (tandem.CHECK_ACTIVITY, {"folder": folder, "command": "git status", "exit": 0}),
                                (tandem.CHECK_ACTIVITY, {"folder": folder, "command": "npm test", "exit": 0}),
                                (tandem.TASK_OUTCOME, {"folder": folder, "group": "build", "success": False})]:
                self.assertEqual(post(route, body), 201)
        with closing(tandem.connect(self.state)) as db:
            kinds = [row for row in db.execute("SELECT source,kind,session FROM events ORDER BY rowid")]
            received = tandem.now_ms()
            day = received // tandem.DAY_MS
            week = tandem.week_summary(db, tuple((day + step) * tandem.DAY_MS for step in range(-6, 2)), received)
        self.assertEqual([(source, kind) for source, kind, _ in kinds],
                         [("vscode", "check_fail"), ("vscode", "edit"), ("vscode", "check_pass"),
                          ("vscode", "check_fail")])
        self.assertEqual([(loop["tool"], loop["outcome"]) for loop in week["loops"]],
                         [("npm test", "solved"), ("build task", "open")])
        self.assertEqual(week["loops"][0]["your_attempts"], 1)


if __name__ == "__main__":
    unittest.main()
