# SPDX-License-Identifier: AGPL-3.0-only
"""Linux smoke test with a disposable HOME, the real CLI and a loopback model.
Usage: python3 research/native-agent-replay.py target/debug/tandem <agent> /path/to/cli
OpenCode v1 needs npm access for its matching plugin library. DSH requires a
compatible Node on PATH. For Pi Durable pass the path to node and set
PI_DURABLE_MODULES to the directory containing @earendil-works/pi-durable.
For acp pass OpenCode v1. For mcp pass mcp-server-filesystem.
"""
import asyncio
import json
import os
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path


class Model(BaseHTTPRequestHandler):
    def handle(self):
        try:
            super().handle()
        except (BrokenPipeError, ConnectionResetError):
            # A CLI can cancel auxiliary requests after the main turn.
            pass

    def do_GET(self):
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        if self.path == "/v1/model/info":
            # Junie discovers available LiteLLM models before selecting one.
            result = dict(data=[dict(model_name="gpt-5.5", litellm_params=dict(model="openai/gpt-5.5"),
                          model_info=dict(id="test", mode="chat", max_input_tokens=120000, max_output_tokens=8192))])
        else:
            result = dict(object="list", data=[dict(id=model, object="model", owned_by="local", created=1)
                          for model in ("gpt-4o", "gpt-4.1", "grok-4.3", "test")])
        self.wfile.write(json.dumps(result).encode())

    def events(self, parts):
        for part in parts:
            self.wfile.write(f"event: {part['type']}\ndata: {json.dumps(part)}\n\n".encode())

    def do_POST(self):
        request = json.loads(self.rfile.read(int(self.headers.get("Content-Length", 0))) or b"{}")
        stream = request.get("stream")
        time.sleep(.25 if stream else 1.1)
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream" if stream else "application/json")
        self.end_headers()
        text = "reply-canary"
        model = request.get("model", "test")
        if self.path.endswith("/messages"):
            message = dict(id="msg_01", type="message", role="assistant", model=model, content=[],
                           stop_reason=None, stop_sequence=None, usage=dict(input_tokens=6, output_tokens=0))
            return self.events([
                dict(type="message_start", message=message),
                dict(type="content_block_start", index=0, content_block=dict(type="text", text="")),
                dict(type="content_block_delta", index=0, delta=dict(type="text_delta", text=text)),
                dict(type="content_block_stop", index=0),
                dict(type="message_delta", delta=dict(stop_reason="end_turn", stop_sequence=None),
                     usage=dict(output_tokens=5)),
                dict(type="message_stop"),
            ])
        if self.path.endswith("/responses"):
            message = dict(id="msg_01", type="message", role="assistant", status="completed",
                           content=[dict(type="output_text", text=text, annotations=[])])
            response = dict(id="resp_01", object="response", model=model, status="completed",
                            created_at=int(time.time()), output=[message],
                            usage=dict(input_tokens=6, output_tokens=5, total_tokens=11))
            return self.events([
                dict(type="response.created", response={**response, "output": [], "status": "in_progress"}),
                dict(type="response.output_item.added", output_index=0,
                     item={**message, "content": [], "status": "in_progress"}),
                dict(type="response.content_part.added", output_index=0, item_id="msg_01", content_index=0,
                     part=dict(type="output_text", text="", annotations=[])),
                dict(type="response.output_text.delta", output_index=0, item_id="msg_01", content_index=0, delta=text),
                dict(type="response.output_item.done", output_index=0, item=message),
                dict(type="response.completed", response=response),
            ])
        data = dict(id="fixture", object="chat.completion", model=model,
                    created=int(time.time()), usage=dict(prompt_tokens=6, completion_tokens=5, total_tokens=11))
        reply = dict(role="assistant", content=text)
        if not stream:
            if any(t.get("function", {}).get("name") == "submit" for t in request.get("tools", [])):
                # Junie requires an explicit final submit action.
                reply["tool_calls"] = [dict(id="call_1", type="function", function=dict(
                    name="submit", arguments=json.dumps(dict(solution_summary=text))))]
            data["choices"] = [dict(index=0, message=reply,
                                    finish_reason="tool_calls" if "tool_calls" in reply else "stop")]
            self.wfile.write(json.dumps(data).encode())
            return
        data["object"] += ".chunk"
        for delta, reason in [(reply, None), ({}, "stop")]:
            data["choices"] = [dict(index=0, delta=delta, finish_reason=reason)]
            self.wfile.write(f"data: {json.dumps(data)}\n\n".encode())
        self.wfile.write(b"data: [DONE]\n\n")


async def relay(tandem, agent, program, project, env):
    """Drive one real stdio peer through the recorder without installing a native plugin."""
    if agent == "acp":
        command = [tandem, "acp", "--", program, "acp"]
    else:
        sample = project / "sample.txt"
        sample.write_text("reply-canary")
        command = [tandem, "mcp", "--project", project, "--", program, project]
    proc = await asyncio.create_subprocess_exec(*command, cwd=project, env=env,
                                                stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE)
    replies = []

    async def call(seq, method, **params):
        msg = dict(jsonrpc="2.0", method=method, params=params)
        if seq is not None:
            msg["id"] = seq
        proc.stdin.write((json.dumps(msg) + "\n").encode())
        await proc.stdin.drain()
        if seq is None:
            return
        while True:
            line = await proc.stdout.readline()
            assert line, f"Peer closed during {method}"
            reply = json.loads(line)
            replies.append(reply)
            if reply.get("id") == seq and "method" not in reply:
                assert "result" in reply, reply
                return reply["result"]

    try:
        if agent == "acp":
            init = await call(1, "initialize", protocolVersion=1, clientCapabilities={})
            assert init["protocolVersion"] == 1
            session = await call(2, "session/new", cwd=str(project), mcpServers=[])
            result = await call(3, "session/prompt", sessionId=session["sessionId"],
                                prompt=[dict(type="text", text="prompt-canary")])
            assert result["stopReason"] == "end_turn"
        else:
            await call(1, "initialize", protocolVersion="2025-11-25", capabilities={},
                       clientInfo=dict(name="test", version="1.0.0"))
            await call(None, "notifications/initialized")
            tools = await call(2, "tools/list")
            assert any(tool["name"] == "read_text_file" for tool in tools["tools"])
            result = await call(3, "tools/call", name="read_text_file", arguments=dict(path=str(sample)))
            assert not result.get("isError")
        return json.dumps(replies)
    finally:
        proc.stdin.close()
        try:
            await asyncio.wait_for(proc.wait(), timeout=8)
        except asyncio.TimeoutError:
            proc.kill()
            await proc.wait()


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

    def run(*args, cwd=project, stdin=""):
        return subprocess.run(args, cwd=cwd, env=env, check=True, timeout=100,
                              stdout=subprocess.PIPE, input=stdin, text=True).stdout

    run("git", "init", "-q")
    prompt = "prompt-canary"
    (home / ".config" / agent).mkdir(parents=True)
    def config(path, value):
        path = home / path
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(value))

    command = [program, "-p", prompt]
    if agent == "droid":
        config(".factory/settings.json", dict(customModels=[dict(model="gpt-4o", displayName="Fixture",
               baseUrl=endpoint, apiKey="test", provider="generic-chat-completion-api", maxOutputTokens=2048)]))
        command = [program, "exec", "-m", "custom:Fixture-0", prompt]
    elif agent == "copilot":
        env.update(COPILOT_PROVIDER_BASE_URL=endpoint, COPILOT_PROVIDER_TYPE="openai", COPILOT_PROVIDER_API_KEY="test",
                   COPILOT_MODEL="gpt-4.1", COPILOT_HOME=str(home / ".copilot"))
        command += ["--model", "gpt-4.1", "--no-auto-update", "--disable-builtin-mcps"]
    elif agent == "grok":
        env.update(XAI_API_KEY="test", GROK_XAI_API_BASE_URL=endpoint, GROK_MODELS_BASE_URL=endpoint)
        command = [program, "--single", prompt, "--model", "grok-4.3"]
    elif agent == "junie":
        env["JAVA_TOOL_OPTIONS"] = f"-Duser.home={home}"
        command = [program, "--share-anonymous-statistics=false", "--provider=litellm",
                   "--litellm-url=" + endpoint.removesuffix("/v1"), "--litellm-api-key=test", "--model=gpt-5.5", prompt]
    elif agent == "dsh":
        (tools / "node").symlink_to(shutil.which("node"))
        env.update(DEEPSEEK_BASE_URL=endpoint.removesuffix("/v1"), DEEPSEEK_API_KEY="test",
                   DSH_HOME=str(home / ".dsh"), OTEL_SDK_DISABLED="true")
        (home / ".dsh").mkdir()
        command = [program, "headless", prompt]
    elif agent == "hermes":
        env.update(HERMES_HOME=str(home / ".hermes"), OPENAI_BASE_URL=endpoint, OPENAI_API_KEY="test",
                   HERMES_INFERENCE_PROVIDER="custom", HERMES_INFERENCE_BASE_URL=endpoint, HERMES_ACCEPT_HOOKS="1")
        (home / ".hermes").mkdir()
        (home / ".hermes/config.yaml").write_text(
            f"model:\n  default: gpt-4o\n  provider: custom\n  base_url: {endpoint}\n  api_key: test\n")
        command = [program, "--provider", "custom", "-m", "gpt-4o", "-z", prompt]
    elif agent == "fx":
        provider = dict(protocol="openai-chat-completions", base_url=endpoint, auth=dict(type="none"),
                        model_metadata=dict(test=dict(context_window=32768, max_output_tokens=2048, supports_tool_use=True)))
        config(".fx/settings.json", dict(experimental=dict(hooks=True), providers=dict(loopback=provider)))
        command = [program, "ask", "--provider", "loopback", "--model", "test", "--timeout", "15", prompt]
    elif agent == "pi-durable":
        env.update(OPENAI_API_KEY="test", LOCAL_URL=endpoint, TANDEM_BIN=str(tandem))
        (project / "node_modules").symlink_to(Path(os.environ["PI_DURABLE_MODULES"]).resolve())
        shutil.copy(Path(__file__).with_name("pi-durable-replay.mjs"), project / "replay.mjs")
        command = [program, "replay.mjs"]
    elif agent == "vibe":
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
    elif agent in ("opencode", "opencode2", "kilo", "acp"):
        env.update(OPENCODE_DISABLE_AUTOUPDATE="1", OPENCODE_DISABLE_MODELS_FETCH="1",
                   OPENCODE_DISABLE_DEFAULT_PLUGINS="1", KILO_DISABLE_AUTOUPDATE="1",
                   KILO_DISABLE_MODELS_FETCH="1", KILO_DISABLE_DEFAULT_PLUGINS="1")
        if agent == "opencode":
            version = run(program, "--version").strip()
            if not version.startswith("1."):
                raise ValueError("Use opencode2 for the v2 plugin")
            run("npm", "install", "--prefix", home / ".config/opencode", "--no-audit", "--no-fund",
                "--ignore-scripts", f"@opencode-ai/plugin@{version}")
        models = dict(test=dict(name="test", limit=dict(context=64000, output=4096)))
        options = dict(baseURL=endpoint, apiKey="test")
        if agent == "opencode2":
            provider = dict(package="aisdk:@ai-sdk/openai-compatible", settings=options, models=models)
            config(".config/opencode/opencode.json", dict(providers=dict(loopback=provider)))
        else:
            provider = dict(npm="@ai-sdk/openai-compatible", name="local", options=options, models=models)
            name = "opencode" if agent == "acp" else agent
            config(f".config/{name}/{name}.json", dict(enabled_providers=["loopback"], model="loopback/test",
                   small_model="loopback/test", provider=dict(loopback=provider)))
        command = [program, "run", "--model", "loopback/test", prompt]
    elif agent == "aider":
        env.update(OPENAI_API_KEY="local", OPENAI_API_BASE=endpoint, AIDER_ANALYTICS="false",
                   LITELLM_LOCAL_MODEL_COST_MAP="True", AIDER_CHECK_UPDATE="false",
                   AIDER_SHOW_RELEASE_NOTES="false")
        command = [tandem, "aider", "--", "--no-check-update", "--no-show-release-notes",
                   "--no-auto-commits", "--model", "openai/gpt-4o-mini", "--message", prompt,
                   "--no-stream", "--yes", "--no-git"]
    elif agent != "mcp":
        raise ValueError(f"No fixture for {agent}")
    setup = agent not in ("acp", "mcp", "aider", "pi-durable")
    try:
        if agent == "pi-durable":
            run(tandem, "connect", agent)
        elif setup:
            run(tandem, "setup", "--offline", "--yes", "--only", agent, "--no-auto-connect")
        run(tandem, "add", project)
        if agent == "fx":
            run(program, "hook", "trust", stdin="yes\ny\n")
        if agent in ("acp", "mcp"):
            output = asyncio.run(asyncio.wait_for(relay(tandem, agent, program, project, env), timeout=60))
        else:
            output = run(*command)
        assert "reply-canary" in output, "The local model did not answer"
        time.sleep(.8)
        source = {"opencode2": "opencode", "acp": "acp-v1"}.get(agent, agent)
        with sqlite3.connect(home / "td/state/recorder.sqlite3") as db:
            events = [json.loads(r[0]) for r in db.execute(
                "SELECT body FROM events WHERE source != 'recorder' ORDER BY rowid")]
        assert events, f"No {source} events reached the journal"
        assert "canary" not in str(events)
        assert all(e["source_id"] == source for e in events), events
        if agent in ("droid", "copilot", "grok", "fx"):
            assert events[0]["event_type"] == "human.prompt.submit"
            events = events[1:]
        assert [e["event_type"] for e in events] == ["agent.run.start", "agent.run.end"], events
        assert events[0]["run_id"] and events[0]["run_id"] == events[1]["run_id"]
        assert events[0]["project_id"] == events[1]["project_id"]
        assert all(e["actor"] == "agent" for e in events)
        assert events[1]["payload"]["status"] == "completed", events[1]["payload"]
        print(agent, "passed")
    finally:
        if agent == "pi-durable":
            run(tandem, "disconnect", agent)
        elif setup:
            run(tandem, "uninstall", "--yes")


if __name__ == "__main__":
    binary, agent, program = sys.argv[1:]
    with tempfile.TemporaryDirectory(prefix="tandem-native-") as tmp, ThreadingHTTPServer(("127.0.0.1", 0), Model) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        replay(Path(tmp), Path(binary).resolve(), agent, Path(program).resolve(),
               f"http://127.0.0.1:{server.server_port}/v1")
