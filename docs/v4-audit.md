# v4 acceptance audit

Checked on 2026-12-07 against section 17.1 of the v4 PRD/TRD (M01 to M78). "Tested" means an automated test in this
repository exercises the pass condition. It does not mean the figure is accurate for real people: no labelled data
exists, so nothing here supports an accuracy claim.

Status: **Done** (pass condition tested), **Partial** (some of it tested, the rest named), **Open** (code could do
it and does not yet), **Blocked** (needs hardware, people or a third party).

Totals: 54 Done, 14 Partial, 1 Open, 9 Blocked.

A source audit on 2026-12-07 found cases where a component's own test passed while the path through the product did
not do what the row said. The ones it named are fixed (see [the build record](v3-build.md)). The other rows have not
been re-checked end to end, so read "Done" as "the cited test passes".

| ID | Status | Evidence, or what is missing |
|---|---|---|
| M01 | Partial | Setup and capture tested on fixtures (`daemon/tests/recorder.rs`). No timed five-minute session on a clean machine was run. |
| M02 | Done | `inference/tests/estimator_contract.rs` known absence credits nothing; `engine/tests/prior.rs` lock ends the thought. |
| M03 | Done | `engine/tests/delegated_v2.rs` your own time is never also delegated. |
| M04 | Done | `engine/tests/weighted.rs`. |
| M05 | Done | `delegated_v2.rs` parallel agents count elapsed time once. |
| M06 | Done | `weighted.rs`; `acceptance.rs` two devices on two projects conflict. |
| M07 | Partial | Quiet gaps are weighed by `prior-v1` and kept by the published bridge. Recall is not measured (no labels). |
| M08 | Done | `acceptance.rs` check outcomes never take your time away. |
| M09 | Done | Same test; `delegated_v2.rs` a failed experiment counts. |
| M10 | Done | `daemon/tests/native.rs` preview end to end. |
| M11 | Done | `acceptance.rs` check outcomes never take your time away. |
| M12 | Done | `features/tests/extract.rs` short prompts are not penalized. |
| M13 | Done | `daemon/src/observe.rs` `a_repeated_request_is_never_thrown_away`: through the recorder's hook, a repeat counts with recent input and is otherwise kept with no author. Until 2026-12-07 the recorder discarded it, and this row cited only the extractor. |
| M14 | Done | `extract.rs`; approval authorship tests in `daemon/src/observe.rs`. |
| M15 | Partial | Unclear authorship is tested for editor commands (`engine/tests/loops.rs`). An uninstrumented AI writing into an editor was not tried. |
| M16 | Partial | Missing sensors report as unreadable (`native.rs` doctor). Not tried on a compositor without focus support. |
| M17 | Partial | Linked remote activity credits no human time (conservative). The override the spec allows is not built. |
| M18 | Partial | Absence stays absence. No cloud-agent provider integration exists to retain its runtime. |
| M19 | Partial | `features/tests/graph.rs` splits objectives. Edge accuracy against annotation is not measured. |
| M20 | Done | `graph.rs` two conversations about one request join. |
| M21 | Done | `graph.rs` concurrent objectives do not chain. |
| M22 | Done | `server/tests/shadow.rs`. |
| M23 | Done | `prior.rs` an unjudged run waits; `delegated_v2.rs` direction and evaluation rules. |
| M24 | Done | `loops.rs` an agent looping alone is not your struggle. |
| M25 | Done | `observe.rs` waiting at a permission prompt is not agent runtime. |
| M26 | Open | A slower equivalent run earns more under `prior-v1` and `delegated-v2`. Caps bound it; the incentive is not quantified. |
| M27 | Partial | Missing features are flags, not negatives (`graph.rs`, `extract.rs`, `server/tests/shadow.rs` model inputs). Silence is no longer read as absence. Nothing is calibrated. |
| M28 | Done | `extract.rs`, `daemon/src/upload/tests.rs`. |
| M29 | Done | Same, plus `daemon/tests/features.rs` secrets files are never read. |
| M30 | Done | `events/tests/feature_record.rs`. |
| M31 | Done | `estimator_contract.rs` thin coverage abstains. |
| M32 | Done | `weighted.rs`, `server/tests/provenance.rs`. |
| M33 | Done | `provenance.rs`, `api.rs` (including three versions in one batch). |
| M34 | Done | `weighted.rs`, `shadow.rs` shuffled arrival. |
| M35 | Done | `acceptance.rs` a clock that goes backwards is flagged. |
| M36 | Done | `shadow.rs` a late upload mints nothing. |
| M37 | Done | `weighted.rs` additive across any split. |
| M38 | Done | `weighted.rs`, `server/tests/breakdown.rs` across midnight. |
| M39 | Done | `weighted.rs`; `api.rs` the database refuses overlapping credit. |
| M40 | Done | `estimator_contract.rs`. |
| M41 | Done | `inference/tests/golden_vectors.rs`. |
| M42 | Done | `estimator_contract.rs`, `shadow.rs`. |
| M43 | Done | `inference/tests/release_artifacts.rs`, `manifest` signature tests. |
| M44 | Done | `shadow.rs` late upload makes a new revision and never moves a pin. |
| M45 | Done | `shadow.rs` a legacy ledger reads the same; `chunks.rs` migration keeps credit. |
| M46 | Done | `server/tests/metric_boundary.rs`. |
| M47 | Done | `metric_boundary.rs`, `experimental.rs`, `research/tests/shadow.rs`. |
| M48 | Done | `api.rs` apps read only what their grant allows. |
| M49 | Done | `evidence_requests.rs` revoked grant or expired pin stops the read. |
| M50 | Done | `api.rs` pinned measurements and idempotency keys. |
| M51 | Done | `api.rs` signed webhooks; `webhooks.rs` only public addresses are reachable. |
| M52 | Partial | The WakaTime-shaped routes are tested with our own requests. No real editor plugin was run against them. |
| M53 | Partial | Setup and uninstall restore configs (`recorder.rs`) on Linux fixtures. No installer on a real clean machine. |
| M54 | Done | `recorder.rs` and `features.rs` pause and ignore; `prior.rs` a pause ends the thought. |
| M55 | Done | `api.rs` public profile. |
| M56 | Partial | Export and delete tested across server tables. Research lineage has never held real data. |
| M57 | Blocked | Needs a real Windows x64 machine. The Windows CI recorder job also fails three kinds of test. |
| M58 | Blocked | Needs real Macs, signing and notarization. |
| M59 | Partial | Used on one Linux Wayland desktop. X11 and installer tests were not done. |
| M60 | Blocked | Needs a low-spec laptop. |
| M61 | Partial | 1% load measured (`docs/capacity.md`). The cost cap needs real invoices. |
| M62 | Done | `provenance.rs` a generated source id never becomes a measured hour. |
| M63 | Done | `research/tests/holdout.rs` a candidate is handed observations and nothing else. |
| M64 | Done | `research/tests/evaluation.rs`. |
| M65 | Done | `research` reducer tests keep the failure signature. |
| M66 | Done | `research-jobs/tests/jobs.rs`, `release.rs`. |
| M67 | Partial | `research-jobs/src/intake.rs` refusals and `runner.rs` oversized results are tested. Nothing receives a bundle yet, so intake has no caller. |
| M68 | Done | `research/tests/candidate.rs`. |
| M69 | Done | `research-jobs/tests/release.rs`, `metric_boundary.rs`. |
| M70 | Done | `release.rs` rollback leaves pins alone. |
| M71 | Done | `holdout.rs`. |
| M72 | Blocked | Needs held-out labelled data. |
| M73 | Blocked | Needs paired project labels. |
| M74 | Blocked | Needs measured reviewer time. |
| M75 | Blocked | Needs cohorts of real users. |
| M76 | Blocked | Needs a pilot. Dataset invalidation is built (`holdout.rs`). |
| M77 | Done | `api.rs` the API lists no submission or check-in routes. |
| M78 | Blocked | Needs the organizer's confirmed counts. |
