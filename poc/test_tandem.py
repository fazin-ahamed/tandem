# SPDX-License-Identifier: AGPL-3.0-only
import base64
from contextlib import closing
from http.server import BaseHTTPRequestHandler, HTTPServer
from io import BytesIO
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import threading
import unittest
from unittest.mock import patch
from urllib.error import HTTPError
from urllib.request import Request, urlopen

import tandem_core as tandem
import tandem_sync
import presence


def observation(kind, seconds, project="a", session="", source="fixture"):
    return tandem.Event(source, kind, project, session, seconds * 1000)


class ReconciliationTests(unittest.TestCase):
    def test_five_minute_editor_session(self):
        events = [observation("editor", second) for second in range(0, 301, 30)]
        totals, timeline = tandem.summarize(reversed(events), 360_000)
        self.assertEqual(totals["a"]["tracked_ms"], 300_000)
        self.assertEqual(totals["a"]["human_supported_ms"], 0)
        self.assertEqual(len(timeline), 1)

    def test_long_gap_and_prompt_alone_create_no_time(self):
        events = [observation("editor", 0), observation("human_turn", 120),
                  observation("editor", 151)]
        totals, timeline = tandem.summarize(events, 200_000)
        self.assertEqual(dict(totals), {})
        self.assertEqual(timeline, [])

    def test_unattended_agent_and_parallel_human_activity(self):
        events = [observation("agent_start", 0, session="run"),
                  observation("agent_stop", 300, session="run")]
        events.extend(observation("editor", second) for second in range(0, 301, 30))
        totals, timeline = tandem.summarize(events, 300_000)
        self.assertEqual(totals["a"]["tracked_ms"], 0)
        self.assertEqual(totals["a"]["agent_observed_ms"], 300_000)
        self.assertEqual(timeline[0]["state"], "agent_overlap_unconfirmed")

        events.extend([observation("interaction", 100), observation("interaction", 130)])
        totals, timeline = tandem.summarize(events, 300_000)
        self.assertEqual(totals["a"]["tracked_ms"], 30_000)
        self.assertEqual(totals["a"]["human_supported_ms"], 30_000)
        supported, = [row for row in timeline if row["state"] == "human_supported"]
        self.assertEqual(supported["agent_projects"], ["a"])

    def test_project_switches_and_parallel_agents(self):
        events = [
            observation("editor", 0, "a"),
            observation("editor", 30, "a"),
            observation("editor", 31, "b"),
            observation("editor", 70, "b"),
            observation("interaction", 5, "b"),
            observation("interaction", 20, "b"),
            observation("agent_start", 0, "c", "one"),
            observation("agent_start", 1, "c", "two"),
            observation("agent_start", 0, "d", "three"),
            observation("agent_stop", 65, "c", "one"),
            observation("agent_stop", 70, "c", "two"),
            observation("agent_stop", 70, "d", "three"),
        ]
        totals, timeline = tandem.summarize(events, 70_000)
        self.assertEqual(totals["a"]["tracked_ms"], 0)
        self.assertEqual(totals["b"]["tracked_ms"], 54_000)
        self.assertEqual(totals["c"]["agent_observed_ms"], 70_000)
        self.assertEqual(totals["d"]["agent_observed_ms"], 70_000)
        self.assertTrue(all(left["end_ms"] <= right["start_ms"]
                            for left, right in zip(timeline, timeline[1:])))

    def test_agent_session_ids_are_scoped_to_projects(self):
        events = [observation("agent_start", 0, "a", "shared"),
                  observation("agent_start", 10, "b", "shared"),
                  observation("agent_stop", 20, "b", "shared"),
                  observation("agent_stop", 30, "a", "shared")]
        totals, timeline = tandem.summarize(reversed(events), 35_000)
        self.assertEqual(totals["a"]["agent_observed_ms"], 30_000)
        self.assertEqual(totals["b"]["agent_observed_ms"], 10_000)
        self.assertEqual(timeline[1]["agent_projects"], ["a", "b"])

        totals, timeline = tandem.summarize([events[0], events[2]], 35_000)
        self.assertEqual(totals["a"]["agent_observed_ms"], 0)
        self.assertEqual(timeline[0]["open_agent_projects"], ["a"])

    def test_missing_stop_has_bounded_uncertainty(self):
        events = [observation("agent_start", 0, session="run"),
                  observation("editor", 15), observation("editor", 45),
                  observation("editor", 200), observation("editor", 230)]
        totals, timeline = tandem.summarize(events, 250_000)
        self.assertEqual(totals["a"]["agent_observed_ms"], 0)
        self.assertEqual(totals["a"]["tracked_ms"], 30_000)
        self.assertEqual(timeline[0]["end_ms"], 150_000)

    def test_new_prompt_cannot_close_an_interrupted_agent_turn(self):
        events = [observation("editor", second) for second in (0, 30, 210, 240, 270, 300, 330)]
        events += [observation("agent_start", 30, session="same"),
                   observation("agent_start", 300, session="same"),
                   observation("agent_stop", 330, session="same")]
        totals, timeline = tandem.summarize(events, 330_000)
        self.assertEqual(totals["a"]["tracked_ms"], 120_000)
        self.assertEqual(totals["a"]["agent_observed_ms"], 30_000)
        self.assertEqual([(r["start_ms"], r["end_ms"]) for r in timeline if r["agent_projects"]],
                         [(300_000, 330_000)])

    def test_continuous_editor_spans_keep_agent_evidence_boundaries(self):
        events = [observation("editor", second) for second in range(0, 101, 10)]
        events += [observation("interaction", second) for second in range(20, 41, 5)]
        events += [observation("agent_start", 30, session="run"),
                   observation("agent_stop", 70, session="run")]
        totals, timeline = tandem.summarize(reversed(events), 100_000)
        self.assertEqual(totals["a"], {"tracked_ms": 70_000, "human_supported_ms": 20_000, "agent_observed_ms": 40_000})
        self.assertEqual([(row["start_ms"], row["end_ms"], row["state"], row["agent_projects"]) for row in timeline], [
            (0, 20_000, "tracked_uncertain", []),
            (20_000, 30_000, "human_supported", []),
            (30_000, 40_000, "human_supported", ["a"]),
            (40_000, 70_000, "agent_overlap_unconfirmed", ["a"]),
            (70_000, 100_000, "tracked_uncertain", []),
        ])

    def test_equal_timestamp_switch_breaks_inference(self):
        events = [observation("editor", 0), observation("editor", 30),
                  observation("editor", 30, "b"), observation("editor", 60)]
        self.assertEqual(tandem.summarize(events, 60_000)[1], [])

    def test_direct_project_switch_breaks_weaker_bridge_without_creating_time(self):
        for kind, boundary in [("editor", "interaction"), ("editor", "human_turn"), ("interaction", "human_turn")]:
            for stamp in [0, 15, 30]:
                with self.subTest(kind=kind, boundary=boundary, stamp=stamp):
                    events = [observation(kind, 0), observation(kind, 30), observation(boundary, stamp, "b")]
                    self.assertEqual(tandem.summarize(reversed(events), 30_000)[1], [])

    def test_weak_cross_project_heartbeat_does_not_break_direct_interactions(self):
        events = [observation("interaction", 0), observation("editor", 10, "b"),
                  observation("human_turn", 15), observation("interaction", 30)]
        totals, _ = tandem.summarize(events, 30_000)
        self.assertEqual(totals["a"]["human_supported_ms"], 30_000)

    def test_direct_bridges_stay_within_one_editor_focus_period(self):
        events = [observation("interaction", second, session=focus)
                  for second, focus in [(0, "first"), (5, "first"), (20, "second"), (25, "second")]]
        totals, timeline = tandem.summarize(reversed(events), 25_000)
        self.assertEqual(totals["a"]["human_supported_ms"], 10_000)
        self.assertEqual([(row["start_ms"], row["end_ms"]) for row in timeline], [(0, 5_000), (20_000, 25_000)])
        events.append(observation("interaction", 20, session="different window"))
        self.assertEqual(tandem.summarize(events, 25_000)[0]["a"]["human_supported_ms"], 5_000)

    def test_presence_supports_long_editor_gaps_without_creating_time(self):
        events = [observation("editor", second) for second in (0, 180, 300)]
        events += [observation("presence", second, session="focused") for second in range(0, 301, 30)]
        totals, timeline = tandem.summarize(reversed(events), 300_000)
        self.assertEqual(totals["a"], {"tracked_ms": 300_000, "human_supported_ms": 300_000})
        self.assertEqual([(row["start_ms"], row["end_ms"], row["state"]) for row in timeline],
                         [(0, 300_000, "human_supported")])
        self.assertEqual(tandem.summarize(events[3:], 300_000), ({}, []))

    def test_presence_does_not_bridge_idle_or_focus_gaps(self):
        events = [observation("editor", second) for second in (0, 180, 300)]
        events += [observation("presence", second, session="first") for second in range(0, 151, 30)]
        events += [observation("presence", second, session="second") for second in range(180, 301, 30)]
        totals, timeline = tandem.summarize(reversed(events), 300_000)
        self.assertEqual(totals["a"], {"tracked_ms": 270_000, "human_supported_ms": 270_000})
        self.assertEqual([(row["start_ms"], row["end_ms"], row["state"]) for row in timeline],
                         [(0, 150_000, "human_supported"), (180_000, 300_000, "human_supported")])

    def test_viewport_time_is_inferred_bounded_and_excluded_during_agent_run(self):
        events = [observation("viewport", second, session=focus) for second, focus in
                  ((0, "first"), (20, "first"), (30, "second"), (51, "second"))]
        totals, timeline = tandem.summarize(events, 60_000)
        self.assertEqual(totals["a"], {"tracked_ms": 20_000})
        self.assertEqual([(r["start_ms"], r["end_ms"], r["state"]) for r in timeline],
                         [(0, 20_000, "tracked_uncertain")])
        for changes in ([observation("human_turn", 10, "b")],
                        [observation("agent_start", 0), observation("agent_stop", 20)]):
            self.assertEqual(tandem.summarize(events + changes, 60_000)[0]["a"]["tracked_ms"], 0)
        self.assertEqual(tandem.summarize(events, 60_000, pauses=(10_000,))[0]["a"]["tracked_ms"], 0)

    def test_presence_supports_human_work_during_agent_observation(self):
        events = [observation("editor", second) for second in (0, 180, 300)]
        events += [observation("presence", second, session="focused") for second in range(0, 301, 30)]
        events += [observation("agent_start", 0, session="run"), observation("agent_stop", 300, session="run")]
        totals, timeline = tandem.summarize(reversed(events), 300_000)
        self.assertEqual(totals["a"], {"tracked_ms": 300_000, "human_supported_ms": 300_000,
                                      "agent_observed_ms": 300_000})
        self.assertEqual([(row["state"], row["agent_projects"]) for row in timeline],
                         [("human_supported", ["a"])])

    def test_presence_bridges_respect_pause_move_and_sleep_boundaries(self):
        events = [observation("editor", second) for second in (0, 180, 300)]
        events += [observation("presence", second, session="focused") for second in range(0, 301, 30)]
        for boundary, pauses, moves in [("pause", (150_000,), None), ("sleep", (150_000,), None),
                                        ("move", (), {"a": (150_000,)})]:
            with self.subTest(boundary=boundary):
                totals, _ = tandem.summarize(events, 300_000, pauses, moves)
                self.assertEqual(totals["a"], {"tracked_ms": 120_000, "human_supported_ms": 120_000})


class PlatformPresenceTests(unittest.TestCase):
    def test_gnome_input_timeout_is_unavailable(self):
        source = presence.LinuxInput.__new__(presence.LinuxInput)
        source.backend = "gnome"
        with patch.object(presence.subprocess, "run",
                          side_effect=subprocess.TimeoutExpired(["gdbus"], 0.5)):
            with self.assertRaises(OSError):
                source.idle_ms()


class RecorderTests(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.root = Path(self.directory.name)
        self.project = self.root / "repo"
        self.project.mkdir()
        self.filename = self.project / "private-file-marker.py"
        self.filename.write_text("value = 1\n", encoding="utf-8")
        self.state = self.root / "state"
        tandem.initialize(self.state, [("Fixture project", self.project)])
        with closing(tandem.connect(self.state)) as db:
            self.token, _ = tandem.settings(db)
        self.server = tandem.Recorder(self.state, 0)
        # Fixtures use fixed past dates. The background cleanup deletes them if it runs during a slow test.
        self.server.next_purge = float("inf")
        self.url = f"http://127.0.0.1:{self.server.server_port}"
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.addCleanup(self.server.server_close)
        self.addCleanup(self.server.shutdown)

    def post(self, path, payload, authorized=True):
        headers = {"Content-Type": "application/json"}
        if authorized:
            headers["Authorization"] = "Basic " + base64.b64encode(self.token.encode()).decode()
        request = Request(self.url + path, data=json.dumps(payload).encode(), headers=headers)
        try:
            with urlopen(request, timeout=5) as response:
                return response.status, json.load(response)
        except HTTPError as error:
            with error:
                return error.code, json.load(error)

    def rows(self):
        with closing(tandem.connect(self.state)) as db:
            return db.execute("SELECT source, kind, project, session, observed_ms, received_ms FROM events"
                              " ORDER BY observed_ms, kind").fetchall()

    def test_optional_editor_signals_preserve_privacy_through_reporting_and_sync(self):
        now_s = tandem.now_ms() // 1000
        day = now_s // 86400 * tandem.DAY_MS
        start = day + 10_000
        received = start + 30_000
        focus = "d" * 32
        token = self.server.editor_code.split(":", 1)[1]

        def send(route, payload, offset, *, authorization="Bearer " + token, marker=focus):
            headers = {"Authorization": authorization, "Content-Type": "application/json"}
            if marker:
                headers["X-Tandem-Focus"] = marker
            request = Request(self.url + route, json.dumps(payload).encode(), headers)
            with (patch.object(tandem, "now_ms", return_value=start + offset),
                  patch.object(tandem, "awake_ms", return_value=offset)):
                try:
                    with urlopen(request, timeout=5) as response:
                        return response.status
                except HTTPError as error:
                    with error:
                        return error.code

        viewport = {"file": str(self.filename)}
        task = {"folder": str(self.project), "group": "test", "success": False}
        auth = "Basic " + base64.b64encode(self.token.encode()).decode()
        self.assertEqual(send(tandem.TASK_OUTCOME, task, 0, authorization=auth), 401)
        self.assertEqual(send(tandem.TASK_OUTCOME, {**task, "command": "private-command"}, 0), 400)
        self.assertEqual(send(tandem.TASK_OUTCOME, {**task, "success": 1}, 0), 400)
        self.assertEqual(send(tandem.VIEWPORT_ACTIVITY, viewport, 0, marker=None), 400)
        self.assertEqual(send(tandem.VIEWPORT_ACTIVITY, {**viewport, "line": 5}, 0), 400)
        for offset, idle in ((0, 0), (5_000, None), (9_000, 2_001), (12_000, 2_000)):
            with patch.object(self.server, "input_idle_ms", return_value=idle):
                self.assertEqual(send(tandem.VIEWPORT_ACTIVITY, viewport, offset), 201)
        self.assertEqual([row[1] for row in self.rows()], ["viewport", "viewport"])
        self.assertEqual(send(tandem.TASK_OUTCOME, {**task, "folder": str(self.root)}, 14_000), 201)
        self.assertEqual(send(tandem.TASK_OUTCOME, task, 14_000), 201)
        self.assertEqual(send(tandem.TASK_OUTCOME, task, 15_000), 201)
        self.assertEqual(send(tandem.TASK_OUTCOME, {**task, "group": "build", "success": True}, 16_000), 201)
        bounds = tuple(day + offset * tandem.DAY_MS for offset in range(8))
        with closing(tandem.connect(self.state)) as db:
            _, [(project, _, _)] = tandem.settings(db)
            with patch.object(tandem, "now_ms", return_value=start + 20_000):
                tandem.set_capture_paused(db, True)
            self.assertEqual(send(tandem.TASK_OUTCOME, task, 21_000), 201)
            self.assertEqual(tandem.local_task_totals(db, received), {project: {"build_ok": 1, "test_error": 2}})
            row, = tandem.week_summary(db, bounds, received)["projects"]
            self.assertEqual((sum(row["tracked_ms"]), sum(row["human_supported_ms"])), (12_000, 0))
            remote = "1a2b3c4d-bcde-fedc-0123-987654321abc"
            tandem_sync.configure(db, "http://127.0.0.1:8080", "a" * 43, {project: remote})
            request = {"version": 1, "project": remote, "submission": remote,
                       "windows": [{"position": 1, "start_s": start // 1000, "end_s": received // 1000}]}
            counts, = tandem_sync.evidence_packet(db, request, received)["samples"]
            self.assertEqual(counts, {"position": 1, "editor": 0, "interaction": 0, "agent_start": 0, "agent_stop": 0})
            _, pending = tandem_sync.queue(db, tandem.read_report, received)
            self.assertEqual(json.loads(pending[0][2]), [{
                "start_s": start // 1000, "end_s": start // 1000 + 12, "project": remote, "human_supported": False,
            }])
            db.execute("PRAGMA wal_checkpoint(TRUNCATE)")
            data = (self.state / "tandem.sqlite3").read_bytes()
            self.assertNotIn(b"private-file-marker", data)
            self.assertNotIn(b"private-command", data)
        dashboard = self.server.dashboard_week(bounds, received)
        self.assertEqual(dashboard["local_task_counts_30_utc_days"][project], {"build_ok": 1, "test_error": 2})
        with closing(tandem.connect(self.state)) as db, db:
            tandem.purge(db, received + tandem.RETENTION_MS)
            self.assertEqual(db.execute("SELECT count(*) FROM task_counts").fetchone(), (0,))

    def test_sleep_gap_breaks_bridges_after_reopening_journal(self):
        base = tandem.now_ms() // tandem.DAY_MS * tandem.DAY_MS + 10_000
        bounds = tuple(base - 10_000 + day * tandem.DAY_MS for day in range(8))
        with closing(tandem.connect(self.state)) as db:
            _, [(project, _, _)] = tandem.settings(db)
            def observe(offset, awake):
                stamp = base + offset
                event = tandem.Event("wakatime", "editor", project, "", stamp)
                tandem.append_events(db, [event], stamp, awake)

            observe(0, 30_000)
            observe(10_000, 40_000)
        with closing(tandem.connect(self.state)) as db:
            observe(75_000, 45_000)
            observe(81_000, 51_000)
            self.assertEqual(tandem.read_report(db, base + 85_000)["projects"][0]["tracked_ms"], 16_000)
            self.assertEqual(sum(tandem.week_summary(db, bounds, base + 85_000)["projects"][0]["tracked_ms"]), 16_000)
            self.assertFalse(tandem.capture_paused(db))

    def test_presence_sleep_gap_breaks_support_and_matches_week(self):
        base = tandem.now_ms() // tandem.DAY_MS * tandem.DAY_MS + 10_000
        bounds = tuple(base - 10_000 + day * tandem.DAY_MS for day in range(8))
        with closing(tandem.connect(self.state)) as db:
            _, [(project, _, _)] = tandem.settings(db)

            def observe(offset, awake_offset):
                stamp = base + offset
                events = [tandem.Event("wakatime", "editor", project, "", stamp),
                          tandem.Event("vscode", "presence", project, "window", stamp)]
                tandem.append_events(db, events, stamp, 1_000_000 + awake_offset)

            observe(0, 0)
            observe(30_000, 30_000)
        with closing(tandem.connect(self.state)) as db:
            for offset in range(60_000, 300_001, 30_000):
                observe(offset, 40_000 if offset == 60_000 else offset)
            report = tandem.read_report(db, base + 300_000)
            self.assertEqual(report["projects"][0]["tracked_ms"], 270_000)
            self.assertEqual(report["projects"][0]["human_supported_ms"], 270_000)
            weekly = tandem.week_summary(db, bounds, base + 300_000)["projects"][0]
            self.assertEqual(sum(weekly["tracked_ms"]), 270_000)
            self.assertEqual(sum(weekly["human_supported_ms"]), 270_000)

    def run_hook(self, source, name):
        result = subprocess.run(
            [sys.executable, str(Path(tandem.__file__)), "--state", str(self.state), "hook", source],
            input=json.dumps({"cwd": str(self.project), "session_id": "session-marker",
                              "hook_event_name": name, "prompt": "prompt-secret-marker",
                              "transcript_path": "/transcript-secret-marker"}).encode(),
            capture_output=True, timeout=5,
        )
        self.assertEqual((result.returncode, result.stdout, result.stderr), (0, b"", b""))

    def test_hook_lost_response_falls_back_without_duplicates(self):
        from http.client import BadStatusLine, HTTPConnection

        class LostResponse:
            def __init__(self, *args, **kwargs):
                self.connection = HTTPConnection(*args, **kwargs)

            def request(self, *args, **kwargs):
                return self.connection.request(*args, **kwargs)

            def getresponse(self):
                response = self.connection.getresponse()
                response.read()
                raise BadStatusLine("lost response")

            def close(self):
                self.connection.close()

        (self.state / "dashboard.url").write_text(
            f"{self.url}/#key={self.server.dashboard_key}", encoding="ascii")
        payload = json.dumps({"cwd": str(self.project), "session_id": "lost-response-session",
                              "hook_event_name": "UserPromptSubmit"}).encode()
        with patch("http.client.HTTPConnection", LostResponse), patch.object(sys, "stdin") as stdin:
            stdin.buffer = BytesIO(payload)
            tandem.ingest_hook(self.state, "claude")
        rows = self.rows()
        self.assertEqual([(row[0], row[1]) for row in rows],
                         [("claude", "agent_start"), ("claude", "human_turn")])
        self.assertTrue(all(row[4] == row[5] for row in rows))
        self.assertEqual(len({row[3] for row in rows}), 1)

    def test_dual_wire_shapes_retry_and_privacy(self):
        # A CI machine gets no keyboard input, so its real idle time would drop the prompt.
        self.server.input_idle_ms = lambda: 0
        endpoint = tandem.HEARTBEATS
        event = {"time": tandem.now_ms() / 1000, "type": "file", "entity": str(self.filename)}
        self.assertEqual(self.post(tandem.HOOK_ACTIVITY + "claude", {
            "cwd": str(self.project), "session_id": "live-session", "hook_event_name": "UserPromptSubmit",
        })[0], 201)
        self.assertEqual(self.post(tandem.HOOK_ACTIVITY + "unknown", {})[0], 404)
        self.assertEqual([(row[0], row[1]) for row in self.rows()],
                         [("claude", "agent_start"), ("claude", "human_turn")])
        seconds = (tandem.now_ms() - 20_000) / 1000
        first = {"time": seconds, "type": "file", "entity": str(self.filename),
                 "branch": "branch-secret-marker", "project": "project-name-marker"}
        outside = {**first, "entity": str(self.root / "outside-secret-marker")}
        secret = {**first, "entity": str(self.project / ".env.test")}
        future = {**first, "time": seconds + 300}
        endpoint = tandem.HEARTBEATS
        self.assertEqual(self.post(endpoint, first, authorized=False)[0], 401)
        self.assertEqual(self.post(endpoint, first)[0], 201)
        code, result = self.post(endpoint + ".bulk", [first, outside, secret, future, "invalid"])
        self.assertEqual(code, 202)
        self.assertEqual([item[1] for item in result["responses"]], [201, 201, 201, 400, 400])
        self.assertEqual(len(self.rows()), 3)
        self.assertEqual(self.post(tandem.EDITOR_ACTIVITY, {"file": str(self.filename)})[0], 201)
        self.assertEqual(self.post(tandem.EDITOR_ACTIVITY, {"file": str(self.filename), "extra": 1})[0], 400)
        self.run_hook("claude", "UserPromptSubmit")
        self.run_hook("claude", "Stop")
        self.run_hook("codex", "UserPromptSubmit")
        self.run_hook("codex", "Stop")
        rows = self.rows()
        self.assertEqual(len(rows), 10)
        sessions = {row[3] for row in rows if row[3]}
        self.assertEqual(len(sessions), 3)
        self.assertTrue(all(row[4] <= row[5] for row in rows))
        with closing(tandem.connect(self.state)) as db:
            db.execute("PRAGMA wal_checkpoint(TRUNCATE)")
        data = b"".join(path.read_bytes() for path in self.state.iterdir())
        for value in (b"private-file-marker", b"branch-secret-marker", b"project-name-marker",
                      b"prompt-secret-marker", b"transcript-secret-marker", b"session-marker",
                      b"live-session"):
            self.assertNotIn(value, data)

    def test_presence_input_sampling_and_privacy(self):
        class Input:
            sample = 0
            closed = False

            def read(self):
                if isinstance(self.sample, Exception):
                    raise self.sample
                return self.sample

            def close(self):
                self.closed = True

        source = Input()
        self.server.presence = source
        editor_token = self.server.editor_code.split(":", 1)[1]
        base = tandem.now_ms() - 10_000
        focus = "0123456789abcdef" * 2

        def send(payload, stamp, *, basic=False, marker=focus):
            token = self.token if basic else editor_token
            scheme = "Basic " + base64.b64encode(token.encode()).decode() if basic else "Bearer " + token
            headers = {"Authorization": scheme, "Content-Type": "application/json",
                       "X-Tandem-Focus": marker}
            request = Request(self.url + tandem.PRESENCE_ACTIVITY, json.dumps(payload).encode(), headers)
            with patch.object(tandem, "now_ms", return_value=stamp):
                try:
                    with urlopen(request, timeout=5) as response:
                        return response.status
                except HTTPError as error:
                    with error:
                        return error.code

        payload = {"file": str(self.filename)}
        self.assertEqual(send(payload, base, basic=True), 201)
        source.sample = 0
        self.assertEqual(send(payload, base + 1000), 201)
        source.sample = tandem.PRESENCE_IDLE_MS
        self.assertEqual(send(payload, base + 2000), 201)
        source.sample = tandem.PRESENCE_IDLE_MS + 1
        self.assertEqual(send(payload, base + 3000), 201)
        source.sample = OSError("input unavailable")
        self.assertEqual(send(payload, base + 4000), 201)
        source.sample = 0
        self.assertEqual(send({**payload, "extra": True}, base + 5000), 400)
        self.assertEqual(send(payload, base + 5000, marker="invalid"), 400)
        self.server.presence = None
        with patch.object(tandem, "PresenceMonitor", side_effect=OSError("missing OS API")):
            self.assertEqual(send(payload, base + 6000), 201)
        rows = self.rows()
        self.assertEqual([(row[0], row[1], row[3]) for row in rows],
                         [("vscode", "presence", focus)] * 3)
        self.assertTrue(all(row[4] == row[5] for row in rows))
        with closing(tandem.connect(self.state)) as db:
            db.execute("PRAGMA wal_checkpoint(TRUNCATE)")
        data = b"".join(path.read_bytes() for path in self.state.iterdir())
        self.assertNotIn(b"private-file-marker", data)

    def test_add_project_requires_dashboard_access_and_tracks_without_restart(self):
        folder = self.root / "second-repo"
        folder.mkdir()
        path = tandem.DASHBOARD_PROJECTS
        payload = {"label": "Second project", "root": str(folder)}

        def add(details, bearer=True, origin=None):
            headers = {"Content-Type": "application/json", "Origin": origin or self.url}
            if bearer:
                headers["Authorization"] = f"Bearer {self.server.dashboard_key}"
            request = Request(self.url + path, json.dumps(details).encode(), headers)
            try:
                response = urlopen(request, timeout=5)
            except HTTPError as error:
                response = error
            with response:
                return response.status, json.load(response)

        event = {"time": tandem.now_ms() / 1000, "type": "file", "entity": str(folder / "edit.py")}
        self.assertEqual(self.post(tandem.HEARTBEATS, event)[0], 201)
        self.assertEqual(self.rows(), [])
        self.assertEqual(add(payload, bearer=False)[0], 403)
        self.assertEqual(add(payload, origin="https://untrusted.test")[0], 403)
        self.assertEqual(add({**payload, "root": str(Path.home())})[0], 400)
        self.assertEqual(add(payload), (201, {"label": "Second project"}))
        self.assertEqual(add(payload)[0], 409)
        self.assertEqual(self.post(tandem.HEARTBEATS, event)[0], 201)
        with closing(tandem.connect(self.state)) as db:
            _, projects = tandem.settings(db)
        self.assertEqual({label for _, label, _ in projects}, {"Second project", "Fixture project"})
        self.assertEqual(self.rows()[0][2], tandem.project_for(event["entity"], projects))
        empty = self.root / "empty-state"
        tandem.initialize(empty, [])
        with closing(tandem.connect(empty)) as db:
            self.assertEqual(tandem.settings(db)[1], [])

    def test_move_folder_preserves_history_and_pairing_without_bridging(self):
        new_root = self.root / "Moved café"
        new_root.mkdir()
        other = self.root / "existing"
        other.mkdir()
        base = (tandem.now_ms() // 1000 - 60) * 1000
        account_project = "f2ea44ec-1d22-4773-8cbd-c66aac5c019a"
        with closing(tandem.connect(self.state)) as db:
            _, [(project, _, _)] = tandem.settings(db)
            other_row = tandem.project_row("Other project", other)
            with db:
                db.execute("INSERT INTO projects VALUES (?, ?, ?)", other_row)
                db.execute("DROP TABLE project_moves")  # Existing journals migrate on first use.
            tandem_sync.configure(db, "http://127.0.0.1:8080", "a" * 43, {project: account_project})
        project_key = self.server.dashboard_key

        def move(root, *, selected=project, origin=self.url, key=project_key):
            request = Request(self.url + tandem.DASHBOARD_PROJECTS,
                              json.dumps({"project": selected, "root": str(root)}).encode(),
                              {"Content-Type": "application/json", "Origin": origin, "Authorization": f"Bearer {key}"})
            try:
                response = urlopen(request, timeout=5)
            except HTTPError as error:
                response = error
            with response:
                return response.status, json.load(response)

        def beat(folder, offset):
            return {"time": (base + offset) / 1000, "type": "file", "entity": str(folder / "work.py")}

        endpoint = tandem.HEARTBEATS + ".bulk"
        self.assertEqual(self.post(endpoint, [beat(self.project, 0), beat(self.project, 10_000)])[0], 202)
        self.assertEqual(move(new_root, key="expired")[0], 403)
        self.assertEqual(move(new_root, origin="https://example.test")[0], 403)
        self.assertEqual(move(new_root, selected="unknown")[0], 400)
        self.assertEqual(move(new_root, selected="f" * 32)[0], 404)
        self.assertEqual(move(self.root / "absent")[0], 400)
        self.assertEqual(move(other)[0], 409)
        with closing(tandem.connect(self.state)) as db:
            tandem.append_events(db, [tandem.Event("cursor", "agent_start", key, "run", base + 10_000)
                                      for key in (project, other_row[0])], base + 10_000)
        with patch.object(tandem, "now_ms", return_value=base + 20_000):
            self.assertEqual(move(new_root), (200, {"label": "Fixture project"}))
        with patch.object(tandem, "now_ms", return_value=base + 30_000):
            self.assertEqual(move(new_root), (200, {"label": "Fixture project"}))
        self.assertEqual(self.post(endpoint, [beat(self.project, 23_000), beat(new_root, 15_000),
                                             beat(new_root, 20_000), beat(new_root, 25_000),
                                             beat(new_root, 35_000)])[0], 202)
        with closing(tandem.connect(self.state)) as db:
            self.assertIn((project, "Fixture project", new_root.resolve()), tandem.settings(db)[1])
            self.assertFalse(tandem.append_events(db, [tandem.Event("cursor", "agent_stop", project, "run",
                                                                    base + 19_000)], base + 19_000))
            tandem.append_events(db, [tandem.Event("cursor", "agent_stop", key, "run", base + 25_000)
                                      for key in (project, other_row[0])], base + 25_000)
            self.assertEqual(db.execute("SELECT project,moved_ms FROM project_moves").fetchall(),
                             [(project, base + 20_000)])
            report = tandem.read_report(db, base + 60_000)
            project_report = report["projects"][0]
            self.assertEqual(project_report["id"], project)
            self.assertEqual(project_report["tracked_ms"], 20_000)
            self.assertEqual(project_report["agent_observed_ms"], 0)
            self.assertEqual(report["projects"][1]["agent_observed_ms"], 15_000)
            bounds = tuple((base // tandem.DAY_MS + step) * tandem.DAY_MS for step in range(8))
            week = tandem.week_summary(db, bounds, base + 60_000)
            self.assertEqual(sum(week["projects"][0]["tracked_ms"]), 20_000)
            self.assertNotIn(str(new_root), json.dumps(week))
            _, pending = tandem_sync.queue(db, tandem.read_report, base + 60_000)
            synced = [row for _, _, payload in pending for row in json.loads(payload)]
            self.assertEqual([(row["project"], row["end_s"] - row["start_s"]) for row in synced],
                             [(account_project, 10)] * 2)
        self.assertEqual([row[4] - base for row in self.rows() if row[1] == "editor"], [0, 10_000, 25_000, 35_000])

    def test_dashboard_access_and_live_day_boundary(self):
        def get(path, headers=None):
            try:
                response = urlopen(Request(self.url + path, headers=headers or {}), timeout=5)
            except HTTPError as error:
                response = error
            with response:
                return response.code, response.read(), response.headers

        boundary = tandem.now_ms() - 30_000
        # Browser supplies local midnights in UTC, including short DST days.
        bounds = [boundary - 23 * 3_600_000, *(boundary + i * tandem.DAY_MS for i in range(7))]
        query = "/v1/dashboard/week?bounds=" + ",".join(map(str, bounds))
        authorization = {"Authorization": f"Bearer {self.server.dashboard_key}"}
        page = get("/")
        self.assertEqual(page[0], 200)
        self.assertNotIn(self.server.dashboard_key.encode(), page[1])
        self.assertIn("frame-ancestors 'none'", page[2]["Content-Security-Policy"])
        self.assertEqual(get("/poc/dashboard.js")[0], 200)
        self.assertEqual(get(query)[0], 401)
        self.assertEqual(get(query, {"Authorization": self.server.authorization.decode()})[0], 401)
        self.assertEqual(get(query, {**authorization, "Host": "other.example"})[0], 403)
        self.assertEqual(get("/v1/dashboard/week?bounds=0", authorization)[0], 400)
        self.assertEqual(json.loads(get(query, authorization)[1])["projects"][0]["tracked_ms"], [0] * 7)
        self.assertFalse(json.loads(get(query, authorization)[1])["editor_observed"])

        self.assertEqual(get(tandem.DASHBOARD_EDITOR)[0], 401)
        self.assertEqual(get(tandem.DASHBOARD_EDITOR, {"Authorization": self.server.authorization.decode()})[0], 401)
        _, code_body, _ = get(tandem.DASHBOARD_EDITOR, authorization)
        port, key = json.loads(code_body)["code"].split(":")
        self.assertEqual(int(port), self.server.server_port)
        self.assertNotIn(self.token, key)
        editor = {"Authorization": f"Bearer {key}", "Content-Type": "application/json"}
        self.assertEqual(get(tandem.DASHBOARD_EDITOR, editor)[0], 401)
        self.assertEqual(get(tandem.EDITOR_ACTIVITY)[0], 401)
        self.assertEqual(get(tandem.EDITOR_ACTIVITY, editor)[0], 200)
        with self.assertRaises(HTTPError) as refused:
            urlopen(Request(self.url + tandem.HEARTBEATS, b"{}", headers=editor), timeout=5)
        self.assertEqual(refused.exception.code, 401)
        refused.exception.close()
        outside = json.dumps({"file": str(self.root / "outside.py")}).encode()
        with urlopen(Request(self.url + tandem.EDITOR_ACTIVITY, outside, headers=editor), timeout=5) as response:
            self.assertEqual(response.status, 201)
        self.assertFalse(json.loads(get(query, authorization)[1])["editor_observed"])

        with closing(tandem.connect(self.state)) as db:
            _, [(project, _, _)] = tandem.settings(db)
            stamped = [tandem.Event("vscode", "interaction", project, "", boundary + offset)
                       for offset in (-15_000, 15_000)]
            tandem.append_events(db, stamped, tandem.now_ms())
        status, body, headers = get(query, authorization)
        self.assertEqual(status, 200)
        self.assertEqual(headers["Cache-Control"], "no-store")
        self.assertNotIn(key.encode(), body)
        self.assertEqual(json.loads(body)["projects"], [{"id": project, "label": "Fixture project", "struggle_ms": 0,
                         "tracked_ms": [15_000, 15_000, 0, 0, 0, 0, 0],
                         "human_supported_ms": [15_000, 15_000, 0, 0, 0, 0, 0],
                         "tandem_ms": [0] * 7, "agent_solo_ms": [0] * 7}])
        visible = json.dumps({"file": str(self.filename)}).encode()
        focus = "89abcdef" * 4
        marked = {**editor, "X-Tandem-Focus": focus}
        with urlopen(Request(self.url + tandem.EDITOR_ACTIVITY, visible, headers=marked), timeout=5) as response:
            self.assertEqual(response.status, 201)
        self.assertTrue(any(row[3] == focus for row in self.rows()))
        status, body, _ = get(query, authorization)
        self.assertEqual(status, 200)
        self.assertTrue(json.loads(body)["editor_observed"])
        self.assertNotIn(focus.encode(), body)
        self.assertNotIn(focus, json.dumps(tandem.report(self.state)))
        marked["X-Tandem-Focus"] = "unexpected value"
        with self.assertRaises(HTTPError) as refused:
            urlopen(Request(self.url + tandem.EDITOR_ACTIVITY, visible, headers=marked), timeout=5)
        self.assertEqual(refused.exception.code, 400)
        refused.exception.close()

    @unittest.skipUnless(sys.platform.startswith("linux"), "Linux desktop entry fixture")
    def test_autostart_is_opt_in_and_reversible(self):
        config = self.root / "sandbox config"
        path = config / "autostart/org.tandem.recorder.desktop"
        env = {**os.environ, "XDG_CONFIG_HOME": str(config)}
        command = [sys.executable, tandem.__file__, "--state", str(self.state), "autostart"]
        self.assertFalse(path.exists())
        subprocess.run(command + ["enable"], env=env, timeout=5, capture_output=True, check=True)
        self.assertIn(f'"{self.state}" "serve" "--quiet"', path.read_text())
        subprocess.run(command + ["disable"], env=env, timeout=5, capture_output=True, check=True)
        self.assertFalse(path.exists())

    def test_third_party_adapter_and_cursor_allowlist(self):
        def dispatch(source, payload):
            return subprocess.run([sys.executable, tandem.__file__, "--state", str(self.state), "hook", source],
                                  input=json.dumps(payload).encode(), capture_output=True, timeout=5, check=True).stdout

        cursor = {"workspace_roots": [str(self.project)], "generation_id": "generation-marker",
                  "prompt": "do-not-store-prompt", "user_email": "do-not-store-email"}
        self.assertEqual(json.loads(dispatch("cursor", {**cursor, "hook_event_name": "beforeSubmitPrompt"})),
                         {"continue": True})
        self.assertEqual(json.loads(dispatch("cursor", {**cursor, "hook_event_name": "stop"})), {})
        unidentified = {**cursor, "generation_id": "", "conversation_id": "same-conversation"}
        self.assertEqual(json.loads(dispatch("cursor", {**unidentified, "hook_event_name": "beforeSubmitPrompt"})),
                         {"continue": True})
        dispatch("cursor", {**unidentified, "hook_event_name": "stop"})
        dispatch("cursor", {**cursor, "workspace_roots": [str(self.project), str(self.root)],
                            "hook_event_name": "beforeSubmitPrompt"})
        adapter = {"version": 1, "source": "custom-harness", "phase": "start",
                   "project_path": str(self.project), "session": "adapter-session-marker"}
        dispatch("adapter", adapter)
        dispatch("adapter", {**adapter, "phase": "stop"})
        dispatch("adapter", {**adapter, "phase": "stop", "prompt": "do-not-store-prompt"})
        rows = self.rows()
        self.assertEqual(len(rows), 5)
        self.assertEqual({row[0] for row in rows}, {"cursor", "adapter:custom-harness"})
        self.assertNotIn("marker", str(rows))
        self.assertNotIn("do-not-store", str(rows))

    def test_sync_queue_replaces_a_day_without_sending_local_fields(self):
        now = (tandem.now_ms() // 1000) * 1000
        with closing(tandem.connect(self.state)) as db:
            _, [(project, _, _)] = tandem.settings(db)
            account_project = "1a2b3c4d-bcde-fedc-0123-987654321abc"
            tandem_sync.configure(db, "http://127.0.0.1:8080", "a" * 43, {project: account_project})
            focus = "89abcdef" * 4
            tandem.append_events(db, [tandem.Event("vscode", "interaction", project, focus, now - offset)
                                      for offset in (36_100, 10_500)], now)
            _, pending = tandem_sync.queue(db, tandem.read_report, now)
            self.assertTrue(pending)
            day, revision, payload = pending[-1]
            self.assertEqual(revision, 1)
            items = json.loads(payload)
            self.assertEqual(set(items[0]), {"project", "start_s", "end_s", "human_supported"})
            self.assertEqual(items[0]["project"], account_project)
            self.assertNotIn("Fixture project", payload)
            self.assertNotIn(project, payload)
            self.assertNotIn(focus, payload)
            self.assertEqual(tandem_sync.queue(db, tandem.read_report, now)[1], pending)
            with db:
                db.execute("DELETE FROM events")
            self.assertIn((day, 2, "[]"), tandem_sync.queue(db, tandem.read_report, now)[1])
            tandem_sync.unpair(db)
            self.assertIsNone(tandem_sync.configuration(db))
            tandem_sync.configure(db, "http://127.0.0.1:8080", "a" * 43, {project: account_project})
            self.assertIn((day, 3, "[]"), tandem_sync.queue(db, tandem.read_report, now)[1])

    def test_pairing_requires_consent_and_preserves_history_choice(self):
        from unittest.mock import patch

        now = tandem.now_ms() // 1000 * 1000
        origin = "https://tandem.example"
        ticket = origin + " " + "a" * 43
        account_project = "1a2b3c4d-bcde-fedc-0123-987654321abc"
        headers = {"Authorization": f"Bearer {self.server.dashboard_key}", "Origin": self.url,
                   "Content-Type": "application/json"}

        def post(payload, custom_headers=headers):
            url = self.url + tandem.DASHBOARD_SYNC
            try:
                response = urlopen(Request(url, json.dumps(payload).encode(), headers=custom_headers), timeout=5)
            except HTTPError as error:
                response = error
            with response:
                return response.status, json.load(response)

        with closing(tandem.connect(self.state)) as db:
            _, [(project, _, _)] = tandem.settings(db)
            with patch("tandem_core.now_ms", return_value=now), patch.object(tandem_sync, "pairing_request") as remote:
                remote.return_value = {"handle": "member", "projects": [{"id": account_project, "label": "Radio"}]}
                self.assertEqual(post({"ticket": ticket}, {**headers, "Origin": "https://elsewhere.test"})[0], 403)
                self.assertEqual(post({"ticket": ticket}, {**headers, "Authorization": "Bearer wrong"})[0], 403)
                remote.assert_not_called()
                self.assertEqual(post({"ticket": ticket}),
                                 (200, {**remote.return_value, "origin": origin,
                                        "folders": [{"id": project, "label": "Fixture project"}]}))
                self.assertIsNone(tandem_sync.configuration(db))
                self.assertEqual(post({"ticket": ticket, "mapping": {project: account_project}})[0], 400)
                self.assertEqual(post({"ticket": ticket, "mapping": {"unregistered": account_project}, "history": True})[0], 400)
                remote.assert_called_once_with(origin, "a" * 43)
                pairing = {"ticket": ticket, "mapping": {project: account_project}, "history": False}
                self.assertEqual(post(pairing), (200, {"origin": origin}))
                _, token, _, cutoff = tandem_sync.configuration(db)
                self.assertEqual(remote.call_args.args[2], {
                    "device_digest": tandem_sync.sha256(token.encode()).hexdigest(), "projects": [account_project]})
                self.assertEqual(cutoff, now // 1000)
                self.assertEqual(post({**pairing, "history": True})[0], 400)
                tandem.append_events(db, [tandem.Event("vscode", "interaction", project, "", now + offset)
                                          for offset in (-15_000, 15_000)], now + 16_000)
                _, pending = tandem_sync.queue(db, tandem.read_report, now + 16_000)
                self.assertEqual(json.loads(pending[-1][2])[0]["start_s"], cutoff)
                self.assertEqual(post({"disconnect": True}), (200, {"origin": None}))
                self.assertIsNone(tandem_sync.configuration(db))

    def test_offline_sync_recovers_after_restart_and_lost_acknowledgment(self):
        remote_days = {}
        responses = iter((503, None, 429, 204, 401))

        class Remote(BaseHTTPRequestHandler):
            def log_message(self, *_):
                pass

            def do_POST(self):
                batch = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
                status = next(responses)
                if status in (None, 204):
                    for day in batch["days"]:
                        previous = remote_days.setdefault(day["day"], day)
                        if previous != day:
                            status = 409
                if status is not None:
                    self.send_response(status)
                    self.end_headers()

        with HTTPServer(("127.0.0.1", 0), Remote) as remote:
            remote.timeout = 4
            def serve_responses():
                for _ in range(5):
                    remote.handle_request()

            remote_thread = threading.Thread(target=serve_responses, daemon=True)
            remote_thread.start()
            origin = f"http://127.0.0.1:{remote.server_port}"
            token = "a" * 43
            now = 1_770_076_800_000  # Midnight UTC. The recorded session precedes a day offline.
            recorded = now - tandem.DAY_MS - 10_000
            with closing(tandem.connect(self.state)) as db:
                _, [(project, _, _)] = tandem.settings(db)
                account = "1a2b3c4d-bcde-fedc-0123-987654321abc"
                tandem_sync.configure(db, origin, token, {project: account})
                tandem.append_events(db, [tandem.Event("vscode", "interaction", project, "", recorded + offset)
                                          for offset in (-35_000, -10_000)], recorded)
                with self.assertRaises(tandem_sync.SyncError):
                    tandem_sync.upload(db, tandem.read_report, recorded)
                self.assertEqual(tandem_sync.status(db)["outcome"], "retry")
                self.assertEqual(tandem_sync.status(db)["pending_days"], 1)
                self.assertFalse(remote_days)
            with closing(tandem.connect(self.state)) as db:
                with self.assertRaises(tandem_sync.SyncError):
                    tandem_sync.upload(db, tandem.read_report, now)
                self.assertEqual(len(remote_days), 1)
                self.assertEqual(tandem_sync.status(db)["pending_days"], 1)
                with self.assertRaisesRegex(tandem_sync.SyncError, "HTTP 429"):
                    tandem_sync.upload(db, tandem.read_report, now)
                self.assertEqual(tandem_sync.status(db)["outcome"], "retry")
                self.assertEqual(tandem_sync.status(db)["pending_days"], 1)
                self.assertEqual(tandem_sync.upload(db, tandem.read_report, now), 1)
                saved, = remote_days.values()
                self.assertEqual(saved["revision"], 1)
                self.assertEqual(saved["intervals"][0]["end_s"] - saved["intervals"][0]["start_s"], 25)
                self.assertEqual(tandem_sync.status(db), {"origin": origin, "outcome": "ready",
                                                         "pending_days": 0, "last_upload": now // 1000})
                with self.assertRaisesRegex(tandem_sync.SyncError, "Device clock"):
                    tandem_sync.upload(db, tandem.read_report, recorded - 20_000)
                self.assertEqual(remote_days, {saved["day"]: saved})
                self.assertEqual(tandem_sync.status(db)["outcome"], "clock")
                self.assertEqual(tandem_sync.upload(db, tandem.read_report, now), 0)
                self.assertEqual(tandem_sync.status(db)["outcome"], "ready")
                tandem.append_events(db, [tandem.Event("vscode", "interaction", project, "", now + offset)
                                          for offset in (5_000, 15_000)], now + 20_000)
                with self.assertRaisesRegex(tandem_sync.SyncError, "Pair the recorder"):
                    tandem_sync.upload(db, tandem.read_report, now + 20_000)
                current = tandem_sync.status(db)
                self.assertEqual((current["outcome"], current["pending_days"]), ("reconnect", 1))
                self.assertEqual(current["last_upload"], now // 1000)
                tandem_sync.unpair(db)
                self.assertEqual(tandem_sync.status(db), {"origin": None})
            remote_thread.join(timeout=4)
            self.assertFalse(remote_thread.is_alive())

    def test_evidence_uses_only_requested_samples_and_bound_project(self):
        now_s = tandem.now_ms() // 1000
        expires = now_s - 30 * 86_400
        with closing(tandem.connect(self.state)) as db:
            _, [(project, _, _)] = tandem.settings(db)
            account_project = "1a2b3c4d-bcde-fedc-0123-987654321abc"
            request = {"version": 1, "project": account_project,
                       "submission": "173bbd60-a8ae-447a-b440-93a1bd4d6dd0",
                       "windows": [{"position": 1, "start_s": expires - 30, "end_s": expires},
                                   {"position": 2, "start_s": now_s - 100, "end_s": now_s - 50}]}
            tandem_sync.configure(db, "http://127.0.0.1:8080", "a" * 43, {project: account_project})
            tandem.append_events(db, [tandem.Event("wakatime", "editor", project, "", offset * 1000)
                                      for offset in (now_s - 101, now_s - 100, now_s - 51, now_s - 50)], now_s * 1000)
            packet = tandem_sync.evidence_packet(db, request, now_s * 1000)
            self.assertEqual(packet, {"version": 1, "submission": request["submission"], "samples": [
                {"position": 2, "editor": 2, "interaction": 0, "agent_start": 0, "agent_stop": 0}]})
            with self.assertRaises(tandem_sync.SyncError):
                tandem_sync.evidence_packet(db, {**request, "project": request["submission"]}, now_s * 1000)

        key = self.server.dashboard_key
        headers = {"Authorization": f"Bearer {key}", "Origin": self.url, "Content-Type": "application/json"}

        def preview(payload, headers):
            query = Request(self.url + tandem.DASHBOARD_EVIDENCE, data=json.dumps(payload).encode(), headers=headers)
            try:
                with urlopen(query, timeout=5) as response:
                    self.assertEqual(response.headers["Cache-Control"], "no-store")
                    return response.status, json.load(response)
            except HTTPError as error:
                with error:
                    return error.code, json.load(error)

        self.assertEqual(preview(request, {**headers, "Origin": "http://127.0.0.1:2"})[0], 403)
        self.assertEqual(preview(request, {**headers, "Authorization": f"Bearer {self.server.editor_code}"})[0], 403)
        self.assertEqual(preview({"unexpected": "a" * 4096}, headers)[0], 400)
        self.assertEqual(preview({**request, "project": request["submission"]}, headers)[0], 400)
        self.assertEqual(preview(request, headers), (200, packet))
        with closing(tandem.connect(self.state)) as db, db:
            _, [(project, _, _)] = tandem.settings(db)
            start = now_s - 100
            tandem.append_events(db, [tandem.Event(source, kind, project, session, stamp * 1000)
                                      for source, kind, session, stamp in (
                                          ("claude", "agent_start", "private-session", start - 10),
                                          ("vscode", "interaction", "private-focus", start + 5),
                                          ("vscode", "interaction", "private-focus", start + 15),
                                          ("claude", "agent_stop", "private-session", start + 60),
                                      )], now_s * 1000)
        code, explained = preview({**request, "version": 2}, headers)
        self.assertEqual(code, 200)
        self.assertEqual(explained, {"version": 2, "submission": request["submission"], "samples": [{
            "position": 2, "editor": 2, "interaction": 2, "agent_start": 0, "agent_stop": 0,
            "seconds": {"supported": 0, "supported_with_agent": 10, "inferred": 0, "inferred_with_agent": 0,
                        "agent_without_counted_time": 40},
        }]})
        with closing(tandem.connect(self.state)) as db:
            tandem_sync.unpair(db)
        self.assertEqual(preview(request, headers)[0], 400)

    def test_clock_ahead_is_preserved_without_time_credit(self):
        now = tandem.now_ms()
        with closing(tandem.connect(self.state)) as db:
            _, projects = tandem.settings(db)
            project = projects[0][0]
            events = [tandem.Event("wakatime", "editor", project, "", now - 40_000),
                      tandem.Event("wakatime", "editor", project, "", now - 10_000)]
            tandem.append_events(db, events, now - 20_000)
        project_report = tandem.report(self.state)["projects"][0]
        self.assertEqual(project_report["clock_uncertain_events"], 1)
        self.assertEqual(project_report["tracked_ms"], 0)
        self.assertEqual(len(self.rows()), 2)

    def test_sync_holds_daily_revision_until_the_device_clock_catches_up(self):
        now = (tandem.now_ms() // tandem.DAY_MS) * tandem.DAY_MS + 241_000
        origin = "http://127.0.0.1:8080"
        account = "1a2b3c4d-bcde-fedc-0123-987654321abc"
        with closing(tandem.connect(self.state)) as db:
            _, [(project, _, _)] = tandem.settings(db)
            tandem_sync.configure(db, origin, "a" * 43, {project: account})
            points = [tandem.Event("wakatime", "editor", project, "", now - offset)
                      for offset in (40_000, 10_000)]
            tandem.append_events(db, points, now)
            _, pending = tandem_sync.queue(db, tandem.read_report, now)
            day, revision, payload = pending[0]
            with db:
                db.execute("UPDATE sync_outbox SET sent=1")
                db.execute("INSERT INTO sync_status VALUES (1,'ready',?)", (now // 1000,))

            with patch.object(tandem_sync, "send_pending") as send:
                with self.assertRaisesRegex(tandem_sync.SyncError, "Device clock"):
                    tandem_sync.upload(db, tandem.read_report, now - 20_000)
                send.assert_not_called()
            self.assertEqual(db.execute("SELECT day,revision,payload,sent FROM sync_outbox").fetchall(),
                             [(day, revision, payload, 1)])
            self.assertEqual(tandem_sync.status(db), {"origin": origin, "outcome": "clock",
                                                     "pending_days": 0, "last_upload": now // 1000})
            self.assertEqual(tandem_sync.upload(db, tandem.read_report, now), 0)
            self.assertEqual(tandem_sync.status(db)["outcome"], "ready")

            with db:
                db.execute("DELETE FROM events")
                db.execute("UPDATE sync_outbox SET sent=0")
            with self.assertRaisesRegex(tandem_sync.SyncError, "Device clock"):
                tandem_sync.queue(db, tandem.read_report, now - 20_000)
            self.assertEqual(db.execute("SELECT day,revision,payload,sent FROM sync_outbox").fetchall(),
                             [(day, revision, payload, 0)])
            _, cleared = tandem_sync.queue(db, tandem.read_report, now)
            self.assertEqual(cleared, [(day, revision + 1, "[]")])

    def test_expiry_and_reopen(self):
        now = tandem.now_ms()
        with closing(tandem.connect(self.state)) as db, db:
            _, projects = tandem.settings(db)
            db.execute("INSERT INTO events VALUES (?, ?, ?, ?, ?, ?)",
                       ("fixture", "editor", projects[0][0], "", now - tandem.RETENTION_MS - 1, now))
        self.assertEqual(len(self.rows()), 1)
        self.assertEqual(tandem.report(self.state)["projects"][0]["tracked_ms"], 0)
        self.assertEqual(self.rows(), [])

    @unittest.skipUnless(shutil.which("wakatime-cli"), "WakaTime CLI not installed")
    def test_installed_wakatime_dual_reporting(self):
        # A second isolated receiver represents the existing tracker. No real settings are read.
        second_state = self.root / "existing"
        tandem.initialize(second_state, [("Existing fixture", self.project)])
        with closing(tandem.connect(second_state)) as db:
            second_token, _ = tandem.settings(db)
        receiver = tandem.Recorder(second_state, 0)
        threading.Thread(target=receiver.serve_forever, daemon=True).start()
        self.addCleanup(receiver.server_close)
        self.addCleanup(receiver.shutdown)
        config = self.root / "wakatime.cfg"
        config.write_text(
            f"[settings]\napi_url = http://127.0.0.1:{receiver.server_port}/api/v1\n"
            f"api_key = {second_token}\nsync_ai_disabled = true\n"
            f"[api_urls]\n.* = {self.url}/api/v1|{self.token}\n",
            encoding="utf-8",
        )
        base = ["wakatime-cli", "--config", str(config), "--entity", str(self.filename),
                "--log-file", str(self.root / "wakatime.log"), "--sync-ai-disabled",
                "--heartbeat-rate-limit-seconds", "0", "--timeout", "2"]
        env = {**os.environ, "WAKATIME_HOME": str(self.root)}

        def send_with_cli(seconds):
            result = subprocess.run(base + ["--time", str(seconds)], env=env,
                                    capture_output=True, timeout=10)
            self.assertEqual(result.returncode, 0)

        first = (tandem.now_ms() - 50_000) / 1000
        send_with_cli(first)
        self.assertEqual(len(self.rows()), 1)
        with closing(tandem.connect(second_state)) as db:
            self.assertEqual(db.execute("SELECT count(*) FROM events").fetchone()[0], 1)
        send_with_cli(first)
        self.assertEqual(len(self.rows()), 1)
        send_with_cli(first + 30)
        self.assertEqual(tandem.report(self.state)["projects"][0]["tracked_ms"], 30_000,
                         [(row[4], row[5]) for row in self.rows()])

    def test_week_keeps_cross_boundary_work_and_ignores_uncertain_clocks(self):
        left = 31 * tandem.DAY_MS
        short_day_end = left + 23 * 3_600_000
        bounds = (left, *(short_day_end + day * tandem.DAY_MS for day in range(7)))
        right = bounds[-1]
        received = right + 60_000
        with closing(tandem.connect(self.state)) as db:
            _, [(project, label, _)] = tandem.settings(db)
            events = [tandem.Event("harness", "agent_start", project, "run", left - 400_000),
                      tandem.Event("harness", "agent_stop", project, "run", left + 30_000)]
            events.extend(tandem.Event("wakatime", "editor", project, "", left + offset)
                          for offset in (-10_000, 10_000, 20_000, 40_000, 70_000))
            events.extend(tandem.Event("vscode", "interaction", project, focus, edge + offset)
                          for edge, focus in [(short_day_end, "midnight"), (right, "end")]
                          for offset in (-10_000, 10_000))
            tandem.append_events(db, events, received)
            tandem.append_events(db, [tandem.Event("wakatime", "editor", project, "", left + 80_000)],
                                 left + 75_000)

            self.assertEqual(tandem.week_summary(db, bounds, received), {"paused": False, "loops": [], "projects": [{
                "id": project,
                "struggle_ms": 0,
                "label": label,
                "tracked_ms": [50_000, 10_000, 0, 0, 0, 0, 10_000],
                "human_supported_ms": [10_000, 10_000, 0, 0, 0, 0, 10_000],
                # The run covers the week's first 30 seconds with no direct activity.
                "tandem_ms": [0, 0, 0, 0, 0, 0, 0],
                "agent_solo_ms": [30_000, 0, 0, 0, 0, 0, 0],
            }]})

    def test_week_separates_time_with_the_agent_from_agent_time_alone(self):
        left = 31 * tandem.DAY_MS
        bounds = tuple(left + day * tandem.DAY_MS for day in range(8))
        received = bounds[-1] + 60_000
        with closing(tandem.connect(self.state)) as db:
            _, [(project, _, _)] = tandem.settings(db)
            events = [tandem.Event("harness", "agent_start", project, "run", left),
                      tandem.Event("harness", "agent_stop", project, "run", left + 90_000)]
            # The person is active for 20 of the 90 seconds the agent runs.
            events.extend(tandem.Event("vscode", "interaction", project, "focus", left + offset)
                          for offset in (30_000, 40_000, 50_000))
            tandem.append_events(db, events, received)

            [row] = tandem.week_summary(db, bounds, received)["projects"]
        self.assertEqual(row["tracked_ms"][0], 20_000)
        self.assertEqual(row["tandem_ms"][0], 20_000)
        self.assertEqual(row["agent_solo_ms"][0], 70_000)

    def test_dashboard_pause_persists_and_blocks_delayed_capture(self):
        base = tandem.now_ms() - 60_000
        endpoint = self.url + tandem.DASHBOARD_CAPTURE
        auth = {"Authorization": f"Bearer {self.server.dashboard_key}", "Origin": self.url,
                "Content-Type": "application/json"}

        def set_capture(paused, received, headers=auth):
            request = Request(endpoint, json.dumps({"paused": paused}).encode(), headers)
            with patch.object(tandem, "now_ms", return_value=received):
                try:
                    with urlopen(request, timeout=5) as response:
                        return response.status, json.load(response)
                except HTTPError as error:
                    with error:
                        return error.code, json.load(error)

        def heartbeat(seconds):
            return {"time": (base + seconds * 1000) / 1000, "type": "file", "entity": str(self.filename)}

        with closing(tandem.connect(self.state)) as db, db:
            db.execute("DROP TABLE capture_pauses")  # Simulate the existing journals before the migration.

        old = self.post(tandem.HEARTBEATS + ".bulk", [heartbeat(0), heartbeat(10)])
        self.assertEqual(old[0], 202)
        self.assertEqual(set_capture(True, base + 20_000, {**auth, "Origin": "http://127.0.0.1:3"})[0], 403)
        self.assertEqual(set_capture(True, base + 20_000, {**auth, "Authorization": "Bearer invalid"})[0], 403)
        self.assertEqual(set_capture(1, base + 20_000)[0], 400)
        self.assertEqual(set_capture(True, base + 20_000), (200, {"paused": True}))
        self.assertEqual(set_capture(True, base + 21_000), (200, {"paused": True}))
        self.run_hook("claude", "UserPromptSubmit")  # Separate process opens the same database.
        self.run_hook("codex", "Stop")
        cursor = subprocess.run([sys.executable, tandem.__file__, "--state", str(self.state), "hook", "cursor"],
                                input=json.dumps({"workspace_roots": [str(self.project)], "generation_id": "run",
                                                  "hook_event_name": "beforeSubmitPrompt"}),
                                capture_output=True, text=True, timeout=5, check=True)
        self.assertEqual(json.loads(cursor.stdout), {"continue": True})
        self.assertEqual(self.post(tandem.EDITOR_ACTIVITY, {"file": str(self.filename)})[0], 201)
        self.assertEqual(self.post(tandem.HEARTBEATS, heartbeat(25))[0], 201)
        self.assertEqual(len(self.rows()), 2)
        self.assertFalse(self.server.editor_seen.is_set())
        self.assertEqual(set_capture(False, base + 30_000), (200, {"paused": False}))
        self.assertEqual(set_capture(False, base + 31_000), (200, {"paused": False}))

        with patch.object(tandem, "now_ms", return_value=base + 19_000):
            self.assertEqual(self.post(tandem.HEARTBEATS, heartbeat(15))[0], 201)
        self.assertEqual(len(self.rows()), 2)
        batch = [heartbeat(offset) for offset in (20, 25, 5, 30, 40)]
        replay = self.post(tandem.HEARTBEATS + ".bulk", batch)
        self.assertEqual([row[1] for row in replay[1]["responses"]], [201] * len(batch))
        self.assertEqual([row[4] - base for row in self.rows()], [0, 5000, 10000, 30000, 40000])
        self.assertEqual(tandem.report(self.state)["projects"][0]["tracked_ms"], 20_000)

    def test_pause_bounds_direct_and_agent_intervals_in_report_and_week(self):
        base = 31 * tandem.DAY_MS
        bounds = tuple(base + offset * tandem.DAY_MS for offset in range(8))
        with closing(tandem.connect(self.state)) as db:
            _, [(project, _, _)] = tandem.settings(db)
            tandem.append_events(db, [tandem.Event("vscode", "interaction", project, "window", base + offset)
                                      for offset in (0, 5000)] +
                                 [tandem.Event("harness", "agent_start", project, "run", base + 1000)], base + 5000)
            with patch.object(tandem, "now_ms", return_value=base + 5000):
                tandem.set_capture_paused(db, True)
            paused_week = tandem.week_summary(db, bounds, base + 9000)
            self.assertTrue(paused_week["paused"])
            self.assertEqual(paused_week["projects"][0]["human_supported_ms"][0], 5000)
            with patch.object(tandem, "now_ms", return_value=base + 15_000):
                tandem.set_capture_paused(db, False)
            tandem.append_events(db, [tandem.Event("vscode", "interaction", project, "window", base + offset)
                                      for offset in (16_000, 21_000)] +
                                 [tandem.Event("harness", "agent_stop", project, "run", base + 17_000)], base + 21_000)
            report = tandem.read_report(db, base + 30_000)
            self.assertEqual(report["projects"][0]["agent_observed_ms"], 0)
            self.assertEqual(report["projects"][0]["human_supported_ms"], 10_000)
            self.assertTrue(all(row["end_ms"] <= base + 5000 or row["start_ms"] >= base + 15_000
                                for row in report["intervals"]))
            self.assertEqual(tandem.week_summary(db, bounds, base + 30_000)["projects"][0]["tracked_ms"][0], 10_000)


if __name__ == "__main__":
    unittest.main()
