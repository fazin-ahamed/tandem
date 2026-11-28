# Kairos comparison validation

Goal: close Tangle's quiet-work and hook-latency gaps without adopting Kairos's default file-path uploads, process inspection, or staff-wide review access.

- [x] Inspect Kairos credit, platform, upload, and reviewer code at commit ccc2f42f1360bba6b4e3b5833b7ef7e0dcf3d243. Acceptance: distinguish verified mechanisms from unmeasured performance or accuracy claims. Evidence: findings recorded below.
- [x] Add authenticated loopback hook ingestion with offline SQLite fallback. Acceptance: existing hook tests pass and a live recorder receives the same events. Evidence: lost-response idempotency, dual-transport/privacy, and the full Python suite passed.
- [x] Add presence reconciliation tests and the supported-editor span lane. Acceptance: focused reading with heartbeat and presence evidence is supported; presence alone, idle input, focus changes, pause, moves, and sleep cannot create or bridge support; report and weekly totals match. Evidence: 17 reconciliation and suspend tests passed.
- [x] Connect recorder-side input sampling and focused VS Code polling. Acceptance: fake idle samples cover accepted and rejected presence; the extension polls only with a focused local editor; raw paths and unavailable OS APIs create no stored content or presence. Evidence: recorder presence/privacy test and Node focus-polling regression passed.
- [x] Validate focused reading and review intervals in the replay. Acceptance: the supported 180-second quiet gap is no longer counted as missed when presence evidence exists. Evidence: quiet reading reports 300 matched, 0 missed, 0 idle, and 0 wrong-project seconds; the other six scenarios are unchanged.
- [x] Package the platform helper and extension, then run `python -m unittest discover -s poc -v`, `node --test poc/vscode/test_extension.cjs`, `python poc/pilot_replay.py`, and packaged smoke checks. Acceptance: all pass with observed output. Evidence: 38 Python tests, one Node integration regression, all seven replay scenarios, real Wayland monitor initialization, workflow YAML parsing, VSIX 0.3.0, PyInstaller recorder smoke, bundled helper, and source archive checks passed.
- [ ] Re-run the same 60-launch Windows hook measurement on the original guest. Acceptance: report median, p95, maximum, and event count; do not compare a different guest as though it were equivalent. Not rerun: no running QEMU guest, registered libvirt VM, configured Windows remote, or guest image was found; no substitute measurement was made.

Review pass: a single platform helper owns OS APIs; the existing journal and reconciliation code own evidence and time. The VS Code extension reports focused file references for local project matching, and the recorder owns local input samples. No new hosted fields or reviewer access are needed. Presence is supporting evidence, never time by itself. A missing OS API emits no presence rather than guessing.

Hook review found lost-response duplication and uncaught HTTP protocol errors; both have regression coverage and passed. The final presence reviewer did not complete and was stopped without an approval verdict. An independent GNOME timeout probe found and fixed subprocess error normalization; all 38 Python tests and packaged smoke passed afterward.

Kairos review findings:

- `crates/core/src/credit.rs` combines typing, reading, terminal, testing, focus, input, and bounded bridges.
- `crates/agent/src/platform/windows.rs` reads foreground process data and some process memory; this is outside Tangle's privacy choice.
- `crates/agent/src/platform/macos` uses CGWindowList and CGEventSource without reading window titles.
- `README.md` discloses project names and relative file paths in uploads. Tangle keeps paths local.
- `crates/server/src/web/review.rs` restricts timeline inspection to staff and records views. Tangle's named-reviewer grants, frozen sampled ranges, revocation, and appeals provide narrower disclosure.
- Kairos has much broader agent log parsers and native focus collectors. Its code does not establish that its time is more accurate on Tangle's fixtures or on physical low-spec hardware.
