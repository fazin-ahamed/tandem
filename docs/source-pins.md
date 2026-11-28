# Pinned baseline sources

Verified on 2026-11-26. These are source facts, not accuracy measurements.

## Archived Harbor and Hackatime

Repository: `https://git.srizan.dev/srizan/archived-hc-harbor.git`

Commit: `858c9d691911aded2a39766a43e18d5106f345ed`

`app/controllers/api/v1/stats_controller.rb:304` implements `unique_heartbeat_seconds`. It orders timestamps, sums each positive gap only when the gap is at most 120 seconds, converts the total to an integer, and adds no credit for the first or last heartbeat. A gap of exactly 120 seconds counts. A gap above 120 seconds contributes zero, not a capped 120 seconds.

This differs from `Heartbeatable.to_span` in `app/models/concerns/heartbeatable.rb:22`, which can add a capped gap while building spans, and from `calculate_category_stats`, which adds 120 seconds after the last heartbeat. Phase 0 uses `unique_heartbeat_seconds`, the rule named in the brief. Comparisons against other Hackatime surfaces must name the surface separately.

## WakaTime CLI

Repository: `https://github.com/wakatime/wakatime-cli.git`

Commit: `7ab26b5db6fe233fd7ead543bf70ffae2dd7c188`

`pkg/offline/offline.go:36` sets `RateLimitDefaultSeconds = 120`. `pkg/ratelimit/ratelimit.go:23` compares one global `LastSentAt` with the timeout. It has no per-file key. Elapsed time strictly below the timeout is limited, so exactly 120 seconds is accepted.

`cmd/heartbeat/heartbeat.go:277` calls `SaveHeartbeatsWithParams` when limited. `pkg/offline/offline.go:38` explicitly says these heartbeats go to the offline queue. Therefore the proposed per-file drop mechanism is not present in this commit. Actual editor invocation cadence and eventual offline delivery still need D1 observation.

The WakaTime FAQ says plugins can emit every two minutes while typing in one file, reading behavior differs by editor, and the default dashboard keystroke timeout is 15 minutes. Those product statements do not change the archived two-minute baseline.

## Kairos

Repository: `https://github.com/hackclub/kairos.git`

Commit: `088920197f5b08ea687ee98a5dc3925ca2a14b36`

License: AGPL-3.0-or-later.

`crates/core/src/credit.rs:96` sets `Rule::CURRENT` to `Rule::V9`. `credit_v9` calls `credit_with(events, default_params, true, true, true)`. The pinned defaults include 120 seconds of thinking, 600 seconds of lookback, 180 seconds maximum bridging, five-second bridge anchors and five-second typed-in-app matching. `credit_v9` sorts events by timestamp and returns resolved, non-overlapping credit spans.

The Phase 0 runner deserializes Kairos `Event` values and calls this function directly. It does not reimplement the algorithm in Python. The Git revision is fixed in `phase0/kairos-replay/Cargo.toml`, so an already built runner replays without network access.
