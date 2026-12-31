# SPDX-License-Identifier: AGPL-3.0-only
"""Linux smoke test with a disposable HOME, the real CLI and a loopback model.
Usage: python3 research/native-agent-replay.py target/debug/tandem <agent> /path/to/cli
OpenCode needs npm access to install its matching plugin library in the temporary HOME.
"""
import json
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path


class Model(BaseHTTPRequestHandler):
    def do_POST(self):
        request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        stream = request.get("stream")
        time.sleep(.25 if stream else 1.1)
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream" if stream else "application/json")
        self.end_headers()
        data = dict(id="fixture", object="chat.completion", model=request["model"],
                    created=int(time.time()), usage=dict(prompt_tokens=6, completion_tokens=5, total_tokens=11))
        reply = dict(role="assistant", content="reply-canary")
        if not stream:
            data["choices"] = [dict(index=0, message=reply, finish_reason="stop")]
            self.wfile.write(json.dumps(data).encode())
            return
        data["object"] += ".chunk"
        for delta, reason in [(reply, None), ({}, "stop")]:
            data["choices"] = [dict(index=0, delta=delta, finish_reason=reason)]
            self.wfile.write(f"data: {json.dumps(data)}\n\n".encode())
        self.wfile.write(b"data: [DONE]\n\n")


def replay(home, tandem, agent, program, endpoint):
    project = home / "repo"
    project.mkdir()
    tools = home / "bin"
    tools.mkdir()
    (tools / agent).symlink_to(program)
    env = dict(HOME=str(home), PATH=f"{tools}:/usr/local/bin:/usr/bin:/bin", TERM="dumb",
               TANDEM_HOME=str(home / "td"), DO_NOT_TRACK="1", TANDEM_NO_BROWSER="1",
               TANDEM_NO_LIMITS="1", XDG_CONFIG_HOME=str(home / ".config"),
               XDG_DATA_HOME=str(home / ".local/share"))

    def run(*args, cwd=project):
        return subprocess.run(args, cwd=cwd, env=env, check=True, timeout=100,
                              stdout=subprocess.PIPE, text=True).stdout

    run("git", "init", "-q")
    prompt = "prompt-canary"
    (home / ".config" / agent).mkdir(parents=True)
    if agent == "vibe":
        (home / ".vibe").mkdir()
        (home / ".vibe/config.toml").write_text(f'''active_model = "fixture"
enable_telemetry = false
enable_update_checks = false
[[providers]]
name = "local"
api_base = "{endpoint}"
api_style = "openai"
backend = "generic"
[[models]]
name = "test"
provider = "local"
alias = "fixture"
max_context_length = 64000
''')
        command = [program, "-p", prompt]
    elif agent == "crush":
        env["CRUSH_DISABLE_METRICS"] = "1"
        config = dict(options=dict(disable_provider_auto_update=True, disable_default_providers=True,
                                   disable_metrics=True),
                      models={k: dict(provider="local", model="test") for k in ["large", "small"]},
                      providers=dict(local=dict(id="local", name="Local", type="openai-compat",
                          base_url=endpoint, api_key="test", models=[dict(id="test", name="test",
                          context_window=64000, default_max_tokens=1200)])))
        (home / ".config/crush/crush.json").write_text(json.dumps(config))
        command = [program, "run", "--quiet", prompt]
    elif agent == "opencode":
        env.update(OPENCODE_DISABLE_AUTOUPDATE="1", OPENCODE_DISABLE_MODELS_FETCH="1",
                   OPENCODE_DISABLE_DEFAULT_PLUGINS="1")
        version = run(program, "--version").strip()
        if not version.startswith("1."):
            raise ValueError("This replay exercises the OpenCode v1 plugin")
        folder = home / ".config/opencode"
        run("npm", "install", "--no-audit", "--no-fund", "--ignore-scripts",
            f"@opencode-ai/plugin@{version}", cwd=folder)
        config = dict(enabled_providers=["loopback"], model="loopback/test", small_model="loopback/test",
                      provider=dict(loopback=dict(npm="@ai-sdk/openai-compatible", name="local",
                        options=dict(baseURL=endpoint, apiKey="test"),
                        models=dict(test=dict(name="test", limit=dict(context=64000, output=4096))))))
        (folder / "opencode.json").write_text(json.dumps(config))
        command = [program, "run", "--model", "loopback/test", prompt]
    elif agent == "aider":
        env.update(OPENAI_API_KEY="local", OPENAI_API_BASE=endpoint, AIDER_ANALYTICS="false",
                   LITELLM_LOCAL_MODEL_COST_MAP="True", AIDER_CHECK_UPDATE="false",
                   AIDER_SHOW_RELEASE_NOTES="false")
        command = [tandem, "aider", "--", "--no-check-update", "--no-show-release-notes",
                   "--no-auto-commits", "--model", "openai/gpt-4o-mini", "--message", prompt,
                   "--no-stream", "--yes", "--no-git"]
    else:
        raise ValueError("Choose aider, crush, vibe or opencode")
    try:
        if agent != "aider":
            run(tandem, "setup", "--offline", "--yes", "--only", agent, "--no-auto-connect")
        run(tandem, "add", project)
        output = run(*command)
        assert "reply-canary" in output, "The local model did not answer"
        time.sleep(.8)
        with sqlite3.connect(home / "td/state/recorder.sqlite3") as db:
            events = [json.loads(r[0]) for r in db.execute("SELECT body FROM events WHERE source=? ORDER BY rowid", (agent,))]
        assert [e["event_type"] for e in events] == ["agent.run.start", "agent.run.end"]
        assert events[0]["run_id"] == events[1]["run_id"]
        assert all(e["actor"] == "agent" for e in events)
        assert "canary" not in str(events)
        print(agent, "passed")
    finally:
        if agent != "aider":
            run(tandem, "uninstall", "--yes")


if __name__ == "__main__":
    binary, agent, program = sys.argv[1:]
    with tempfile.TemporaryDirectory(prefix="tandem-native-") as tmp, HTTPServer(("127.0.0.1", 0), Model) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        replay(Path(tmp), Path(binary).resolve(), agent, Path(program).resolve(),
               f"http://127.0.0.1:{server.server_port}/v1")
