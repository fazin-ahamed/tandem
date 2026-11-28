# SPDX-License-Identifier: AGPL-3.0-only
"""Check the packaged executable can initialize a journal and serve both UI assets."""

import base64
import json
from io import BytesIO
import os
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory
import time
from urllib.request import Request, urlopen
from zipfile import ZipFile


def main():
    binary = Path("dist/tandem/tandem.exe" if os.name == "nt" else "dist/tandem/tandem").resolve()
    with TemporaryDirectory() as directory:
        root = Path(directory)
        project = root / "Café project"
        project.mkdir()
        command = [str(binary), "--state", str(root / "state")]
        subprocess.run(command + ["init"], check=True, timeout=20)
        report = subprocess.check_output(command + ["report"], text=True, timeout=20)
        assert json.loads(report)["projects"] == []
        process = subprocess.Popen(command + ["serve", "--port", "0"], stdout=subprocess.PIPE, text=True)
        try:
            # The workflow job provides an overall timeout if startup never prints its address.
            url, key = process.stdout.readline().strip().split()[-1].split("/#key=", 1)
            source = Path(__file__).resolve().parent
            for path, asset in (("/", source.parent / "Tandem_Dashboard.html"), ("/poc/dashboard.js", source / "dashboard.js")):
                with urlopen(url + path, timeout=5) as response:
                    assert response.read() == asset.read_bytes(), f"Packaged asset differs from source: {path}"
            request = Request(url + "/v1/dashboard/projects", json.dumps({"label": "Fixture", "root": str(project)}).encode(),
                              {"Origin": url, "Authorization": f"Bearer {key}", "Content-Type": "application/json"})
            with urlopen(request, timeout=5) as response:
                assert response.status == 201 and json.load(response) == {"label": "Fixture"}
            with urlopen(url + "/tandem-recorder.vsix", timeout=5) as response, ZipFile(BytesIO(response.read())) as vsix:
                assert json.loads(vsix.read("extension/package.json"))["name"] == "tandem-recorder"
                assert b"GNU AFFERO GENERAL PUBLIC LICENSE" in vsix.read("extension/LICENSE.txt")
            request = Request(url + "/v1/dashboard/editor", headers={"Authorization": f"Bearer {key}"})
            with urlopen(request, timeout=5) as response:
                _, editor_code = json.load(response)["code"].split(":", 1)
            request = Request(url + "/v1/editor-activity", headers={"Authorization": f"Bearer {editor_code}"})
            with urlopen(request, timeout=5) as response:
                assert json.load(response)["ready"] is True
            token = subprocess.check_output(command + ["token"]).strip()
            basic = base64.b64encode(token).decode()
            now = int(time.time())
            heartbeats = [{"time": stamp, "type": "file", "entity": str(project / "main.py")}
                          for stamp in (now - 40, now - 10)]
            request = Request(url + "/api/v1/users/current/heartbeats.bulk", json.dumps(heartbeats).encode(),
                              {"Authorization": f"Basic {basic}", "Content-Type": "application/json"})
            with urlopen(request, timeout=5) as response:
                assert [row[1] for row in json.load(response)["responses"]] == [201, 201]
            day = now // 86_400
            bounds = ",".join(str(index * 86_400_000) for index in range(day - 6, day + 2))
            request = Request(url + "/v1/dashboard/week?bounds=" + bounds,
                              headers={"Authorization": f"Bearer {key}"})
            with urlopen(request, timeout=5) as response:
                weekly, = json.load(response)["projects"]
                assert sum(weekly["tracked_ms"]) == 30_000
                assert sum(weekly["human_supported_ms"]) == 0
            project_id = weekly["id"]
            moved = root / "Moved café project"
            project.rename(moved)
            move = Request(url + "/v1/dashboard/projects",
                           json.dumps({"project": project_id, "root": str(moved)}).encode(),
                           {"Origin": url, "Authorization": f"Bearer {key}", "Content-Type": "application/json"})
            with urlopen(move, timeout=5) as response:
                assert response.status == 200 and json.load(response) == {"label": "Fixture"}
            project = moved
            report = subprocess.check_output(command + ["report"], text=True, timeout=20)
            retained, = json.loads(report)["projects"]
            assert (retained["id"], retained["label"], retained["tracked_ms"]) == (project_id, "Fixture", 30_000)
            capture = Request(url + "/v1/dashboard/capture", b'{"paused":true}',
                              {"Origin": url, "Authorization": f"Bearer {key}", "Content-Type": "application/json"})
            with urlopen(capture, timeout=5) as response:
                assert json.load(response)["paused"] is True
            with urlopen(request, timeout=5) as response:
                assert json.load(response)["paused"] is True
            presence = Request(url + "/v1/presence", json.dumps({"file": str(project / "main.py")}).encode(),
                               {"Authorization": f"Bearer {editor_code}", "Content-Type": "application/json",
                                "X-Tandem-Focus": "0123456789abcdef" * 2})
            with urlopen(presence, timeout=5) as response:
                assert response.status == 201
            process.terminate()
            process.wait(timeout=10)
            process.stdout.close()

            tracking = command + ["tracking"]
            assert subprocess.check_output(tracking + ["status"], text=True, timeout=20).strip() == "Local tracking is paused."
            assert subprocess.check_output(tracking + ["resume"], text=True, timeout=20).strip() == "Local tracking is enabled."
            assert subprocess.check_output(tracking + ["pause"], text=True, timeout=20).strip() == "Local tracking is paused."
            hook = json.dumps({"workspace_roots": [str(project)], "generation_id": "fixture",
                               "hook_event_name": "beforeSubmitPrompt"})
            output = subprocess.check_output(command + ["hook", "cursor"], input=hook, text=True, timeout=20)
            assert json.loads(output) == {"continue": True}
            report = json.loads(subprocess.check_output(command + ["report"], text=True, timeout=20))
            assert report["projects"][0]["sources_observed"] == ["wakatime"]

            process = subprocess.Popen(command + ["serve", "--port", "0"], stdout=subprocess.PIPE, text=True)
            url, key = process.stdout.readline().strip().split()[-1].split("/#key=", 1)
            request = Request(url + "/v1/dashboard/week?bounds=" + bounds,
                              headers={"Authorization": f"Bearer {key}"})
            with urlopen(request, timeout=5) as response:
                weekly = json.load(response)
                assert weekly["paused"] is True
                assert sum(weekly["projects"][0]["tracked_ms"]) == 30_000
            capture = Request(url + "/v1/dashboard/capture", b'{"paused":false}',
                              {"Origin": url, "Authorization": f"Bearer {key}", "Content-Type": "application/json"})
            with urlopen(capture, timeout=5) as response:
                assert json.load(response)["paused"] is False
            with urlopen(request, timeout=5) as response:
                assert json.load(response)["paused"] is False
            subprocess.run(command + ["hook", "cursor"], input=hook, text=True, capture_output=True,
                           check=True, timeout=20)
            report = json.loads(subprocess.check_output(command + ["report"], text=True, timeout=20))
            assert report["projects"][0]["sources_observed"] == ["cursor", "wakatime"]
        finally:
            if process.poll() is None:
                process.terminate()
            process.wait(timeout=10)
            process.stdout.close()
        shutil.rmtree(root / "state")
        output = subprocess.check_output(command + ["hook", "cursor"], input=hook, text=True, timeout=20)
        assert json.loads(output) == {"continue": True}
        assert not (root / "state").exists()
    print("Packaged recorder, Unicode folder move, editor extension, offline tracking, and local removal passed")


if __name__ == "__main__":
    main()
