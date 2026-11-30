# Tandem to-do

Updated November 28, 2026. The complete Linux test flow runs from passive capture through a scoped reviewer decision. The next gate is a measured desktop and review pilot. [Run Tandem](README.md) · [Roadmap and release evidence](ROADMAP.md)

> **30 November 2026:** work now follows [PRD/TRD v3.1](Tandem_PRD_TRD.md), the [integrity addendum](Tandem_Autonomous_Integrity_Addendum.md) and the Rust stack. Live status is in the [v3 build record](docs/v3-build.md). Items below that belong to the earlier submission and review plan are superseded.

## Built and checked on Linux

- [x] Reconcile time in a local SQLite journal. Test gaps, short sessions, project switches, unattended agents, and duplicate heartbeats. Verify WakaTime dual reporting against two local receivers. [Recorder tests](poc/test_tandem.py)
- [x] Break inferred bridges at stronger evidence of activity in a different project. Verify timestamp ties and confirm the boundary itself earns no time. [Recorder tests](poc/test_tandem.py)
- [x] Apply project switches to AI reply estimates. Check an observed return, overlapping events, silent reading and absence against the local ledger and weekly totals. [Policy and fixtures](Tandem_Plan.md#tracking-replay-dry-run)
- [x] Add opt-in VS Code viewport observations and local build/test outcome counts. Verify a live editor session, bounded inferred time, zero seconds for task outcomes, and the sync and review payloads. [What gets recorded](poc/README.md#optional-project-signals)
- [ ] Calibrate the human-led, AI-directed and unattended work boundaries on consented sessions. Compare elapsed-time errors across Tandem, Steer, Kairos and Hackatime before comparing differently weighted program awards. [Reviewer rubric](Tandem_Plan.md#91-work-types-and-proposed-weights)
- [x] Connect the redesigned week view to the local journal and private account. Verify desktop and narrow Chromium layouts, day filters, prior weeks, and live totals.
- [x] Add project folders through the private local dashboard. Verify fresh setup, subsequent projects, mobile-width layout, keyboard focus, and capture without a restart.
- [x] Bundle a VS Code extension and local connection code. Verify installed capture, saved connection after editor restart, disconnect, and download from the dashboard. [VS Code setup](poc/README.md#vs-code-editor-activity)
- [x] Implement invite-based accounts, pseudonymous public profiles, project and GitHub links, opt-in sync, resumable daily revisions, cross-device accounting, device revocation, and account deletion. [Service tests](server/integration_test.go)
- [x] Pair from the dashboard with short-lived codes and server-enforced project scope. Verify sync starts with new time by default, retained time requires consent, and disconnect preserves existing account totals. [Account setup](docs/self-hosting.md#try-account-sync-and-review)
- [x] Show pending sync days and last upload on the local dashboard. Verify retry after an outage, recovery after reopening the journal, replay after a lost response, and device revocation. [Recorder tests](poc/test_tandem.py)
- [x] Freeze ranges before sampling, preview optional local counts, require consent for a named reviewer, deny expired or revoked grants, and prevent duplicate awards. [Review tests](server/integration_test.go)
- [x] Preview sampled counts in the private recorder dashboard and support optional AI-use disclosure. Verify explicit sharing, old consent rejection, and what reviewers see when evidence is absent or self-reported. [Review tests](server/integration_test.go)
- [x] Let builders explain quiet work or unsupported tools in a private claim note. Verify that edits invalidate old consent and that sharing the note adds zero seconds. [Review tests](server/integration_test.go)
- [x] Weight random review draws by elapsed seconds and show those samples first. Preserve older claims' sampling method and verify keyboard access to the other ranges. [Sampling math](Tandem_Plan.md#52-what-a-sample-can-establish)
- [x] Record new sample draw offsets with frozen claims and show the claimed window and sample coverage in the authorized ledger. Check that retries preserve the selection and legacy claims still render. [Review tests](server/integration_test.go)
- [x] Verify optional public GitHub commits from the private draft. Save the lookup time and Git's committer date. Require a fresh evidence preview after changes. [GitHub check tests](server/github_test.go)
- [x] Verify a separate, revocable appeal grant and an independent reviewer decision. Preserve the first decision and reject any replacement that overlaps another award. [Appeal tests](server/integration_test.go)
- [x] Restore a disposable PostgreSQL backup using the separate deletion journal. Verify deleted accounts stay deleted and stale credentials and grants lose access. [Restore procedure](docs/self-hosting.md#restore-the-hosted-database)
- [x] Verify Codex's project hook approval with a loopback model fixture. Confirm unreviewed hooks record no events and approved hooks work on subsequent invocations.
- [x] Build and smoke-test the Linux recorder bundle and Go service container. Add an opt-in sign-in entry and a Windows, macOS, and Linux packaging workflow. [Build workflow](.github/workflows/build.yml)
- [x] Build and smoke-test the Windows x64 executable under Wine. Verify project setup, the Windows startup entry, and its removal. Prepare an unsigned ZIP for native validation.
- [x] Prevent VS Code interactions from bridging across a window focus change. Check the installed VSIX against a separately timed focus switch and verify that the focus marker stays in the local journal. [Recorder tests](poc/test_tandem.py)
- [x] Verify rapid project switches and automated edits in installed VS Code. Preserve same-workspace capture and prevent bridges across workspace folders. [Extension regression](poc/vscode/test_extension.cjs)
- [x] Exercise five minutes of scripted typing with installed VS Code on Linux. Record missed time and overcount against separate timestamps. [Measured results](ROADMAP.md#3-validate-the-desktop-release--in-progress)
- [x] Reduce reconciliation work for long editor sessions. Compare continuous and fragmented 100,000-observation journals and verify that both ledgers retain the same ranges and evidence boundaries. [Measured results](ROADMAP.md#3-validate-the-desktop-release--in-progress)
- [x] Stream weekly totals from SQLite and verify time crossing the week and a shortened day, including agent runs that started before the week. [Accounting tests](poc/test_tandem.py)
- [x] Verify device-local pause through a recorder restart. Check keyboard controls at phone width, delayed heartbeats, separate harness processes, and matching totals before and after pause. Smoke-test the Linux and Windows-under-Wine packages with a Unicode project path. [Pause setup](poc/README.md#pause-tracking)
- [x] Launch the packaged Linux recorder through its generated desktop entry with a Unicode state path. Check removal, startup time, idle CPU, and RSS in an isolated run. [Measured results](ROADMAP.md#3-validate-the-desktop-release--in-progress)
- [x] Build and smoke-test the Linux x64 pilot archive on Ubuntu 22.04 and Fedora. Verify startup without a system Python and verify matching source and checksums in both archives. [Pilot packages](ROADMAP.md#3-validate-the-desktop-release--in-progress)
- [x] Verify terminal pause and resume with the HTTP recorder stopped. Check that a paused Cursor hook can proceed without recording and that a hook after local removal cannot recreate the journal. Verify extension removal from an isolated VS Code profile. [Removal steps](poc/README.md#remove-tandem-from-this-device)
- [x] Verify overlapping harness runs with the same session ID in different projects. Reject new Cursor observations that have only a conversation ID. Check the installed CLI's authentication boundary and document project hook setup. [Cursor setup](poc/README.md#cursor-and-other-harnesses)
- [x] Move a registered folder from the private dashboard while preserving its project ID and account link. Verify keyboard access, Unicode paths, replay rejection, and no time credit across the move. [Recorder tests](poc/test_tandem.py)

## Next · Desktop and capture validation

- [x] Verify first-run folder setup, clipboard fallback, and the first credited interval from installed VS Code at phone width. Rebuild Linux and Windows pilot bundles. [Desktop validation](ROADMAP.md#3-validate-the-desktop-release--in-progress)
- [x] Preserve queued and previously uploaded days during device clock rollback. Verify that sync resumes without replacing the stored day. [Recorder tests](poc/test_tandem.py)
- [x] Replay seven timed synthetic sessions against the public capped-heartbeat rule. Verify per-project misses and overcount and fix the lost-stop regression. [Replay outcomes](Tandem_Plan.md#tracking-replay-dry-run)
- [x] Verify the Windows x64 bundle in a Windows 11 guest. Check Unicode paths, opt-in startup after sign-in, removal, hook overhead, and hibernation. Fix time credited across hibernation and retest the rebuilt binary. [Windows guest results](ROADMAP.md#3-validate-the-desktop-release--in-progress)
- [ ] Run the packaged build on Windows, macOS Intel/Apple Silicon, and Linux. Check sign-in startup, sleep, offline replay, Unicode paths, and uninstall. Measure hook latency, idle CPU, RSS, and startup on a low-spec Windows laptop.
- [ ] Bring packaged hook p95 toward the 50 ms target. Profile process startup and compare a lighter hook path on the same Windows workload before deciding whether to use Rust. [Performance targets](Tandem_Plan.md#62-integration-contract-and-installation)
- [ ] Record known outcomes with real editors and agents. Exercise live Cursor, Codex, Claude Code, and VS Code in ordinary projects. Include approvals, cancellations, project changes, quiet work, and independent activity during an agent run.
- [ ] Compare tracked and observed intervals on five-minute and sustained sessions. Break out missed work and overcount. Use quiet activity and unsupported tools to test the alternate review path.

## Next · Review and deployment

- [ ] Prototype opt-in research, edit-origin, AI-interaction and test outcome signals. Verify disk and network data, opt-out and deletion, and improvement on paired sessions. [Data limits](Tandem_Plan.md#45-extra-on-device-observations)
- [ ] Implement versioned rates and split-range review. Add opt-in submission of bounded unattended runs and show their contribution to program credit. Test missing stops, blocked runs, overlap, rounding, legacy decisions and appeals. [Review design](Tandem_Design.md#review-timeline)
- [x] Measure reference-shaped sync, dashboard, and review requests through HTTPS on the packaged service. Run a local reconnect burst, restore the database dump, and price the proposed hosting setup. [Hosting evidence](Tandem_Plan.md#113-https-reference-check)
- [x] Reuse the deployable TLS ingress in the benchmark. Verify throttling, body limits, marker-free proxy logs, and recorder retries after HTTP 429. [Ingress setup](docs/self-hosting.md#deploy-the-https-ingress)
- [ ] Confirm the organizer's rubric, eligible reviewers and evidence, youth privacy rules, independent appeal procedure, and Unified Projects DB linkage and weights. [Decision sheet](Tandem_Plan.md#131-decision-sheet)
- [ ] Run the consented pilot. Compare ordinary heartbeats with Tandem and sampled review with full-timeline review. Measure reviewer effort, valid time missed, approved-hour fidelity, and retention without incentives.
- [ ] Exercise peak mixed sync and dashboard traffic on the intended deployment. Run its backup and journal recovery drill, confirm retention, measure billing, and sign the desktop releases.
- [ ] Publish the approved AGPL release and reconcile qualifying projects with the organizer. The bounty requires an official total of 1,000 weighted projects. [Release gates](ROADMAP.md#release-and-qualification)
