# SPDX-License-Identifier: AGPL-3.0-only
"""`tandem setup`: copy the recorder somewhere stable, start it, and connect every supported tool found here.

It only adds entries it can later recognise and remove, backs up a file before the first change, never rewrites a
file it cannot parse, and never approves its own hooks in a harness that asks you to trust them.
"""

from contextlib import closing, suppress
import hmac
from http.client import HTTPConnection, HTTPException
import json
import os
from pathlib import Path
import re
import shlex
import shutil
import signal
import socket
import sqlite3
import subprocess
import sys
import time
from urllib.parse import urlsplit

import autostart
import tandem_core as tandem

SOURCE = tandem.ROOT
APP_FILES = ("LICENSE", "Tandem_Dashboard.html", "poc/tandem_core.py", "poc/tandem.py", "poc/tandem_setup.py",
             "poc/presence.py", "poc/autostart.py", "poc/checks.py", "poc/struggle.py", "poc/tandem_sync.py", "poc/dashboard.js", "poc/adapters/tandem.ts",
             "poc/adapters/opencode.js", "poc/adapters/amp.ts", "poc/vscode/tandem-recorder.vsix", "poc/tandem-idle.so")
OPTIONAL_FILES = {"LICENSE", "poc/vscode/tandem-recorder.vsix", "poc/tandem-idle.so"}
STATE_FILES = ("tandem.sqlite3", "tandem.sqlite3-wal", "tandem.sqlite3-shm", "tandem.sqlite3-journal",
               "dashboard.url", "editor.code", "recorder.pid", "recorder.log")
BACKUP_NAME = re.compile(r"\d{8}-\d{6}-")
OURS = "Managed by tandem setup"
INSTALLED = ".installed-by-tandem-setup"
BEGIN, END = "# tandem setup (begin)", "# tandem setup (end)"
EXTENSION_ID = "tandem.tandem-recorder"
EDITORS = (("code", "VS Code"), ("code-insiders", "VS Code Insiders"), ("codium", "VSCodium"),
           ("cursor", "Cursor editor"), ("windsurf", "Windsurf"), ("antigravity", "Antigravity"),
           ("trae", "Trae"), ("kiro", "Kiro"), ("positron", "Positron"))


class Manual(Exception):
    """Setup leaves the file alone and tells the person what to do instead."""


class Context:
    def __init__(self, state=None, also_wakatime=False):
        self.home = Path.home()
        self.data = tandem.default_home()
        self.state = Path(state).absolute() if state else tandem.default_state()
        self.frozen = bool(getattr(sys, "frozen", False))
        self.app = SOURCE if self.frozen else self.data / "app"
        self.python = sys.executable
        self.also_wakatime = also_wakatime
        self.port = tandem.DEFAULT_PORT
        self.token = ""
        self.backed_up = set()

    def folder(self, variable, *default):
        override = os.environ.get(variable) if variable else None
        return Path(override).expanduser() if override else self.home.joinpath(*default)

    def config_home(self):
        configured = Path(os.environ.get("XDG_CONFIG_HOME") or "")
        return configured if configured.is_absolute() else self.home / ".config"

    def hook_argv(self, source):
        # Through the small launcher, Python caches tandem_core.py's bytecode instead of compiling it on every hook.
        program = [self.python] if self.frozen else [self.python, "-E", "-s", str(self.app / "poc/tandem.py")]
        return [*program, "--state", str(self.state), "hook", source, "--managed"]

    def hook_command(self, source):
        argv = self.hook_argv(source)
        command = subprocess.list2cmdline(argv) if sys.platform == "win32" else shlex.join(argv)
        # Python exits 2 if the app is ever removed, and exit 2 blocks a prompt. So the command always succeeds.
        return command + " || exit 0"


def marker(source):
    return f"hook {source} --managed"


def short(ctx, path):
    try:
        return "~/" + Path(path).relative_to(ctx.home).as_posix()
    except ValueError:
        return str(path)


def read_text(path):
    try:
        return path.read_text(encoding="utf-8")
    except FileNotFoundError:
        return None


def write_text(ctx, path, text):
    """Back up once, then replace atomically. A symlinked dotfile stays a symlink and keeps its permissions."""
    target = path.resolve() if path.is_symlink() else path
    previous = read_text(target)
    if previous == text:
        return False
    mode = 0o600
    if previous is not None:
        mode = target.stat().st_mode & 0o777
        if target not in ctx.backed_up:
            folder = ctx.data / "backups"
            folder.mkdir(mode=0o700, parents=True, exist_ok=True)
            copy = folder / f"{time.strftime('%Y%m%d-%H%M%S')}-{target.parent.name.lstrip('.')}-{target.name}"
            tandem.write_private(copy, previous)
            ctx.backed_up.add(target)
    target.parent.mkdir(parents=True, exist_ok=True)
    tandem.write_private(target, text)
    os.chmod(target, mode)
    return True


class Tool:
    note = ""

    def __init__(self, name, label, commands=(), folders=()):
        self.name, self.label, self.commands, self.folders = name, label, commands, folders

    def detect(self, ctx):
        return any(shutil.which(command) for command in self.commands) or any(
            folder(ctx).is_dir() for folder in self.folders)


class JsonHooks(Tool):
    """Merges command hooks into a harness's JSON settings, touching only entries that carry our marker."""

    def __init__(self, name, label, path, events, handler=None, grouped=True, version=False, note="",
                 commands=(), folders=(), tool_events=()):
        super().__init__(name, label, commands, folders)
        self.path, self.events, self.grouped, self.version, self.note = path, events, grouped, version, note
        self.tool_events = tool_events
        self.handler = handler or (lambda command: {"type": "command", "command": command, "timeout": 10})

    def describe(self, ctx):
        return f"add hooks to {short(ctx, self.path(ctx))}"

    def load(self, ctx):
        text = read_text(self.path(ctx))
        if text is None or not text.strip():
            return {}, text
        try:
            data = json.loads(text)
        except ValueError:
            raise Manual(f"{short(ctx, self.path(ctx))} is not plain JSON, so it was left alone") from None
        hooks = data.get("hooks", {}) if isinstance(data, dict) else None
        if not isinstance(hooks, dict) or not all(isinstance(entries, list) for entries in hooks.values()):
            raise Manual(f"{short(ctx, self.path(ctx))} has an unexpected shape, so it was left alone")
        return data, text

    def ours(self, handler):
        return isinstance(handler, dict) and marker(self.name) in str(handler.get("command", ""))

    def strip(self, data):
        hooks = data.get("hooks", {})
        removed = False
        for event in list(hooks):
            kept = []
            for entry in hooks[event]:
                if self.grouped and isinstance(entry, dict) and isinstance(entry.get("hooks"), list):
                    handlers = [handler for handler in entry["hooks"] if not self.ours(handler)]
                    if len(handlers) != len(entry["hooks"]):
                        removed = True
                        if not handlers:
                            continue
                        entry = {**entry, "hooks": handlers}
                elif self.ours(entry):
                    removed = True
                    continue
                kept.append(entry)
            if kept:
                hooks[event] = kept
            elif hooks[event]:
                del hooks[event]
        if removed and not hooks:
            data.pop("hooks", None)
        return removed

    def installed(self, ctx):
        try:
            data, _ = self.load(ctx)
        except Manual:
            return False
        return self.strip(data)

    def save(self, ctx, data, previous):
        indent = re.search(r"^([ \t]+)\S", previous or "", re.MULTILINE)
        text = json.dumps(data, indent=indent.group(1) if indent else 2, ensure_ascii=False) + "\n"
        return write_text(ctx, self.path(ctx), text)

    def install(self, ctx):
        data, previous = self.load(ctx)
        before = json.dumps(data, sort_keys=True)
        self.strip(data)
        command = ctx.hook_command(self.name)
        hooks = data.setdefault("hooks", {})
        for event in self.events:
            handler = self.handler(command)
            hooks.setdefault(event, []).append({"hooks": [handler]} if self.grouped else handler)
        for event in self.tool_events:
            # Shell commands only, and in the background, so the agent never waits for Tandem.
            handler = {**self.handler(command), "async": True}
            hooks.setdefault(event, []).append({"matcher": "Bash", "hooks": [handler]})
        if self.version:
            data.setdefault("version", 1)
        if json.dumps(data, sort_keys=True) != before:
            self.save(ctx, data, previous)
        if data.get("disableAllHooks") is True:
            return f"{short(ctx, self.path(ctx))} turns off all hooks (disableAllHooks), so nothing reports until that changes."
        return self.note

    def uninstall(self, ctx):
        try:
            data, previous = self.load(ctx)
        except Manual:
            if marker(self.name) in (read_text(self.path(ctx)) or ""):
                raise
            return False
        if not self.strip(data):
            return False
        if set(data) <= {"version"}:
            self.path(ctx).unlink()
        else:
            self.save(ctx, data, previous)
        return True


class OwnedFile(Tool):
    """A plugin or hook file that belongs to Tandem from first byte to last."""

    def __init__(self, name, label, paths, render, note="", commands=(), folders=()):
        super().__init__(name, label, commands, folders)
        self.paths, self.render, self.note = paths, render, note

    def describe(self, ctx):
        return "add " + ", ".join(short(ctx, path) for path in self.paths(ctx))

    def installed(self, ctx):
        return any(OURS in (read_text(path) or "") for path in self.paths(ctx))

    def install(self, ctx):
        for path in self.paths(ctx):
            existing = read_text(path)
            if existing is not None and OURS not in existing:
                raise Manual(f"{short(ctx, path)} already exists and is not Tandem's, so it was left alone")
            write_text(ctx, path, self.render(ctx, self.name))
        return self.note

    def uninstall(self, ctx):
        removed = False
        for path in self.paths(ctx):
            if OURS in (read_text(path) or ""):
                path.unlink()
                removed = True
        return removed


def plugin(template):
    def render(ctx, source):
        text = (SOURCE / "poc/adapters" / template).read_text(encoding="utf-8")
        return text.replace("__TANDEM_COMMAND__", json.dumps(ctx.hook_argv(source)))

    return render


def copilot_hooks(ctx, source):
    handler = {"type": "command", "command": ctx.hook_command(source), "timeoutSec": 10}
    return json.dumps({"description": OURS, "version": 1,
                       "hooks": {event: [handler] for event in ("UserPromptSubmit", "Stop", "SessionEnd")}},
                      indent=2) + "\n"


def omp_extensions(ctx):
    root = ctx.home / os.environ.get("PI_CONFIG_DIR", ".omp")
    agents = [root / "agent", *sorted(path / "agent" for path in (root / "profiles").glob("*") if path.is_dir())]
    return [agent / "extensions" / "tandem.ts" for agent in agents]


class Hermes(Tool):
    """Hermes reads hooks from YAML. Without a YAML library, setup only appends its own marked block."""

    note = "Hermes asks you to allow each hook the first time it runs."

    def path(self, ctx):
        return ctx.folder("HERMES_HOME", ".hermes") / "config.yaml"

    def describe(self, ctx):
        return f"add hooks to {short(ctx, self.path(ctx))}"

    def block(self, ctx):
        argv = ctx.hook_argv(self.name)
        command = (subprocess.list2cmdline(argv) if sys.platform == "win32" else shlex.join(argv)).replace("'", "''")
        lines = [BEGIN, "hooks:"]
        for event in ("pre_llm_call", "post_llm_call", "on_session_end"):
            lines += [f"  {event}:", f"    - command: '{command}'", "      timeout: 10"]
        return "\n".join([*lines, END]) + "\n"

    def installed(self, ctx):
        return BEGIN in (read_text(self.path(ctx)) or "")

    def install(self, ctx):
        text = remove_blocks(read_text(self.path(ctx)) or "")
        if re.search(r"^hooks\s*:", text, re.MULTILINE):
            raise Manual(f"{short(ctx, self.path(ctx))} already has a hooks section; add these under it:\n"
                         + self.block(ctx))
        write_text(ctx, self.path(ctx), text + ("" if not text or text.endswith("\n") else "\n") + self.block(ctx))
        return self.note

    def uninstall(self, ctx):
        text = read_text(self.path(ctx))
        if text is None or BEGIN not in text:
            return False
        write_text(ctx, self.path(ctx), remove_blocks(text))
        return True


def remove_blocks(text):
    return re.sub(rf"^{re.escape(BEGIN)}\n.*?^{re.escape(END)}\n?", "", text, flags=re.MULTILINE | re.DOTALL)


class WakaTime(Tool):
    """Every WakaTime plugin (JetBrains, Vim, Neovim, Sublime, Zed, Emacs and more) reads this one file."""

    def detect(self, ctx):
        return True

    def path(self, ctx):
        override = os.environ.get("WAKATIME_HOME")
        if override:
            return Path(override).expanduser() / ".wakatime.cfg"
        standard, xdg = ctx.home / ".wakatime.cfg", ctx.config_home() / "wakatime/wakatime.cfg"
        return xdg if xdg.is_file() and not standard.exists() else standard

    def url(self, ctx):
        return f"http://127.0.0.1:{ctx.port}/api/v1"

    def describe(self, ctx):
        text = read_text(self.path(ctx))
        if text is None:
            return f"create {short(ctx, self.path(ctx))} so any WakaTime plugin reports to Tandem"
        if text.startswith(f"# {OURS}"):
            return f"update {short(ctx, self.path(ctx))}"
        if ctx.also_wakatime:
            return f"add Tandem as a second destination in {short(ctx, self.path(ctx))}"
        return f"leave your WakaTime or Hackatime settings in {short(ctx, self.path(ctx))} as they are"

    def installed(self, ctx):
        text = read_text(self.path(ctx)) or ""
        return text.startswith(f"# {OURS}") or BEGIN in text

    def install(self, ctx):
        text = read_text(self.path(ctx))
        if text is None or text.startswith(f"# {OURS}"):
            write_text(ctx, self.path(ctx), f"# {OURS}\n[settings]\napi_url = {self.url(ctx)}\n"
                       f"api_key = {ctx.token}\nsync_ai_disabled = true\n")
            return "Install any WakaTime editor plugin and it reports to Tandem."
        if not ctx.also_wakatime and BEGIN not in text:
            raise Manual("kept as it is, so WakaTime or Hackatime keeps working. To also send editor activity to "
                         "Tandem, run setup with --also-wakatime (VS Code does not need it)")
        text = remove_blocks(text)
        entry = f".* = {self.url(ctx)}|{ctx.token}"
        section = re.search(r"^\[api_urls\][ \t]*\n", text, re.MULTILINE)
        if section:
            body = re.split(r"^\[", text[section.end():], maxsplit=1, flags=re.MULTILINE)[0]
            if re.search(r"^\s*\.\*\s*=", body, re.MULTILINE):
                raise Manual("your [api_urls] section already sends everything somewhere else, so it was left alone")
            text = text[:section.end()] + f"{BEGIN}\n{entry}\n{END}\n" + text[section.end():]
        else:
            text += ("" if text.endswith("\n") else "\n") + f"{BEGIN}\n[api_urls]\n{entry}\n{END}\n"
        write_text(ctx, self.path(ctx), text)
        # wakatime-cli sends to destinations one at a time and stops at the first failure.
        return "While the Tandem recorder is stopped, WakaTime holds back your other uploads until it runs again."

    def uninstall(self, ctx):
        text = read_text(self.path(ctx))
        if text is None:
            return False
        if text.startswith(f"# {OURS}"):
            self.path(ctx).unlink()
            return True
        if BEGIN not in text:
            return False
        write_text(ctx, self.path(ctx), remove_blocks(text))
        return True


class VSCodeFamily(Tool):
    def __init__(self, command, label):
        super().__init__(command, label, commands=(command,))

    def describe(self, ctx):
        return "install the Tandem extension, which connects by itself"

    def run_cli(self, *arguments):
        executable = shutil.which(self.name)
        if executable is None:
            raise Manual(f"the {self.name} command is not on your PATH")
        done = subprocess.run([executable, *arguments], capture_output=True, text=True, timeout=180)
        if done.returncode:
            raise OSError((done.stderr or done.stdout).strip().splitlines()[-1:] or "the editor command failed")
        return done.stdout

    def installed(self, ctx):
        try:
            return EXTENSION_ID in self.run_cli("--list-extensions").lower().split()
        except (Manual, OSError, subprocess.SubprocessError):
            return False

    def install(self, ctx):
        package = ctx.app / "poc/vscode/tandem-recorder.vsix"
        if not package.is_file():
            raise Manual("this copy has no packaged extension; build it with the step in .github/workflows/build.yml")
        self.run_cli("--install-extension", str(package), "--force")
        return ""

    def uninstall(self, ctx):
        if not self.installed(ctx):
            return False
        self.run_cli("--uninstall-extension", EXTENSION_ID)
        return True


def tools():
    def in_home(*parts):
        return lambda ctx: ctx.home.joinpath(*parts)

    claude_events = ("UserPromptSubmit", "Stop", "SessionEnd")
    opencode_dir = (lambda ctx: Path(os.environ["OPENCODE_CONFIG_DIR"]) if os.environ.get("OPENCODE_CONFIG_DIR")
                    else ctx.config_home() / "opencode")
    return [
        JsonHooks("claude", "Claude Code (also in T3 Code)", lambda ctx: ctx.folder("CLAUDE_CONFIG_DIR", ".claude")
                  / "settings.json", claude_events, commands=("claude",), folders=(in_home(".claude"),),
                  note="Restart open Claude Code sessions so they pick up the hooks.",
                  tool_events=tandem.TOOL_EVENTS),
        JsonHooks("codex", "Codex (also in T3 Code)", lambda ctx: ctx.folder("CODEX_HOME", ".codex") / "hooks.json",
                  ("UserPromptSubmit", "Stop", "SessionEnd", "Interrupt"), commands=("codex",),
                  # Codex caps SessionEnd and Interrupt hooks at 3 seconds and warns about anything longer.
                  handler=lambda command: {"type": "command", "command": command, "timeout": 3},
                  folders=(in_home(".codex"),),
                  note="One step left: open Codex, run /hooks and approve the Tandem hooks. Codex skips new hooks "
                       "until you do."),
        OwnedFile("omp", "oh-my-pi (omp)", omp_extensions, plugin("tandem.ts"), commands=("omp",),
                  folders=(in_home(".omp"),)),
        OwnedFile("pi", "pi", lambda ctx: [ctx.folder("PI_CODING_AGENT_DIR", ".pi", "agent") / "extensions/tandem.ts"],
                  plugin("tandem.ts"), commands=("pi",), folders=(in_home(".pi", "agent"),)),
        OwnedFile("opencode", "opencode", lambda ctx: [opencode_dir(ctx) / "plugins/tandem.js"],
                  plugin("opencode.js"), commands=("opencode",),
                  folders=(opencode_dir, in_home(".opencode")),
                  note="Before loading any plugin, opencode downloads its plugin library from npm. Offline, each start "
                       "can wait about a minute for that."),
        OwnedFile("copilot", "GitHub Copilot CLI", lambda ctx: [ctx.folder("COPILOT_HOME", ".copilot")
                  / "hooks/tandem.json"], copilot_hooks, commands=("copilot",), folders=(in_home(".copilot"),)),
        JsonHooks("cursor", "Cursor agent", lambda ctx: ctx.home / ".cursor/hooks.json",
                  ("beforeSubmitPrompt", "stop"), handler=lambda command: {"command": command}, grouped=False,
                  version=True, commands=("cursor-agent", "cursor"), folders=(in_home(".cursor"),)),
        JsonHooks("gemini", "Gemini CLI", lambda ctx: ctx.home / ".gemini/settings.json",
                  ("BeforeAgent", "AfterAgent", "SessionEnd"), commands=("gemini",),
                  handler=lambda command: {"name": "tandem", "type": "command", "command": command,
                                           "timeout": 10_000}),
        JsonHooks("droid", "Factory Droid (untested)", lambda ctx: ctx.home / ".factory/settings.json",
                  claude_events, commands=("droid",), folders=(in_home(".factory"),)),
        JsonHooks("qwen", "Qwen Code (untested)", lambda ctx: ctx.home / ".qwen/settings.json", claude_events,
                  commands=("qwen",), folders=(in_home(".qwen"),)),
        OwnedFile("kilo", "Kilo CLI (untested)", lambda ctx: [ctx.config_home() / "kilo/plugin/tandem.js"],
                  plugin("opencode.js"), commands=("kilo", "kilocode"),
                  folders=(lambda ctx: ctx.config_home() / "kilo",)),
        OwnedFile("amp", "Amp (untested)", lambda ctx: [ctx.config_home() / "amp/plugins/tandem.ts"],
                  plugin("amp.ts"), commands=("amp",), folders=(lambda ctx: ctx.config_home() / "amp",)),
        Hermes("hermes", "Hermes Agent", commands=("hermes",)),
        *(VSCodeFamily(command, label) for command, label in EDITORS),
        WakaTime("wakatime", "Other editors, through WakaTime plugins"),
    ]


# --- the recorder itself ---

def recorder_alive(ctx):
    try:
        link = (ctx.state / "dashboard.url").read_text(encoding="ascii")
        with closing(tandem.connect(ctx.state)) as db:
            token, _ = tandem.settings(db)
        editor = hmac.digest(token.encode(), b"tandem-editor-v1", "sha256").hex()
        connection = HTTPConnection("127.0.0.1", urlsplit(link).port or 80, timeout=1)
        try:
            connection.request("GET", tandem.EDITOR_ACTIVITY, headers={"Authorization": f"Bearer {editor}"})
            return connection.getresponse().status == 200
        finally:
            connection.close()
    except (OSError, ValueError, HTTPException, sqlite3.Error, TypeError):
        return False


def stop_recorder(ctx):
    """Stops only a recorder that proves it serves this journal."""
    if not recorder_alive(ctx):
        return True
    try:
        os.kill(int((ctx.state / "recorder.pid").read_text(encoding="ascii")), signal.SIGTERM)
    except (OSError, ValueError):
        return False
    for _ in range(50):
        if not recorder_alive(ctx):
            return True
        time.sleep(0.1)
    return False


def start_recorder(ctx):
    program = [ctx.python] if ctx.frozen else [ctx.python, "-E", "-s", str(ctx.app / "poc/tandem.py")]
    options = ({"creationflags": 0x00000008 | 0x00000200} if sys.platform == "win32" else {"start_new_session": True})
    log = os.open(ctx.state / "recorder.log", os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    try:
        subprocess.Popen([*program, "--state", str(ctx.state), "serve", "--quiet"], stdin=subprocess.DEVNULL,
                         stdout=subprocess.DEVNULL, stderr=log, **options)
    finally:
        os.close(log)
    for _ in range(80):
        if recorder_alive(ctx):
            return True
        time.sleep(0.1)
    return False


def free_port(preferred):
    for port in [preferred, *range(tandem.DEFAULT_PORT, tandem.DEFAULT_PORT + 20)]:
        with socket.socket() as probe:
            try:
                probe.bind(("127.0.0.1", port))
            except OSError:
                continue
            return port
    raise OSError("no free local port between 8765 and 8784")


def install_app(ctx):
    if ctx.frozen or ctx.app.resolve() == SOURCE.resolve():
        return
    for relative in APP_FILES:
        source, target = SOURCE / relative, ctx.app / relative
        if not source.is_file():
            if relative in OPTIONAL_FILES:
                continue
            raise OSError(f"missing {relative}; run setup from a complete copy of Tandem")
        target.parent.mkdir(parents=True, exist_ok=True)
        temporary = target.with_name(target.name + ".new")
        shutil.copy2(source, temporary)
        os.replace(temporary, target)
    tandem.write_private(ctx.app / INSTALLED, f"{OURS}\n")


def prune(root, *folders):
    for folder in folders:
        with suppress(OSError):  # only empty folders go
            (root / folder).rmdir()


def remove_app(ctx):
    """Deletes exactly the files setup copied. TANDEM_HOME can point anywhere, so no folder is removed whole."""
    # Only a folder setup copied into carries the marker, so a source checkout is never touched.
    if not (ctx.app / INSTALLED).is_file():
        return
    (ctx.app / INSTALLED).unlink()
    for relative in APP_FILES:
        for path in (ctx.app / relative, ctx.app / (relative + ".new")):
            path.unlink(missing_ok=True)
    modules = {Path(relative).stem for relative in APP_FILES if relative.endswith(".py")}
    for compiled in (ctx.app / "poc/__pycache__").glob("*.pyc"):
        if compiled.name.split(".")[0] in modules:
            compiled.unlink()
    prune(ctx.app, "poc/__pycache__", "poc/adapters", "poc/vscode", "poc", ".")


def purge_data(ctx):
    for name in STATE_FILES:
        (ctx.state / name).unlink(missing_ok=True)
    for copy in (ctx.data / "backups").glob("*"):
        if copy.is_file() and BACKUP_NAME.match(copy.name):
            copy.unlink()
    prune(ctx.data, "backups")
    prune(ctx.state, ".")
    prune(ctx.data, ".")


def launcher(ctx):
    """A `tandem` command in ~/.local/bin, when that folder is on PATH and nothing else owns the name."""
    folder = ctx.home / ".local/bin"
    if ctx.frozen or sys.platform == "win32" or str(folder) not in os.environ.get("PATH", "").split(os.pathsep):
        return None
    path = folder / "tandem"
    existing = read_text(path) if path.is_file() else None
    return path if existing is None and not path.exists() or existing and OURS in existing else None


def selected(ctx, args):
    only = {name for name in (args.only or "").split(",") if name}
    skip = {name for name in (args.skip or "").split(",") if name}
    known = {tool.name for tool in tools()}
    if (only | skip) - known:
        raise ValueError(f"unknown tool name; choose from {', '.join(sorted(known))}")
    return [tool for tool in tools() if tool.detect(ctx) and tool.name not in skip and (not only or tool.name in only)]


def confirmed(args, question):
    if args.yes:
        return True
    if not sys.stdin.isatty():
        print("Run again with --yes to apply these changes without a prompt.")
        return False
    return input(f"\n{question} [Y/n] ").strip().lower() in ("", "y", "yes")


def setup(ctx, args):
    found = selected(ctx, args)
    print("Tandem setup\n")
    print(f"  recorder   copy to {short(ctx, ctx.app)}, start it now and at every sign-in")
    print(f"  journal    {short(ctx, ctx.state)} (stays on this computer)")
    print("  projects   " + ("only folders you add" if args.no_auto_projects else
                             "git projects appear by themselves the first time a tool reports from them"))
    print("\nFound on this computer:")
    for tool in found:
        print(f"  {tool.label:40} {tool.describe(ctx)}")
    if args.dry_run:
        print("\nDry run: nothing was changed.")
        return 0
    if not confirmed(args, "Go ahead?"):
        return 1

    install_app(ctx)
    ctx.data.mkdir(mode=0o700, parents=True, exist_ok=True)
    if not (ctx.state / "tandem.sqlite3").exists():
        tandem.initialize(ctx.state, [])
    # A running recorder keeps its port; stop it so the new copy takes over.
    was_running = recorder_alive(ctx)
    if was_running and not stop_recorder(ctx):
        print("\n  An older recorder is still running. Stop it, then run setup again.")
        return 1
    with closing(tandem.connect(ctx.state)) as db, db:
        ctx.token, _ = tandem.settings(db)
        ctx.port = free_port(int(tandem.preference(db, "port", str(tandem.DEFAULT_PORT))))
        tandem.set_preference(db, "port", str(ctx.port))
        tandem.set_preference(db, "auto_projects", "off" if args.no_auto_projects else "on")
        tandem.set_preference(db, "presence_check", "off" if args.remote else "on")

    print()
    next_steps = []
    for tool in found:
        try:
            note = tool.install(ctx)
        except Manual as reason:
            print(f"  [skipped] {tool.label}: {reason}")
        except (OSError, subprocess.SubprocessError, UnicodeError) as error:
            print(f"  [failed]  {tool.label}: {error}")
        else:
            print(f"  [ok]      {tool.label}")
            if note:
                next_steps.append(f"{tool.label}: {note}")
    command = launcher(ctx)
    if command:
        argv = [ctx.python, "-E", "-s", str(ctx.app / "poc/tandem.py")]
        write_text(ctx, command, f"#!/bin/sh\n# {OURS}\nexec {shlex.join(argv)} \"$@\"\n")
        os.chmod(command, 0o755)
    try:
        autostart.configure(ctx.state, ctx.app / "poc/tandem.py", True)
    except (OSError, ValueError) as error:
        print(f"  [failed]  start at sign-in: {error}")

    if not start_recorder(ctx):
        print(f"\nThe recorder did not start. See {short(ctx, ctx.state / 'recorder.log')}.")
        return 1
    if next_steps:
        print("\nWorth knowing:")
        for step in next_steps:
            print(f"  - {step}")
    print("\nDone. Open a git project and work as usual; time shows up on your dashboard:")
    print(f"  {(ctx.state / 'dashboard.url').read_text(encoding='ascii')}")
    print(f"Check connections any time with: {'tandem doctor' if command else 'python poc/tandem.py doctor'}")
    return 0


def uninstall(ctx, args):
    print("This removes Tandem's hooks, plugins, editor extension and sign-in entry, and stops the recorder.")
    if args.purge_data:
        print(f"It also deletes your journal and backups in {short(ctx, ctx.data)}.")
    if not confirmed(args, "Remove Tandem?"):
        return 1
    failures = 0
    for tool in tools():
        try:
            if tool.uninstall(ctx):
                print(f"  [removed] {tool.label}")
        except (Manual, OSError, subprocess.SubprocessError, UnicodeError) as error:
            failures += 1
            print(f"  [failed]  {tool.label}: {error}")
    command = ctx.home / ".local/bin/tandem"
    if command.is_file() and OURS in (read_text(command) or ""):
        command.unlink()
    try:
        autostart.configure(ctx.state, ctx.app / "poc/tandem.py", False)
    except (OSError, ValueError) as error:
        failures += 1
        print(f"  [failed]  sign-in entry: {error}")
    if not stop_recorder(ctx):
        failures += 1
        print("  [failed]  the recorder is still running")
    # Usually this command runs from the copy it removes, which is fine once everything is imported.
    if not failures:
        remove_app(ctx)
    if args.purge_data and not failures:
        purge_data(ctx)
        print("  [removed] journal and backups")
    elif not args.purge_data:
        print(f"\nYour journal is kept in {short(ctx, ctx.state)}. Use --purge-data to delete it.")
    return 1 if failures else 0


def ago(milliseconds):
    seconds = max(0, tandem.now_ms() - milliseconds) // 1000
    if seconds < 90:
        return "just now"
    if seconds < 5400:
        return f"{seconds // 60} min ago"
    if seconds < 172_800:
        return f"{seconds // 3600} h ago"
    return f"{seconds // 86_400} days ago"


def doctor(ctx):
    alive = recorder_alive(ctx)
    print("Tandem doctor\n")
    print(f"  recorder   {'running' if alive else 'not running: run setup again, or `tandem serve`'}")
    if alive:
        print(f"  dashboard  {(ctx.state / 'dashboard.url').read_text(encoding='ascii')}")
    seen, projects = {}, []
    try:
        with closing(tandem.connect(ctx.state)) as db:
            seen = dict(db.execute("SELECT source, max(received_ms) FROM events GROUP BY source"))
            _, projects = tandem.settings(db)
    except (sqlite3.Error, TypeError):
        print("  journal    not set up yet: run setup")
    print(f"  projects   {len(projects)} tracked\n")
    for tool in tools():
        if not tool.detect(ctx):
            continue
        source = "vscode" if isinstance(tool, VSCodeFamily) else tool.name
        last = f"last report {ago(seen[source])}" if source in seen else "no reports yet"
        state = "connected" if tool.installed(ctx) else "not connected"
        print(f"  {tool.label:40} {state:14} {last}")
    return 0 if alive else 1


def run(args):
    ctx = Context(args.state, also_wakatime=getattr(args, "also_wakatime", False))
    try:
        if args.command == "setup":
            return setup(ctx, args)
        if args.command == "uninstall":
            return uninstall(ctx, args)
        return doctor(ctx)
    except (KeyboardInterrupt, EOFError):
        print("\nStopped.")
        return 1
    except (ValueError, OSError, sqlite3.Error) as error:
        print(f"Tandem {args.command} failed: {error}", file=sys.stderr)
        return 1
