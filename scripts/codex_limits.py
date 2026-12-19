#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Read usage windows on demand through the signed-in Codex CLI. No credentials or snapshots are stored."""

import asyncio
import json
import sys
from datetime import datetime


async def limits():
    proc = await asyncio.create_subprocess_exec(
        "codex", "app-server", stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE,
        stderr=asyncio.subprocess.DEVNULL, limit=1 << 20,
    )

    def send(**message):
        proc.stdin.write(json.dumps(message).encode() + b"\n")

    async def request(number, method, params):
        send(id=number, method=method, params=params)
        async for line in proc.stdout:
            message = json.loads(line)
            if message.get("id") == number:
                if "error" in message:
                    break
                return message["result"]
        raise RuntimeError("Codex could not return limits. Check your Codex sign-in.")

    try:
        await request(1, "initialize", {"clientInfo": {"name": "tandem", "version": "0.1.0"}})
        send(method="initialized")
        return (await request(2, "account/rateLimits/read", {})).get("rateLimits") or {}
    finally:
        if proc.returncode is None:
            proc.kill()
        await proc.wait()


def windows(snapshot):
    for key in ("primary", "secondary"):
        window = snapshot.get(key)
        if not isinstance(window, dict):
            continue
        used = window.get("usedPercent")
        if type(used) not in (float, int) or not 0 <= used <= 100:
            continue
        minutes, reset = window.get("windowDurationMins"), window.get("resetsAt")
        period = {300: "5 hours", 10080: "7 days"}.get(minutes, f"{minutes} min") if type(minutes) is int else key
        when = datetime.fromtimestamp(reset).astimezone().strftime("%d %b %H:%M %Z") if type(reset) is int else None
        yield f"{period} · {used:g}% used" + (f" · resets {when}" if when else "")


if __name__ == "__main__":
    try:
        print("\n".join(windows(asyncio.run(asyncio.wait_for(limits(), 15)))) or "No Codex usage windows available.")
    except TimeoutError:
        sys.exit("Codex did not respond within 15 seconds.")
    except (OSError, RuntimeError, ValueError, KeyError, OverflowError) as error:
        sys.exit(str(error))
