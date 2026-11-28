# SPDX-License-Identifier: AGPL-3.0-only
"""Pinned Phase 0 baselines. WakaTime inputs remain claims, not proof."""

from dataclasses import dataclass
import json
import math
import os
from pathlib import Path
import subprocess

HACKATIME_GAP_SECONDS = 120.0
WAKATIME_RATE_LIMIT_SECONDS = 120.0


def _finite(value):
    if isinstance(value, bool) or not isinstance(value, (int, float)) or not math.isfinite(value):
        raise ValueError(f"timestamp must be finite, got {value!r}")
    return float(value)


def hackatime_unique_intervals(heartbeats):
    """Archived Harbor unique_heartbeat_seconds, before integer truncation."""
    points = sorted(_finite(point) for point in heartbeats)
    return [(start, end) for start, end in zip(points, points[1:])
            if 0 < end - start <= HACKATIME_GAP_SECONDS]


def hackatime_unique_seconds(heartbeats):
    """Match Ruby's to_i after summing all accepted floating-point gaps."""
    return int(sum(end - start for start, end in hackatime_unique_intervals(heartbeats)))


@dataclass(frozen=True)
class RateLimitResult:
    sent: list[float]
    queued: list[float]


def wakatime_rate_limit(heartbeats, last_sent_at, timeout=WAKATIME_RATE_LIMIT_SECONDS):
    """Model the pinned CLI's global send limit and offline preservation."""
    timeout = _finite(timeout)
    if timeout < 0:
        raise ValueError("timeout cannot be negative")
    last_sent = _finite(last_sent_at)
    sent = []
    queued = []
    for value in heartbeats:
        point = _finite(value)
        if timeout and point - last_sent < timeout:
            queued.append(point)
        else:
            sent.append(point)
            last_sent = point
    return RateLimitResult(sent=sent, queued=queued)


def default_kairos_runner():
    configured = os.environ.get("PLY_KAIROS_REPLAY")
    if configured:
        return Path(configured)
    root = Path(__file__).resolve().parent / "kairos-replay" / "target"
    for profile in ("release", "debug"):
        candidate = root / profile / "ply-kairos-replay"
        if candidate.is_file():
            return candidate
    raise RuntimeError(
        "Kairos runner is not built. Run: cargo build --release "
        "--manifest-path phase0/kairos-replay/Cargo.toml"
    )


def kairos_credit_v9(events, runner=None):
    """Call pinned Kairos directly. The built runner needs no network."""
    executable = Path(runner) if runner else default_kairos_runner()
    result = subprocess.run(
        [str(executable)],
        input=json.dumps(events, separators=(",", ":"), allow_nan=False),
        text=True,
        capture_output=True,
        check=False,
        timeout=30,
    )
    if result.returncode:
        raise RuntimeError(f"Kairos replay failed: {result.stderr.strip()}")
    return json.loads(result.stdout)
