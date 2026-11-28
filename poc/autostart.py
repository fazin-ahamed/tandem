# SPDX-License-Identifier: AGPL-3.0-only
"""Install a per-user login entry only on explicit request."""

import os
from pathlib import Path
import plistlib
import subprocess
import sys
from tempfile import NamedTemporaryFile


def configure(state, script, enabled):
    command = [sys.executable]
    if not getattr(sys, "frozen", False):
        command.append(str(script))
    command.extend(("--state", str(state.resolve()), "serve", "--quiet"))
    if sys.platform == "win32":
        import winreg

        path = r"Software\Microsoft\Windows\CurrentVersion\Run"
        with winreg.CreateKeyEx(winreg.HKEY_CURRENT_USER, path, 0, winreg.KEY_SET_VALUE) as key:
            if enabled:
                winreg.SetValueEx(key, "Tandem", 0, winreg.REG_SZ, subprocess.list2cmdline(command))
            else:
                try:
                    winreg.DeleteValue(key, "Tandem")
                except FileNotFoundError:
                    pass
        return
    if sys.platform == "darwin":
        path = Path.home() / "Library/LaunchAgents/org.tandem.recorder.plist"
        data = plistlib.dumps({"Label": "org.tandem.recorder", "ProgramArguments": command, "RunAtLoad": True})
    else:
        directory = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config")
        if not directory.is_absolute():
            raise ValueError("XDG_CONFIG_HOME must be absolute")
        path = directory / "autostart/org.tandem.recorder.desktop"
        if any("\n" in part or "\r" in part for part in command):
            raise ValueError("the desktop entry requires paths on a single line")
        # Escape arguments for the desktop entry's string and Exec parsers.
        parts = []
        for part in command:
            argument = part.replace("%", "%%")
            argument = "".join("\\" + ch if ch in '\\"`$' else ch for ch in argument)
            parts.append('"' + argument.replace("\\", "\\\\") + '"')
        data = ("[Desktop Entry]\nType=Application\nName=Tandem\nTerminal=false\nExec=" + " ".join(parts) + "\n").encode()
    if enabled:
        path.parent.mkdir(parents=True, exist_ok=True)
        with NamedTemporaryFile(dir=path.parent, delete=False) as file:
            temporary = Path(file.name)
            file.write(data)
        try:
            os.replace(temporary, path)
        finally:
            temporary.unlink(missing_ok=True)
    else:
        path.unlink(missing_ok=True)
