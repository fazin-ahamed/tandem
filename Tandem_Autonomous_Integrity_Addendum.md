# Tandem — Autonomous Integrity & Continuous Improvement

**PRD/TRD addendum | v1.0 | 30 November 2026**  
**Companion:** `Tandem_PRD_TRD.md`, v3.0.  
**Status:** implementation specification with a narrow executed synthetic experiment; not a production implementation, a bounty acceptance claim, or a verified audit of either repository.

## 0. Executive decision

Integrate the useful part of the supplied fraud-popo directive into Tandem's backend: a continuously running, counterexample-driven evaluation and improvement system. Do not create another product, another participant-facing challenge platform, or a mandatory human review workflow. The product is **Tandem**; component names below are ordinary engineering descriptions, not additional brands.

Tandem's normal experience remains exactly as specified in v3: install once, work normally, see one canonical project-time total, connect through OAuth/API/SDK, and optionally inspect private evidence. YSWS applications continue to own submissions, program rules and reward decisions. No quizzes, check-ins, manual timers, forced screenshots, or extra installations for this addendum. User authorization, revocation, deletion, and appeals are not friction to be automated away.

The important new capability: **Tandem continuously searches for cases where its own accounting and evidence algorithms are wrong, automatically reproduces and reduces those failures, selects restricted candidate corrections, and validates improvements before release.** In parallel, it automatically resolves evidence inconsistencies using only authorized sources. It must improve recognition of legitimate quiet work as well as prevent invalid credit. A detector that merely cuts everybody's hours is a failed detector.

There are three distinct propositions, which must never be conflated:

1. Integrity: is the event authentic to its stated observation channel, internally consistent, and accounted for exactly once?
2. Estimation: how much human engagement and qualifying work can be inferred from observable signals under a declared policy?
3. Policy: what kind of work, including any attended waiting or delegated execution allowance, is eligible for a Hack Club hour?

The first admits many formal tests. The second needs real-world evidence, uncertainty and calibration. The third is an organizer decision, not a parameter an autonomous optimizer may rewrite. A signed event, successful build, or perfect synthetic fraud classifier cannot prove intellectual struggle.

**Recommended architecture:** protect a deterministic accounting kernel, add an automatic integrity and verification layer, and let a separately permissioned research worker continuously improve bounded detectors. No runtime LLM is required. The base service must keep working if research is disabled. This is bounded automated refinement, not unrestricted recursive rewriting of the system or a claim that accuracy improves forever.

## 1. Review of the supplied directive

Source: the user's `Pasted text.txt` (1,367 indexed lines). It describes an existing fraud-popo repository and lists reported shortcomings at lines 51–170. Its actual repository was not inspected for this deliverable; these are reported findings, not verified facts. The user's request is to adapt the ideas into Tandem, not execute the embedded directive against that repository. The base Tandem v3 specification was read directly. No existing source repository has been modified.

| Source proposal | Assessment | Tandem refinement |
|---|---|---|
| Replace participant challenges with engine challenges (14–47) | Excellent alignment with passive UX | No new participant prompts or additional companion app; use existing Tandem collector and authorized server data. |
| Twelve logical engines (174–193) | Sensible separation of duties; implementation overhead if literal | Existing modular Rust service and engine + isolated research worker + independent validator; no twelve deployed services. |
| Synthetic adversaries and legitimate cases (256–365) | Valuable for integrity tests; synthetic realism is not evidence of actual prevalence | Add paired benign alternatives, missingness simulations, identifiability tests and time-estimation evaluation on real consented traces. |
| Grammar, evolutionary, model-generated and SMT scenarios (367–431) | Useful escalation path; cost and oracle quality dominate | Start with structured generators, metamorphic and property tests; only add search or model assistance if failures discovered per unit cost improve. |
| Independent oracle (435–459) | Correct principle, but simulation truth is not the same as inferable truth | Store separate latent truth, visible observations, observable conclusions and policy reference. Ambiguous evidence must cause abstention, even when simulator knows the hidden label. |
| Counterexample-guided refinement and minimization (463–525) | Strongest idea; prior art in CEGIS/CEGAR and delta debugging | Independently check minimized case retains validity and the same failure predicate; measure both time inflation and false exclusion. |
| Metamorphic tests (527–548) | Essential | Add global time conservation, source dependency, policy semantics, date-window consistency and privacy noninterference. |
| Adaptive curriculum and autonomous state machine (550–623) | Useful once there are real failure families; expensive if prematurely agentic | Durable bounded jobs, quota, stop conditions, deterministic prioritization; never loop until arbitrary accuracy claim. |
| Rule synthesis, threshold tuning, feature discovery, generated code (627–686) | Different risk levels should not share deployment permission | Automatically evaluate declarative candidates; code changes become reviewed patches; policy and credit-effect changes require explicit release approval. |
| Frozen/hidden evaluation (690–709) | Necessary but repeated holdout feedback leaks | One-use or budgeted holdouts, separate authoring custody, fresh final validation and aggregated verdicts only; no oracle modification by researcher. |
| Multi-objective gates (715–739) | Good; averages hide vulnerable workflows | Hard constraints for false credit, legitimate-work recall, uncertainty burden, subgroup harm, privacy and cost; no single maximization of detected fraud. |
| Shadow promotion (743–770) | Correct in spirit; a supposedly informational flag may indirectly deny rewards | Classify changes by actual downstream effects; shadow outputs invisible to program SDK. Non-equivalent public status or totals need human approval. |
| Server-side provider ingestion (774–800) | Good for corroboration; cannot replace the local tracker | Preserve source contracts, scope limits, transport authentication versus observer authenticity, and explicit provider capability gaps. |
| Automatic passive evidence challenges (804–842) | Good for contradiction resolution | Do cheap, read-only corroboration first. No routine execution of arbitrary participant repositories, no private-source expansion. |
| Temporal solver and evidence graph (846–901) | Useful if constrained; circular corroboration can mislead | Use typed, bounded constraint sets and dependency roots; do not equate a satisfiable chronology with authentic work. |
| Drift and persistent memory (904–960) | Useful for new harness versions and false exclusion | Drift triggers diagnosis, not accusations; store synthetic cases and aggregate findings rather than permanent participant histories. |
| Admin command center, scheduling and human oversight (964–1141) | Appropriate, but seven dashboards and a tournament are scope creep | One compact operations view and a gated registry first; do not create separate fraud submission or participant case management. |
| Repo-specific repair plan and 30 tests (1143–1307) | Valuable for fraud-popo but not transferable as factual claims about Tandem | Verify real Tandem tree and adapt existing components. Keep old records only under actual applicable retention/authorization, not indefinite by default. |

### 1.1 Additional criticisms the original directive does not fully resolve

- **Label leakage:** even when hidden labels are never sent to a detector, generator-specific IDs, event counts, serialization patterns and scenario family identifiers can reveal them. Remove these features and test generator-held-out performance. An oracle that labels every simulated manipulation as detectable trains unjustified certainty.
- **Identifiability:** two people can produce identical telemetry with different intent, effort or presence. Extra computation cannot recover information absent from observations. Return `unknown`, not an invented probability or guilt score.
- **Selection bias:** cases reviewed because they look suspicious are not representative. Review reversals, historic Stardance decisions and complaints are useful failure discovery, but cannot directly estimate platform-wide accuracy.
- **Feedback poisoning:** labels supplied by a single compromised reviewer, program, integration or misconfigured importer can corrupt calibration. Require provenance, adjudication, dataset partitions and contributor limits; never learn from the current detector's own decisions as if they were truth.
- **Proxy optimization:** optimizing a fraud score can make the system over-refer, under-credit, reward particular IDEs, or increase privacy collection. Treat these as regressions, not progress.
- **Scope creep:** an autonomous competition between language models is not a prerequisite to detecting duplicate intervals or estimating quiet work. Optimize time to useful evidence, not tournament rankings.
- **Historical stability:** any improved detector that changes old totals can break YSWS integrations and reward decisions. Pin policy, estimator, input and mapping revisions; issue correction references without silently rewriting snapshots.
- **Double taxation:** a heuristic may reduce time due to incomplete coverage and a separate trust score may reduce it again. Uncertainty is not automatically fraud, and no scalar fraud multiplier is applied to hours.
- **Privacy from aggregation:** even content-free metadata can reveal a minor's working hours, project names or tool choices. Limit access, retention and public outputs, including research memory and operational logs.
- **Availability:** the lab cannot consume resources needed by live ingestion. A successful research run that causes real heartbeats to be lost is a production failure.

## 2. Integration contract with Tandem v3

This document adds to, not replaces, v3. It overrides any interpretation that would permit adaptive research to change the canonical metric automatically.

| v3 section | Integration or clarification |
|---|---|
| §4 scope and UX | Add private integrity summary and optional ops view. No new participant challenge/submission flow. |
| §§6–9 formal accounting, engagement and delegation | Keep existing interval conservation and task-bound allowance. Research cannot change the definition of a qualifying hour or enable delegated credit. Preserve all observed agent runtime. |
| §10 integrity and evidence | Add typed findings, provenance graph, bounded verification jobs and reference-level uncertainty. Findings do not directly mint or remove credit. |
| §§11–15 architecture, collection and reconciliation | Add isolated research storage/worker, validator, release manifests and adapter conformance tests. Reuse existing ingestion and Postgres job infrastructure, not a second event store in production. |
| §16 API/SDK | Keep `total_seconds` and existing scoped references. Add optional estimator and integrity revision metadata plus scoped inspect API; no submissions endpoint. |
| §17 privacy | Extend authorization checks to evidence queries, data exports, research labels and job artifacts. Never silently expand collection. |
| §18 budget | Add a research sub-budget within the existing $400 planning allowance; hard ceiling below $500 including all paid services. |
| §§19–21 validation | Separate integrity truth, engagement truth, policy adjudication and ambiguous evidence; add release gate and tests below. |
| §§22–24 roadmap | Base tracking/adoption remains critical path. Lab in parallel only after pure replay and telemetry provenance are available. |

### 2.1 Product requirements

- P0: Routine tracking remains passive after ordinary installation/permissions. No extra user actions introduced by integrity checks.
- P0: SDK exposes one computed figure per user/project/window under the active approved policy. Zero versus missing data remains distinguishable. Evidence is an optional inspection, not five numbers required to decide a reward.
- P0: Record all observed agent activity, including unattended execution, without treating it as literal human effort. Reuse v3 strict/attended/delegated shadow policies; only organizer-approved canonical semantics can be published for bounty use.
- P0: Integrity is an auditable function of a versioned set of observations. Data corruption is distinguishable from uncertainty, and neither is an accusation of intentional fraud.
- P0: Continuous synthetic regression testing and candidate generation work without a browser, person, model API or developer device being online.
- P0: Candidate releases cannot bypass accounting, privacy or policy invariants. Operational rollback and pinned program references remain valid.
- P1: Automatically resolve inexpensive authorized cross-source inconsistencies, run representative unbiased evidence checks, and measure improvement in both false approval and false exclusion.
- P1: Discover sensor gaps and recover missing legitimate work where corroboration exists. A new integration may increase coverage but never automatically broaden consent.
- P2: Optional offline model assistance for research proposals and bounded scenario generation; no automatic generated code deployment. Defer until measured improvement per cost justifies it.

## 3. The core technical idea: learn from observable counterexamples

An event trace is not a complete description of reality. Let `z` be the hidden real development activity, `o = g(z, availability, noise)` the visible, permissioned observations, and `policy` the human-approved eligibility definition. A simulator knows `z`; the detector only receives `o`.

For the same observable trace `o`, define the set of plausible worlds `Z(o)` consistent with trusted facts and declared uncertainty. If two such worlds imply different answers, no deterministic function of `o` can correctly distinguish them in all cases. This is an information limitation, not a reason to install a camera or microphone.

Example: an agent starts, its window stays focused, there are no observed interactions for ten minutes, and it finishes. One builder thoughtfully watched the output; another walked away. Without additional evidence these traces may be identical. Label the observable conclusion as unresolved. Never let the simulator's knowledge of presence leak into the detector.

For time, distinguish a model-estimated canonical result from its evidence-supported bounds:

- `L`: elapsed credit supportable under every considered interpretation of a bounded ambiguity component.
- `U`: maximum credit possible under any considered interpretation, subject to time conservation and policy.
- `T`: deterministic policy estimate produced by the approved estimator, with inferred intervals explicitly represented. Where bounds are valid, require `L <= T <= U`.

Bounds describe the **declared observation/constraint model**, not metaphysical guarantees about human effort. Local events themselves are claims. If authenticity is unknown, do not describe `L` as independently proven human time. If constraints are too weak, the interval can be wide; never force precision. For v1, only compute these bounds for small ambiguous components, cap solver runtime and return unknown on timeout. Inferred/possible credit is not another allowance automatically added to `T`.

One `T` remains the headline and SDK contract. Bounds and coverage stay in private diagnostics. Use them to prioritize useful research and corroboration. If ambiguity materially affects a program's measurement, use a succinct coverage status and optional drill-down, not a new public score.

### 3.1 Four separate evaluation tracks

| Track | Reference truth | Optimizer may improve | Must not infer |
|---|---|---|---|
| A. Accounting correctness | Exact interval arithmetic and formal properties | Deduplication, reconciliation, ordering, conservation | Genuine human intent |
| B. Evidence integrity | Provenance, controlled fixtures, confirmed source facts | Contradiction detection, source normalization, independence handling | Fraud or intent from missing data |
| C. Engagement estimation | Consented observed/reference activity with uncertainty | Reading/quiet-work reconstruction, attribution, concurrent work | Challenge solely from activity |
| D. Productive struggle | Organizer rubric and independent adjudication of real sessions/projects | Agreement with approved eligibility criteria | A new definition of eligible hours or participant worth |

Simulations primarily validate A/B and controlled C boundaries; D cannot be validated using simulator-invented challenge labels. The allowance policy is separately evaluated against organizer decisions, not relabeled as observed human minutes. Run all four tracks in reports, with distinct sample counts and denominators. If D has no reliable labels, mark it unvalidated and block claims of automated productive-struggle accuracy.

### 3.2 No punitive feedback loop

The research system can propose that a signal should have less or more evidential weight, that an adapter is misinterpreted, or that an interval is duplicated. It cannot automatically penalize a person, withhold awards, change an external program's records, or classify a user as fraudulent. A legitimate user with a broken adapter should not be treated like an attacker. Automatic application of existing, approved, exact reconciliation rules is normal operation; new rules with external effects are governed changes.

## 4. Architecture and privilege boundaries

```text
Existing Tandem clients / authorized providers
                    |
         production ingest / source registry
                    |
       immutable-in-revision normalized observations
                    |
       protected Rust accounting + approved estimator
                    |                          |
        canonical per-user ledger       bounded evidence resolver
                    |                          |
           API / SDK / webhooks         integrity findings (private)
                    |                          |
           program-owned workflows     minimized approved research exports
                                               |
                        separate research DB / artifact storage
                                               |
           generator -> verifier -> detector -> counterexample -> candidate
                                               |
                                    independent validation worker
                                               |
                                      signed candidate manifest
                                               |
                        policy-aware release controller / human approval
                                               |
                             shadow -> approved release / rollback
```

Use the Rust (Axum) backend, Postgres and pure-engine architecture in v3. Research is a separate process/credential boundary, not a separate product. Existing API, dashboard and adapter SDK remain. Use one job implementation and queue schema where possible, but separate DB roles/pools and quotas. A logically separate research DB or schema with explicit export boundary is required; separate database preferred for blast-radius reduction. No production database credentials, signing keys, provider tokens or network access inside candidate runners.

### 4.1 Responsibility / access matrix

| Role | Reads | Writes | Forbidden |
|---|---|---|---|
| Ingest | authorized source registry, own incoming envelope | normalized events, dirty queue | research outputs, official rewards |
| Reconciler | production observations, active signed estimator/policy | ledger revision and outbox | detector promotion, research datasets |
| Evidence resolver | bounded authorized project/range facts | derived observations/findings via approved path | new scopes, arbitrary external code |
| Research worker | public synthetic recipes, approved minimized research inputs | development cases, candidate declarative configs | production data/ledger, sealed labels, policy |
| Validator | frozen artifacts, independent datasets, candidate digest | signed evaluation report | modifying candidate, production totals |
| Release controller | manifests and approvals | active version pointer under allowlist | generating candidates, altering evidence, reward decisions |
| Program client | granted user/project metric and scopes | measurement reference, optional authorized feedback | other users, raw private history, model promotion |
| Admin | operational aggregates, authorized scoped inspection | bounded settings, approved releases | silent rewrites, access without grant, public accusation |

No single AI process holds more than one of researcher, validator or deployer authority. A single human maintainer can initially operate distinct service accounts with audit logs and explicit release review; for consequential changes require a second authorized reviewer when feasible. Document residual insider risk. Do not claim that separate packages alone establish independence.

### 4.2 Suggested repository additions (adapt to actual tree)

```text
crates/integrity/                source registry, constraint checks, findings
crates/integrity/evidence/       scoped resolution and provenance graph
crates/research/                 scheduler, curriculum, artifacts, minimization
crates/research/releases/        candidate registry, gate and active pointer
crates/engine/src/integrity/     pure deterministic feature/rule evaluation
crates/engine/tests/             properties, replay fixtures, differential tests
research/scenarios/              synthetic grammars and oracle contracts
research/validator/              independently owned evaluation entrypoint
research/experiments/            manifests, documented runs, no personal traces in Git
sdk/                             extended response metadata, not a second SDK
apps/dashboard/                  compact operations and authorized inspect view
```

Names are suggestions; inspect real paths first. No empty packages, fake dashboard metrics, or rewriting the core PRD. Use a baseline adapter that runs the existing engine against a canonical replay instead of reimplementing all scoring in the lab. Pin code, dependency and schema versions.

## 5. Provenance-aware evidence and passive verification

### 5.1 Evidence is not independent merely because two APIs returned it

Extend the v3 canonical envelope with server-derived provenance metadata, not client-asserted trust. Every observation has a `source_instance_id`, `observer_root_id`, `transport_auth`, `observation_kind`, `assertion_origin`, `source_contract_version`, `scope_grant_id`, `received_at`, timestamp uncertainty, and `derived_from[]`. Store the server's authentication conclusion separately from the payload. A local client can never set `provider_verified=true` in its body and have that accepted.

Example: WakaTime heartbeat copied to Hackatime and forwarded to Tandem is one originating observation, even if two servers received it. GitHub independently observes that a push occurred; the author/committer timestamp inside the pushed Git object is a reported claim. GitHub did not witness the developer typing. CI completion confirms a build result in that environment, not who wrote it or whether it was hard. A model's own claim of human authorship is not human attribution.

Record field-level trust where needed:

| Kind | Supports | Does not support |
|---|---|---|
| Tandem authenticated upload | account/device token and receipt time | truthful activity, physical human presence |
| Provider-authenticated API/webhook | actual provider response/event receipt within its contract | arbitrary assertions inside payload |
| Local monotonic observation | order and elapsed timing within compatible boot epoch if reliable | trusted UTC, uncompromised device |
| Independently verified artifact relation | content/hash/ancestry relation under authorization | human originality, effort duration |
| Derived signal | documented deterministic transformation of prior events | a new independent source |
| User/program statement | declared context and review outcome | independent ground truth without adjudication |

A missing capability is stored as `unavailable`, `not_authorized`, `stale`, `not_supported` or `expired`. Never manufacture substitute records or treat missing telemetry as a negative observation. Do not add account/device fingerprinting, cross-account behavioral identity tracking, or browse unrelated user activity.

### 5.2 Temporal constraints and uncertainty

Represent each event time with a bounded interval where defensible and its clock domain. For trusted timing relations of the form `l <= t_j - t_i <= u`, build a simple temporal network using two difference constraints. Bellman–Ford or a suitable sparse graph algorithm can identify negative cycles; satisfiable means only that the admitted premises can coexist. Do not use client timestamps as exact hard facts. Unbounded clocks remain unresolved. UTC drift, timezone changes, reboots, sleep, network delays and offline upload are common benign cases.

On contradiction, extract a minimal or bounded inconsistent subset with source IDs and assumptions. Check whether dropping an untrusted premise or allowing documented clock drift resolves it. Never select a guilty person from an inconsistent set. Keep computational limits: e.g. 256 nodes/2,048 edges, 100 ms interactive budget, slower offline resolver for authorized cases; larger components split by proven independence, else unknown. Initial values are profiling targets. For non-convex constraints use an optional bounded solver only when evidence justifies its complexity. Solver timeout is not inconsistency.

### 5.3 Passive evidence resolution: challenge the evidence, not the developer

For a material ambiguity, schedule a typed query with exact project, date, authorized provider, purpose, expected value and expiry. Cache existing results, enforce token buckets, check grants at execution and result commit, and avoid queries that cannot change a conclusion.

| Question | Automated action | Safe interpretation |
|---|---|---|
| Was this observation already ingested? | Canonical ID/digest and revision lookup | Exact duplicate is accounted for once; collision is an input conflict. |
| Is a chronology plausible? | Bounded temporal constraint check | Consistency or contradiction under stated assumptions. |
| Is this push independently witnessed? | Scoped official provider read or authenticated webhook | Push observation, not elapsed human work. |
| Is a revision reachable? | Inspect authorized Git object references/ancestry | Lineage fact; imported or rebased history can be legitimate. |
| Was an agent still executing? | Check available lifecycle and independent remote provider status | Observed runtime; unsupported harness remains unknown. |
| Is apparent double counting a retry or alias issue? | Reconcile globally by user, mapping and interval | Repair accounting; no automatic misconduct label. |
| Does a claimed build correspond to the referenced artifact? | Prefer existing authorized CI metadata; compare commit IDs | Artifact relation only. No routine repo execution. |
| Is a pattern unusual for this integration? | Check documented provider version, known benign regressions | Adaptation candidate, not evidence of fraud by itself. |

Do not routinely clone private repositories, read source, or execute participant code. If an exceptional authorized reproducibility experiment is necessary, require explicit separate permissions, immutable revision, ephemeral no-secrets runner, disabled egress, resource bounds and documented result. Build reproduction is not required for ordinary credit. Never send synthetic traffic to real Hackatime, GitHub or participant devices. Provider OAuth scopes must be verified against actual contracts; do not assume admin access to raw heartbeats. Existing Tandem local collector is still necessary for signals not available on the server; the addon is not a magical server-only replacement for time tracking.

### 5.4 Findings and independent evidence groups

Represent `finding = {kind, severity_of_data_issue, affected_observation_ids, affected_range, evidence_roots, premise_ids, rule_version, resolution, uncertainty, expires_at}`. Kinds include `DUPLICATE_RESOLVED`, `SOURCE_AUTH_UNVERIFIED`, `CONFLICTING_EVENT_PAYLOAD`, `CLOCK_AMBIGUITY`, `OVERLAP_RECONCILED`, `ADAPTER_GAP`, `INCONSISTENT_EVIDENCE`, `OBSERVATION_UNAVAILABLE`. Store separately from participant labels. A single dependency group may increase consistency confidence but cannot be counted as multiple independent witnesses. No generic weighted trust sum from correlated signals; no hidden per-user risk ranking. Unresolved findings may inform a private scope-limited investigation; they do not directly multiply productive hours by a risk factor.

## 6. Autonomous research loop

### 6.0 Accounting-policy evaluation objectives (added with PRD 3.1)

Besides integrity, the research worker continuously asks whether the crediting policy, above all `delegated-v2` (PRD section 9.7), is:

- unfairly penalising AI-heavy builders;
- over-crediting unattended execution;
- missing legitimate research and reflection;
- favouring particular harnesses, for example those with richer tool telemetry;
- encouraging inefficient agent workflows, such as slow models or padded runs;
- inconsistent with Hack Club reviewer judgments.

It may propose different thresholds or rates and test them against independent datasets. Any change to official hours stays C2 or C3 (section 6.5) and needs explicit authorization.

### 6.1 Execution contract

A durable cycle is a finite experiment, not an infinite autonomous process. It has a defined objective, baseline, generator version, target failure family, datasets, seed, budgets, allowed candidate space and termination conditions.

```text
OBSERVE -> PLAN -> GENERATE -> VERIFY_SCENARIOS -> REPLAY
  -> FIND_FAILURES -> MINIMIZE -> DIAGNOSE -> PROPOSE
  -> DEV_EVAL -> INDEPENDENT_GATE -> SHADOW
  -> RELEASE_REQUEST / SAFE_INTERNAL_PROMOTION / REJECT -> LEARN -> STOP
```

Cycles are scheduled repeatedly by the server. They stop individually on success, exhaustion, duplicate hypothesis, invalid reference, resource limits, lack of labels or cancellation. A failed validation is a result; do not rerun until random chance passes. No automatic escalation of budgets. Retry only transient failures with bounded backoff. Durable state stores artifacts by digest, lease fencing token, transition version, timestamps, parent cycle, consumed budget and result. Every stage idempotent. A crashed worker can resume from a committed stage, not publish two releases.

### 6.2 Scenario families

Use typed synthetic observations compatible with the v3 envelope, not actual production protocol attacks. Cases are constructed inside an offline namespace with artificial identifiers and no real provider secrets. These families are defensive test requirements, not instructions to manipulate live services.

| Family | Required legitimate counterpart / reference property |
|---|---|
| Exact repeats and conflicting duplicate IDs | Offline retry and recovery; replay idempotence, ambiguity not punitive |
| Clock uncertainty and out-of-order events | Travel, sleep, time sync, delayed uploads; invariant under legitimate reorder |
| Overlapping project/device intervals | Project switching, shared repo, collaboration; global person-time conservation |
| Agent-only / concurrent execution | Active human supervision and research while an agent runs; strict vs allowance policy |
| Sparse direct evidence | Quiet reading, design, game testing, assistive input; recover legitimate supported time |
| Long autonomous tasks | Legitimate overnight execution retained in analytics; no unbounded reward allowance |
| Task linking and caps | Real multi-stage work, parallel subagents, incomplete evaluation; no reused human basis |
| Provider identity / dependence | Same heartbeat forwarded twice, valid external webhook, missing grant; no fabricated witness |
| Git history / project aliases | Rebases, squash, imported code, teamwork; lineage not intent |
| Adapter gaps and version drift | Unsupported harness, browser AI, offline, Linux focus restrictions; abstain fairly |
| Evidence expiry, revocation and deletion | Correctly missing evidence, old pinned snapshot; privacy noninterference |
| Unobservable intent | Matched observation-equivalent worlds; no false certainty |
| API semantics | Overlapping windows, timezones, revisions, policy boundaries and pagination |
| Cost / scheduling | Peak ingest, retries, timeouts, stale release pointer; service unaffected by lab |

Require a meaningful legitimate companion case for every new anomaly family. Count misses, false exclusions and unnecessary referrals separately. Scenario family and truth metadata never enter detector feature input. Use labels such as `consistent`, `contradiction`, `insufficient_evidence`, `invariant_violation`, not binary moral categories.

### 6.3 Generator and oracle interfaces

A scenario has two disjoint artifacts. `observations.json` contains only what the real engine would see. `reference.json` contains hidden simulator truth, declared observable conclusion, accounting expectation and applicable policy; access controlled. `manifest.json` contains digest, generator/fixture version and seed, dataset split, schema, permitted transformations, expected invariant IDs and resource limits. Avoid label-correlated naming or serialization in detector input. An independent validator checks reference semantics before evaluation; invalid cases count against generator quality, not detector accuracy. For ambiguous cases, expected answer is bounded/unknown even when latent truth is known. Metrics exclude unresolved oracle bugs with counts and reasons, not silently drop hard examples.

Start with explicit recipes, seeded grammar generation and metamorphic operators. Then use coverage-guided property testing/fuzzing for the pure normalization/accounting functions. If that stalls, add bounded novelty search over scenario structure and an SMT-based generator for boundary conditions. Optional model assistance proposes typed JSON only; no arbitrary commands or tool access. Validate all model outputs against allowlisted schemas, length and numeric limits; treat repository metadata and generated text as untrusted. Do not expose personal traces to a model API by default. No requirement for a paid LLM.

### 6.4 Counterexample minimization and diagnosis

A failing case must be reproducible under a fixed engine digest, seed, schema and policy. The minimizer tries removing groups (projects, agents, intervals, events), then individual observations/fields, keeping dependency closure and reference validity. Test outcome is `FAIL_SAME_PROPERTY`, `PASS`, `UNRESOLVED` (invalid, ambiguous, timeout, different failure). Only the first allows reduction. Stop on budget; label result 1-minimal only if every remaining permitted single removal was tested. A reduced fixture does not prove a globally smallest explanation.

Persist original and reduced synthetic case, input hash, reference version, expected and actual result, failure signature, engine/policy digests, attempts, cost and known limitations. Cluster by violated invariant, dependency shape and minimized structure rather than user identity. Replay against baseline and candidate. If reduction exposes an invalid oracle, fix oracle in a separate review workflow and invalidate affected metrics, not claim a detector improvement.

### 6.5 Candidate generation: restricted declarative search first

Use a typed rule DSL or existing config schema, not arbitrary Rust or Python generated at runtime. Example illustrative schema:

```json
{
  "rule_id": "conflicting_observation_identity_v1",
  "input_schema": 1,
  "predicate": {"all": ["same_source_event_identity", "different_canonical_payload_digest"]},
  "emit": "CONFLICTING_EVENT_PAYLOAD",
  "scope": "affected_observation_group",
  "effect_class": "diagnostic_only"
}
```

Enumerate allowed features and operators; static type checking, bounded joins, no recursion, no network/FS, no free-form execution or arbitrary SQL, maximum rule count/depth, worst-case runtime cost. Actions limited to approved findings and estimator proposals. The research runner cannot alter final ledger, source permissions, policy, release gates or active config. Threshold search uses predeclared ranges and development sets; complexity penalty is a tie-breaker, not an excuse to trade away safety. Statistical candidates can use small calibrated models only with sufficient real labels. Do not use personal identity, disability proxies, hardware wealth, school, nationality or age as predictors. Platform/version may inform sensor availability, not inherent legitimacy.

Candidate classes:

- C0: diagnostic-only internal annotation with no program or user effects. Eligible for preauthorized automatic release if validated.
- C1: provably equivalent performance or storage implementation, exact output equivalence for protected behavior under a documented verification scope. Generated source code still requires normal code review and signed build.
- C2: changes coverage status exposed to people/programs, inferred engagement, eligibility, totals or investigation routing. Explicit authorized human approval and fresh validation required, even if described as a normalization bug fix. An emergency fix follows incident process and published corrections.
- C3: new permissions, retention, new telemetry, policy definition, delegation allowance changes or punitive decisions. Outside research authority; formal product/privacy and organizer governance. No automatic deployment.

A rule's class is derived by the release controller from actual capabilities and output diff, not accepted from the candidate's self-description. Unknown class defaults to C2/C3. No auto-promotion merely because test results improved.

### 6.6 Adaptive experiment scheduling

Start with deterministic priority queue by severity of invariant failure, regression impact, affected legitimate workflow, unsolved failure family, expected information and resource cost. Example priority heuristic `(severity * affected_scope * novelty) / estimated_cpu_seconds` with bounded admin-configured components; it schedules experiments only, never estimates user productivity or fraud. Keep a floor of budget for benign/quiet work and random coverage (initial target 40% benign/coverage, 40% integrity, 20% exploration; adjust by observed benefit). Track novelty and duplicate rates, stop repeating solved cases, and cap expensive families. Do not infer real fraud prevalence from synthetic case proportions. Escalate to bandit/quality-diversity search only after demonstrating better novel validated failures per CPU-hour than simple scheduling.

## 7. Independent evaluation, calibration and release gates

### 7.1 Data partitions and holdout discipline

Development data may be repeatedly inspected. Regression fixtures may be reused indefinitely to ensure known bugs stay fixed. Validation data may guide a bounded number of candidate selections. Release test data is held by independent evaluator; expose only a signed pass/fail and approved aggregate metrics; no example-level feedback to proposer. Limit release attempts (initially at most one final candidate per dataset version, refresh after use; emergency exception documented), log access, and retire/replenish consumed tests. Simply hiding labels is not sufficient when repeated metrics guide optimization [R4]. Never claim that freshly generated random seeds are equivalent to independent real-world validation.

Partition by participant, project/repo, source/harness family, time period and generator family where relevant. Keep the same participant/session and transformed copies out of both train and test. Separate simulator authors and validator recipes, plus real held-out workflows. Require a contamination audit, source dependency checks and no raw participant data committed to Git. Research outputs preserve negative findings and trial counts. If the release holdout is contaminated, mark invalid and block release rather than report optimistic results.

### 7.2 Reference for real productive struggle

Request organizer-approved rubric and authorized, minimized historical decisions if available. Historical rejection may represent ineligibility, incomplete work, program budget, policy changes, undeclared AI or insufficient challenge, not fraud. Store reason categories, reviewer rubric version, confidence, evidence scope, decision timestamp, participant consent/authorization and disagreements. Reviewer labels are noisy. Use independent reviewers blinded to candidate score where possible; adjudicate disagreements or preserve unknown. Do not automatically learn from appeal outcomes without reviewing actual reason and label suitability. No participant prompts in normal tracking; separate consented research studies may collect voluntary reference activity without changing credit or rewards.

Sample random projects/intervals in addition to risk-selected cases. Stratify by workflow, coverage, OS, tool, project category and experience where appropriate without collecting unnecessary sensitive attributes. If the program provides review labels selectively, record selection probabilities where known and do not estimate population fraud rates from that sample. Use inverse-probability weighting only when sampling probabilities are justified; report sensitivity and unweighted cohort counts. Track unknown reference time, reference agreement and coverage. A detector's own approved total is not ground truth for its successor.

### 7.3 Objective and release gates

For strict policy, with reference-labeled milliseconds, define `precision = TP_credit/(TP_credit+FP_credit)` and `recall = TP_credit/(TP_credit+FN_credit)`. Compute on actual elapsed-time overlap, not only episode counts. Separately measure unknown reference mass and attribution errors. For allowance-inclusive policy compare against explicit organizer reference including permitted allowance, not human-presence truth. Report absolute error and signed bias per project; report over-credit and under-credit separately so they cannot cancel. For integrity measure per-family error and abstention, not a fictional fraud percentage. For an unobservable pair, correct response is uncertainty; a confident unsupported conclusion is a failure even if guessed latent truth happens to match.

Use constrained optimization, not a single composite score:

1. No regression on protected accounting/security/privacy invariants.
2. Satisfy absolute precision/recall limits and do not cause unacceptable paired regression on legitimate work, including quiet/assistive/unsupported workflows.
3. No excessive unknown/referral burden (abstain on everything is not success).
4. Within cost, latency, review workload and collection limits.
5. Among candidates passing all gates, prefer higher validated legitimate-work coverage, lower false credit, lower review time and simpler rules.

Initial targets inherited from v3: >=95% precision, >=85% recall on qualifying human minutes, <=1% false credit during confirmed unattended activity in strict policy, >=3x reduction in median reviewer seconds per accepted hour. Set organizer-reviewed non-inferiority margins before comparing; initial proposed max 1 percentage point precision regression and 2 point recall regression *only if absolute gates remain satisfied*, and require separate cohort guardrails. These are proposal targets, not results. Use paired cluster bootstrap by participant/project and report confidence intervals; small cohorts remain inconclusive, not automatic pass. Need sufficient known unattended sessions to bound rare errors: even 0 failures among 300 independent binary trials gives only about a 1% one-sided 95% upper bound (rule-of-three approximation); adjacent five-second samples are correlated and cannot be counted as independent trials. Pre-register sample size and uncertainty. Stop release if label agreement is inadequate. Report p50/p90 reviewer time, inspection rate, time-to-decision, review reversals, and false credits/exclusions. Do not optimize reviewer time by hiding material issues.

### 7.4 Shadow and release lifecycle

- Candidate artifact frozen and hashed before independent evaluation; evaluator verifies exact code/config and data manifests. Signed gate report binds baseline and candidate, thresholds, versions, sample counts and results.
- Shadow only on authorized minimized production-shaped input; same watermark for paired comparison. Shadow outputs never flow into canonical ledger, external SDK, public profile, automatic sanctions or real investigation notifications.
- Observe a predeclared exposure window and sample threshold (proposal: at least one full week and representative coverage, longer when rare signals are involved). No promotion on duration alone. Material output changes get C2 classification.
- C0 can auto-promote only if internal, non-punitive, signed, gate-passing and preauthorized. C1 equivalent non-generated artifacts can follow approved operational procedure. C2 approval requires named authorization and release plan; C3 is prohibited to automation.
- Active version pointer update transactionally with expected previous version, policy compatibility and signed approvals. Canary for reliability; not a randomized reward-policy experiment. If an estimator changes totals, use approved effective epoch and explicit measurement version, not unequal hidden policy for different users.
- Automatic rollback on SLO regression, invariant failure, signature mismatch, unauthorized access, anomalous missingness or approved drift thresholds; restore previous signed compatible version. Preserve records for investigation within retention. Rollback of active pointer does not silently undo pinned external references; publish correction status and program webhook.
- New release is not proof of improvement outside the evaluated scope. Publish honest changelog with affected capability, limitations and whether totals change.

## 8. Ledger, API and reviewer experience

One canonical number remains the default. Use the exact v3 API schema and extend additively. Example fields (illustrative):

```json
{
  "project_id": "prj_example",
  "total_seconds": 45720,
  "policy_id": "strict-v1",
  "estimator_version": "1.1.0",
  "measurement_revision": "rev_42",
  "integrity_revision": "int_17",
  "status": "available",
  "provisional": false,
  "integrity_status": "no_material_issue_observed"
}
```

Do not replace existing v3 field names without migration. `integrity_status` is optional and authorized, never a public fraud grade; `no_material_issue_observed` means no material inconsistency found under current coverage, not that work is guaranteed legitimate. Other proposed states: `limited_evidence`, `reconciling`, `unresolved_data_conflict`, `not_evaluated`. The ordinary program UI displays hours and a short plain-language status only; hide technical detail behind optional inspect. A null total indicates genuinely unavailable measurement, not an automatic denial. Unresolved conflict in a particular group may prevent using that evidence under existing approved reconciliation semantics; it must not silently erase unrelated project hours. Where status may affect an external reward, changing its computation is C2.

### 8.1 Additive interfaces (route names follow actual v3 router)

| Interface | Contract |
|---|---|
| Existing project time / measurement reads | Same canonical total, explicit policy and revision, no alternative shadow reward metric |
| Existing measurement create/read | Freeze reference to exact input/cutoff, mapping, policy, estimator and ledger digest; idempotent, not a submission |
| Scoped evidence summary | At most top 3 material data reasons, affected time range, source coverage, last evaluation, optional drill-down |
| Scoped evidence details | Purpose + explicit grant, minimal affected intervals, reason and source type, expiration; pagination and access audit |
| Optional authorized program feedback | Adjudicated reference outcome, policy, confidence, source scope, stable external reference, correction linkage; never automatically changes user credit |
| Existing webhooks | Minimal revision invalidation, `measurement.superseded` or approved new integrity-update type; signed, no sensitive findings in payload |
| Admin research endpoints | Start/pause/cancel job, inspect synthetic cycle and gate summary, approve authorized release, rollback; no access to other users by default |

SDK addition: `time.get(...)` still returns `totalSeconds`, `policy`, `revision`; optional `integrity.status` and `estimatorVersion`; `evidence.summary(measurementId)` only with grant. Existing compatibility API must not silently map integrity to a fraud score or swap metric semantics. Signed measurement snapshots are tied to a program grant and exact date range; they do not grant new access to personal evidence. No `/submissions`, automatic award, or built-in program approval. Program-side reviewers remain responsible for consequential decisions. Users can inspect their own evidence, request correction or revoke disclosure through normal privacy interfaces. No routine request for explanation, quiz, CAPTCHA, or manual upload.

### 8.2 Stable totals and correction semantics

Maintain current global per-user ledger and frozen measurement references as v3. The estimator release ID is now a separate immutable digest from policy ID. Store the normalized input cutoff/digest, mapping version, algorithm and config, event-time range and ledger digest. Never recompute a frozen reference using a newer estimator and claim it was unchanged. For late evidence or bugs, publish a new revision with linked correction reason; programs choose whether to re-read under their own rules. A research finding is never written directly to the ledger. Apply approved policy and reconciler to all affected intervals globally, then materialize the new ledger atomically. Respect deletion and revocation: a frozen reference is not an entitlement to keep personal data forever. Keep lawful minimal tombstone/reference status where necessary; erase personal artifacts and block disclosure after authorization expires. Document that external programs may retain their independently authorized copy.

## 9. Cryptographic audit and privacy

Use established signing and hash libraries, not home-made signature functions. For internal release/measurement manifests use a canonical serialization, e.g. RFC 8785 JSON within documented numeric constraints, and a domain-separated signature using an established Ed25519 implementation and key IDs. Separate manifest signing keys from ingest keys and webhook HMAC secrets. Specify key rotation, revocation, verification against trusted key history, and explicit failure behavior. Sign only after verifying digests and permissions. A checksum is not a signature. An authenticated upload is not device attestation or proof of true human behavior.

For stronger append-only history, a Merkle log can provide inclusion and consistency proofs as in transparency-log designs [R7]. A signed root alone cannot prevent equivocation or truncation by a malicious server; require independently retained checkpoints or witness if making that claim. Do not claim full RFC 9162 compliance unless implemented/tested. No public log of minors' project events or unsalted low-entropy personal identifiers. Store minimal opaque artifact digests and non-personal release history; support deletion/redaction of private material. Hashes of sensitive data can still be personal or guessable. Encrypt sensitive data at rest with managed keys; access audited, grants rechecked at retrieval. Research uses aggregate metrics or approved minimized exports with lineage/deletion obligations; no indefinite raw trace memory, no participant identifiers in Git fixtures. Avoid retaining sensitive prompt contents or detailed code; v3's local transient feature policy remains unchanged. Addon never enables new local sensors by itself.

Threat boundaries: a modified open-source client can report false observations in real time. Signed server receipt proves receipt, not truth. Independent providers can corroborate specific facts but rarely prove who was at a keyboard. A coherent, unobservable fabricated history may be indistinguishable from legitimate work. Mitigate with accurate accounting, authorized evidence, uncertainty and external review where necessary, not covert surveillance or aggressive identity correlation. Fraud intent is not a model output.

## 10. Persistence and worker operation

Reuse v3 production tables for observations, global ledger, mappings, grants, measurements and outbox. Do not fork the time ledger. Add the following logical entities; actual DDL must follow the repository's migration and tenant conventions.

| Entity | Primary purpose / required constraints |
|---|---|
| `source_capabilities` | provider/source version, grant, supported fields, availability, assertion origin; unique source + contract version |
| `observation_provenance` | observation ID, field-level witness root, transport verification, dependencies; foreign keys or bounded reference validation; no cycles in derivation graph |
| `integrity_findings` | versioned data issue and resolution, affected scope, evidence expiry; unique fingerprint per input/revision/rule |
| `verification_jobs` | scoped question, grant, request digest, priority, lease, state, deadline, budget; unique idempotency key |
| `research_cycles` | objective, baseline, seed, frozen selection, state, version, budgets, result, parent, cancellation |
| `scenario_artifacts` (research DB) | normalized input, reference artifact ref (separately authorized), version, digest, family, namespace, split |
| `dataset_manifests` (validator-owned) | immutable dataset membership/version, access budget, expiry and provenance |
| `counterexamples` | minimized failure digest, reproduction manifest, status, related regression fixture, expiry |
| `candidate_versions` | artifact digest, parent, declared capabilities, generated-by metadata, effect class, state |
| `evaluation_runs` | fixed artifact and dataset digest, versioned metric definitions, per-family results, resource consumption, signed report |
| `release_approvals` | approver, artifact, policy, compatibility, gate report digest, expiry; immutable reference |
| `release_history` | active version transitions, rollback, effective epoch, outbox and reason |
| `research_hypotheses` | tested claim, results, uncertainty, negative outcomes; no permanent user profiles |

Schema rules: UTC integer duration units per v3; no nullable IDs used as implicit shared namespace; all production records bound to correct user/project/grant; stable source event identity includes source namespace, not arbitrary global client string; persistent uniqueness enforced in DB, Redis/cache never sole dedup authority. Same ID + same canonical payload is idempotent. Same ID + materially different payload creates a scoped conflict; do not choose first/last blindly. Provider-authenticated correction versions may explicitly resolve a conflict using a documented contract, without conflating legitimate updates with duplicate corruption. Use an atomic transaction to store evidence revision, conflict state, dirty range and outbox; do not acknowledge durable ingest before commit. Input metadata generated by transport verifier must never be overwritten by user-provided JSON.

### 10.1 Job leasing and crash safety

Use Postgres `FOR UPDATE SKIP LOCKED` claim with lease expiry, monotonically increasing fencing token, bounded attempts, and compare-and-swap finalization. A lease alone does not guarantee a single active worker after timeout; stale workers must be unable to commit. External calls can be at-least-once, so use provider-supported idempotency or read-only queries and deterministic result deduplication. Commit each stage artifact and state update together. Store next-run time and max budget. Cancellation is cooperative plus hard worker timeout; killing worker releases resources, not already committed results. Dead-letter on permanent failure, visible reason and safe retry controls. No cron job may run overlapping global promotion or exceed its quota. Avoid holding a DB transaction over a network request. Rollback and promotion acquire a single release lock and verify previous active pointer.

Illustrative worker logic:

```text
claim eligible job with fresh fencing token
check cancellation, deadline, remaining budget, live grants
load immutable inputs and verify digests
execute typed stage under quota in correct isolation domain
validate output schema, namespace and effect class
transaction: check fencing token + expected state + permissions
  persist output reference / result
  update stage and budget, enqueue next action
  append minimal operational audit event
commit; release lease
```

Use separate queues for critical ingestion/reconciliation, low-priority evidence verification, and research. Production always preempts research. Fail open for existing approved metric computation when lab is down; fail closed for new candidate promotion and unauthorized evidence. Data ingestion remains available when source-specific corroboration fails; mark coverage appropriately rather than stop every user's tracking.

## 11. Operating budget and deployment

The v3 estimate is $400/month for the reference 15,488 MAU and 109,759 tracked hours/month. That is a planning figure, not an invoice. The bounty's $500/month cap applies to all hosted components, including research, paid model APIs, extra artifact storage, provider costs and backup overhead. Avoid allocating all remaining headroom to the lab. Proposed revised planning envelope:

| Component | Monthly planning cap (USD) |
|---|---:|
| Base v3 service (including its contingency) | 400 |
| Research worker compute | 25 |
| Research DB/artifact storage and backups | 10 |
| Additional monitoring / transfer | 5 |
| Optional model experiments | 0 (off by default) |
| Additional reserve | 35 |
| **Total allocation** | **475** |

This leaves $25 below the bounty ceiling on paper. Check actual invoices and benchmark at 1x, 2x and 4x agent-heavy reference loads; if base cost exceeds allocation, reduce lab scheduling or disable optional work before compromising tracking. Do not pretend that local/user hardware research costs are zero if the organizer counts them. No extra processing burden on teenager devices beyond the v3 collectors. No continuously running GPU or LLM required.

Initial quota proposal: one research worker, 1 vCPU, 512 MiB–1 GiB RAM, maximum 1,000 routine cases per cycle, 10-minute CPU budget per scheduled cycle, total 2 CPU-hours/day, 2 GiB hot artifacts with deduplication, bounded artifact sizes and expiration. These are initial operating constraints, not a capacity proof. A larger offline validation job needs explicit quota. Research pauses at production queue delay > approved SLA, DB storage high watermark, resource pressure, forecast budget exhaustion, expired dataset authorization or failing health checks. Resume only after hysteresis. Production evidence queries use provider-specific rate limits and backoff; no bulk data acquisition merely for research.

### 11.1 Schedule and priority

| Work | Starting cadence | Trigger / stop |
|---|---|---|
| Exact normalization/reconciliation | event-driven | v3 dirty range queue; critical priority |
| Evidence resolver | event-driven/coalesced | material conflict with authorized source; bounded retries |
| Synthetic smoke suite | each build and daily | stop on critical invariant failure; freeze releases |
| Structured scenario generation | daily within quota | stop at saturation or budget |
| Counterexample refinement | event-driven when new reproducible failure exists | stop on no valid improvement |
| Full validation | per frozen release candidate | independent holdout budget; no repeat until pass |
| Shadow evaluation | while approved candidate active | exposure/sample gate and expiry |
| Drift and coverage check | daily/weekly | baseline by integration version; no automatic fraud labels |
| Research report | weekly or after significant result | actual measured artifacts; no invented metrics |

Drift monitoring uses version-aware aggregate distributions and change tests with minimum volume. New IDE or harness adoption, school holidays, offline uploads and program changes can shift distributions normally. Drift may invalidate calibration and trigger shadow experiments or temporarily disable a suspect inference path under approved fallback policy; do not turn it into a user-level suspicion score. Never automatically enlarge telemetry to resolve drift.

### 11.2 Operations UI

Keep one private admin screen with: live ingestion/reconciliation health, source coverage and resolver queue, latest validated counterexamples, active/shadow estimator versions, candidate gate status, current resource cost and controls. Link to reproducible artifacts and signed evaluation summaries. No leaderboard of suspicious teenagers, no fabricated model rankings, no display of raw prompts or unrelated participant histories. Users need only the existing dashboard, connection status and optional private explanation. Program developers need only the existing SDK and optional scoped audit. Do not create a separate submission/review dashboard. A candidate's failed gate is as useful to admins as its successful result.

## 12. Test catalog and go/no-go

All v3 tests remain required. These addon tests are new specifications, not executed production tests. The small experiment in Appendix A executes only a narrow subset of the underlying ideas.

| ID | Test / required result |
|---|---|
| I01 | Exact duplicate ingestion and reordered retries produce identical ledger and digest. |
| I02 | Conflicting same-identity payloads do not mint time or silently pick first/last; approved correction is separately versioned. |
| I03 | Client-supplied `provider_verified` field cannot change server authentication conclusion. |
| I04 | Forwarded copies of a source event share dependency root; no independent corroboration inflation. |
| I05 | Authenticated push proves push observation only, not reported commit time or human duration. |
| I06 | Offline backfill, timezone change, reboot, drift and out-of-order receipt preserve valid chronology or unresolved status. |
| I07 | Bounded inconsistent temporal constraints produce an auditable subset; solver timeout returns unknown. |
| I08 | Removing optional coverage cannot by itself produce an allegation of misconduct. |
| I09 | Same observations with distinct hidden intent receive same inference; ambiguity is represented. |
| I10 | Agent-only runtime is retained in analytics; strict policy credits no confirmed unattended human time. |
| I11 | Concurrent human work supported during agent execution is not discounted solely for AI use. |
| I12 | Task-local allowance uses unique basis, no overlapping credit across devices/projects, no task-splitting inflation; policy unchanged. |
| I13 | Reordering, identical replay, timezone representation and date partitioning preserve total milliseconds. |
| I14 | Disjoint date windows aggregate consistently before API rounding; pinned snapshots stay stable. |
| I15 | Research candidate cannot modify policy, allowed sensors, source grants, or production ledger. |
| I16 | Synthetic input cannot enter production DB through endpoint, import or queue. |
| I17 | Hidden reference and scenario identifiers are absent from candidate feature input. |
| I18 | Invalid scenario reference is marked unresolved, not counted as detector success/failure. |
| I19 | Legitimate counterpart fails candidate when it wrongly rejects quiet work or collaboration. |
| I20 | Minimizer preserves reference validity and same failure signature; reports budget-limited result honestly. |
| I21 | Fixed seeds, artifacts, engine versions and policy reproduce result. |
| I22 | Candidate source code cannot execute in production or retrieve network/secrets. |
| I23 | Restricted DSL rejects unbounded operators, unsupported fields, unauthorized actions and oversized configs. |
| I24 | Development worker cannot read release labels; repeated release attempts exhaust holdout budget. |
| I25 | Duplicate/related traces across dataset partitions invalidate evaluation. |
| I26 | Statistical uncertainty or insufficient cohort sample prevents an automatic quality claim. |
| I27 | Candidate that abstains on all cases fails coverage/recall gates. |
| I28 | Candidate that raises aggregate accuracy but materially worsens quiet-work recall fails gate. |
| I29 | A signed gate report cannot be reused for a changed artifact or policy. |
| I30 | Shadow output cannot reach SDK, user-facing status, production credit or real program notifications. |
| I31 | Non-equivalent status or hours change requires authorized release even when labeled C0 by candidate. |
| I32 | Stale worker after lease expiry cannot commit stage or release; crash resumes safely. |
| I33 | Duplicate jobs, cancellation and transient failures preserve idempotence. |
| I34 | Auto rollback restores last compatible signed estimator; history and pinned references remain intact. |
| I35 | Revoked grant between query and commit prevents evidence use and disclosure. |
| I36 | Research export/deletion lineage removes affected personal artifacts and invalidates affected manifests as necessary. |
| I37 | Reviewer without explicit project/range grant cannot inspect evidence or infer private source paths. |
| I38 | Malformed or tampered signatures fail; rotation and key revocation work under documented trust model. |
| I39 | Independent checkpoint verifier detects changed/truncated history within documented assumptions. |
| I40 | Drift caused by new editor version triggers investigation, not penalty. |
| I41 | Lab overload, model unavailability and disabled research do not interrupt tracking, SDK reads or SSE. |
| I42 | Total cost remains under bounty ceiling at reference workload; actual invoices and benchmark evidence retained. |
| I43 | Program integration retrieves a single total and policy/revision, no mandatory review UI or submissions. |
| I44 | User performs ordinary coding, AI usage and project switching without any add-on prompt. |
| I45 | No source data expansion, raw content upload or unrelated app observation introduced by research release. |
| I46 | Real trial measures error/recall and reviewer effort versus same-input Hackatime-like baseline and prior approved Tandem estimator. |
| I47 | Full repository tests, frontend build, migrations, license/dependency audit and restore drill pass before release. |

### 12.1 First proof of value

Demonstrate these in order:

1. A seeded synthetic trace produces a verified invariant failure in the baseline engine.
2. The worker minimizes it, finds a permitted declarative candidate or produces an engineering patch request, and records all evidence without operator guidance.
3. Independent validation confirms the fix on a distinct test dataset and legitimate controls. The release controller refuses a deliberately regressive candidate.
4. Shadow produces a paired output diff but cannot change canonical hours or externally visible status.
5. An explicitly preauthorized internal diagnostic promotion succeeds; a credit-changing candidate requires approval; rollback works.
6. A second cycle runs from the scheduler after restart, without the browser or developer present.
7. Separately show held-out real-session improvements in estimated credit precision/recall and lower review workload. Do not equate steps 1–6 with step 7.

## 13. Roadmap — do not lose the bounty race

**Phase A (foundation, parallel with v3 implementation):** inspect actual Tandem tree and pin baseline version. Make core replay callable without UI or network. Implement server-derived provenance and persistent idempotency, source dependency representation, integrity reason codes, and test isolation. Confirm current code/test status rather than copying the supplied fraud-popo audit. Gate: full core tests + I01–I14 with reproducible fixtures.

**Phase B (minimal autonomous improvement):** build generator, independent reference contract, seeded replay, minimized counterexample store, restricted config search, job scheduler and simple operational report. No LLM required. Gate: automatic failure discovery, correction proposal and independent evaluation end-to-end. Run with lab disabled by default in production until isolation/load tests pass.

**Phase C (safe continuous operation):** separate credentials and storage, holdout discipline, candidate registry, shadow evaluation, signed release manifests, effect classification, preauthorized C0 promotion, rollback, resource caps. Gate: I15–I41. No changes to canonical eligibility from research without governance.

**Phase D (real estimation improvements):** consented calibration, independently reviewed real traces, quiet-work and cross-tool coverage improvements, appropriate uncertainty bounds. Compare against prior Tandem, plain heartbeat and competitor-inspired baselines with pinned documented rules; no unsupported claim of exact competitor equivalence. Require actual held-out gains and organizer acceptance before new crediting rules are adopted.

**Phase E (optional research sophistication):** add constraint-guided scenario generation, adaptive curriculum or model-assisted proposals only if simple baseline has stalled and experiments demonstrate useful improvement per CPU-hour. If extra research fails to improve quality, cut it rather than delay adoption.

Parallel non-negotiables: v3 accounts, privacy, integrations, cross-platform support, one-number SDK, authorized Unified Projects DB pathway and 1,000 weighted projects remain the critical path. Do not ship a research dashboard instead of a functioning tracker. The addon is removable and cannot block day-to-day work.

### 13.1 Kill criteria

- No real reference labels or organizer rubric: continue accounting/integrity research only; no automatic productive-struggle policy claims.
- New feature fails paired validation or increases privacy risk: drop it, even if technically impressive.
- More false exclusions or materially lower recall in under-instrumented workflows: block promotion and prioritize legitimate cases.
- Costs or SLOs exceed limits: suspend research, reduce workload, preserve base service.
- No measurable increase in independently validated failures found or reduction in engineering effort: simplify research loop.
- Organizer rejects delegation allowance: keep strict canonical and personal agent-runtime analytics; research cannot change this decision.

## 14. What this actually contributes to Tandem

This is an improvement mechanism, not a second fraud product. It makes weaknesses discoverable before they become incorrect reward hours: source attribution bugs, duplicate credits, missing quiet work, unsupported adapters, inconsistent chronology, flawed inference and policy-bound accounting regressions. It also creates a reliable method for learning from real reviewer outcomes when authorized data becomes available.

What it cannot solve: distinguishing all unobserved human effort from inactivity; proving fraud intent; inferring personal difficulty solely from technical metadata; guaranteeing the truth of a modified client's observations; or securing bounty acceptance without validated evidence and the organizer's agreement. It does not promise that every research cycle improves the detector, or that synthetic accuracy predicts the real-world rate. There is no scientific justification to autonomously increase reward hours for unattended AI. Retain all agent runtime and evaluate the bounded allowance from v3 only if ZRL permits that unit.

## 15. Related work and verification boundaries

The proposed architecture is an engineering combination of established techniques, not a claim of unprecedented research. Source text is the supplied fraud-popo directive and the actual local Tandem PRD/TRD v3; the following external sources inform the refinements. Public research was consulted for related methods; no new competitor source audit or repository implementation audit was performed for this addon.

- [R1] Counterexample-guided inductive synthesis modulo theories, University of Cambridge repository: https://www.repository.cam.ac.uk/items/e0f2aa2a-af2b-4b9b-9429-6ff0a99a3559 — restricted synthesis and verification; here used for bounded rule search rather than arbitrary fraud semantics.
- [R2] Zeller and Hildebrandt, *Simplifying and Isolating Failure-Inducing Input*, IEEE TSE (2002): https://doi.org/10.1109/32.988498 — delta debugging; addon preserves the failure predicate and oracle validity.
- [R3] Dechter, Meiri and Pearl, *Temporal Constraint Networks*, Artificial Intelligence (1991): https://doi.org/10.1016/0004-3702(91)90006-6 — temporal interval constraints; Tandem restricts hard premises to justified observations.
- [R4] Dwork et al., *The reusable holdout: Preserving validity in adaptive data analysis*, Science (2015): https://pubmed.ncbi.nlm.nih.gov/26250683/ — adaptive evaluation leaks information; addon uses budgeted and fresh holdouts, not a claim to implement their differential privacy method.
- [R5] Geifman and El-Yaniv, *Selective Classification for Deep Neural Networks*, NeurIPS (2017): https://papers.neurips.cc/paper_files/paper/2017/hash/4a8423d5e91fda00bb7e46540e2b0cf1-Abstract.html — risk/coverage and abstention; no guarantee transfers to Tandem's changing distributions without validation.
- [R6] NIST AI Risk Management Framework 1.0: https://www.nist.gov/publications/artificial-intelligence-risk-management-framework-ai-rmf-10 — governance and evaluation concepts; no compliance certification claimed.
- [R7] RFC 9162, Certificate Transparency v2: https://www.rfc-editor.org/rfc/rfc9162.html — example of signed checkpoints, inclusion and consistency proofs; Tandem needs its own privacy-preserving threat model.
- [R8] SLSA build provenance: https://github.com/slsa-framework/slsa/blob/main/spec/build-provenance.md — bind artifacts to build provenance; no claim of achieved SLSA level.
- [R9] RFC 8785, JSON Canonicalization Scheme: https://www.rfc-editor.org/rfc/rfc8785 — canonical representation option for signed manifests; review implementation and number handling.

## Appendix A — Executed offline reference experiment

This experiment demonstrates only the mechanics of a bounded refinement cycle, not Tandem's real credit engine. It uses an intentionally flawed toy baseline, a two-switch candidate space and synthetic observations constructed under a declared fixture contract. It tests exact event identity conflict handling and transport-derived provenance. The `usable_seconds` output represents usable synthetic input durations, **not creditable human effort**. A provider-authenticated copy corroborates a record only, and `verified_transport` is a trusted test-fixture field; actual authentication is not implemented. The generated evaluation uses a different seed and wider case composition, but the same generator; it is not a sealed independently authored benchmark. The result cannot support any accuracy claim about actual fraud, productive struggle, legitimate-work recall or production reliability. No network calls, real users, real credentials, or live provider traffic were involved.

Run the following Python 3 code locally, or extract the fenced block to `tandem_addon_demo.py` and execute `python tandem_addon_demo.py`.

```python
"""Synthetic, offline test of a narrow integrity rule. Not the time engine."""
from dataclasses import dataclass
from itertools import product
from random import Random
from collections import defaultdict

@dataclass(frozen=True)
class Observation:
    event_id: str
    payload: str
    seconds: int
    claimed_source: str
    verified_transport: bool  # injected by trusted fixture; never from client body

@dataclass(frozen=True)
class Case:
    observations: tuple
    expected_usable_seconds: int
    expected_provider_events: int
    family: str

# Hypothesis space: explicit, bounded rule switches. No generated executable code.
def detector(obs, reject_conflicts=False, require_transport=False):
    groups = defaultdict(list)
    for e in obs:
        groups[e.event_id].append(e)
    usable, provider = 0, 0
    for group in groups.values():
        if reject_conflicts and len({(e.payload,e.seconds) for e in group}) > 1:
            continue
        e = group[0]  # intentionally order-dependent in the baseline
        usable += e.seconds
        # A verified provider copy corroborates the record, not physical human presence.
        provider += int(any(x.verified_transport for x in group) if require_transport
                        else e.claimed_source == 'provider')
    return usable, provider

def expected(c):
    return c.expected_usable_seconds, c.expected_provider_events

def score(cases, config):
    return sum(detector(c.observations,*config) == expected(c) for c in cases)

def generate(seed, n, holdout=False):
    rng = Random(seed)
    cases = []
    for i in range(n):
        # Fixture contract: IDs belong to one synthetic source namespace; intervals
        # do not overlap. Oracle totals derive from the predeclared fixture recipe.
        rows, seconds, provider = [], 0, 0
        for j in range(rng.randint(2,8) if holdout else rng.randint(1,4)):
            k = f'{i}:{j}'
            duration = rng.randint(1,60)
            legit = rng.choice([True,False])
            e = Observation(k, 'original', duration, 'provider', legit)
            rows.append(e)
            mode = rng.choice(['plain','repeat','conflict','verified_copy'])
            if mode == 'conflict':
                rows.append(Observation(k,'different',duration+1,'provider',False))
                continue # oracle: conflict fixture contributes nothing pending resolution
            if mode == 'repeat':
                rows.extend([e]*rng.randint(1,4))
            if mode == 'verified_copy':
                rows.append(Observation(k,'original',duration,'provider',True))
                legit = True
            seconds += duration
            provider += int(legit)
        rng.shuffle(rows)
        cases.append(Case(tuple(rows),seconds,provider,'mixed' if holdout else 'development'))
    return cases

# A narrowly defined integrity failure predicate independent of the candidate.
def conflict_failure(obs):
    conflict = any(x.event_id == y.event_id and (x.payload,x.seconds)!=(y.payload,y.seconds)
                   for x in obs for y in obs)
    if not conflict:
        return False
    # A single conflicting group must not contribute; use only this group for this property.
    if len({x.event_id for x in obs}) != 1:
        return False
    return detector(obs,False,True)[0] > 0

def reduce_case(obs):
    # Single-record deletion minimizer; 1-minimal, not global minimum in general.
    obs = list(obs)
    changed = True
    while changed:
        changed = False
        for i in range(len(obs)):
            trial = obs[:i]+obs[i+1:]
            if conflict_failure(trial):
                obs,changed = trial,True
                break
    return tuple(obs)

def main():
    dev = generate(21,500)
    configs = list(product([False,True],repeat=2))
    winner = max(configs,key=lambda c:(score(dev,c),-sum(c)))
    # Evaluated after selection; separate seed and wider composition only,
    # not independent real data or an operationally sealed holdout.
    evaluation = generate(903,1000,holdout=True)
    print('development',[(c,score(dev,c)) for c in configs],'/ 500')
    print('selected',winner)
    print('evaluation baseline',score(evaluation,(False,False)),'/ 1000')
    print('evaluation selected',score(evaluation,winner),'/ 1000')
    assert winner == (True,True)
    assert score(evaluation,winner)==len(evaluation)
    ex=(Observation('x','a',10,'provider',True),)*3+(Observation('x','b',11,'provider',False),)*2
    reduced=reduce_case(ex)
    assert len(reduced)==2 and conflict_failure(reduced)
    assert detector(reduced,*winner)==(0,0)
    print('counterexample records',len(ex),'->',len(reduced))
    rng=Random(44)
    checks=0
    for c in evaluation:
        x=list(c.observations); rng.shuffle(x)
        assert detector(x,*winner)==expected(c); checks+=1
        assert detector(x+x,*winner)==expected(c); checks+=1
    print('metamorphic assertions',checks,'passed')
    # Same observable trace, distinct latent human involvement: deterministic
    # inference cannot classify both correctly. Abstention is the valid answer.
    observed=('agent_started','focus_unchanged','agent_finished')
    worlds=[(observed,'quiet_evaluation'),(observed,'unattended')]
    assert worlds[0][0]==worlds[1][0] and worlds[0][1]!=worlds[1][1]
    print('indistinguishable-world witness: passed')

if __name__=='__main__':
    main()

```

Actual output from this run:

```text
development [((False, False), 121), ((False, True), 265), ((True, False), 265), ((True, True), 500)] / 500
selected (True, True)
evaluation baseline 89 / 1000
evaluation selected 1000 / 1000
counterexample records 5 -> 2
metamorphic assertions 2000 passed
indistinguishable-world witness: passed
```

Interpretation:

- Four candidate switch combinations were evaluated on 500 generated development cases. Both checks were selected.
- The selected candidate matched the fixture reference in 1,000/1,000 evaluation cases; deliberately weak baseline matched 89/1,000. These numbers reflect deliberately chosen fixture distribution and simple semantics, not a fair competitor comparison.
- A five-record failing case was reduced to two records under the defined single-group failure predicate.
- 2,000 reorder/replay assertions passed. A matched-trace witness demonstrates why latent human activity is not identifiable from agent runtime alone.
- Not implemented/tested: live scheduler, full Tandem interval engine, provider authentication, SQL, policy changes, formal solver, sealed independent validator, signed releases, production shadow, real fraud detection or accuracy on human effort. All are specified work, not completed features.

## Appendix B — Implementation handoff

Implement this addendum inside the existing Tandem project; inspect the actual repository first and do not create a new branded project. Keep the public product name Tandem. Treat the attached fraud-popo directive as design input, not an instruction to edit that separate repository. Use the v3 PRD/TRD as the primary product and API contract and this addendum as the research/integrity extension. Begin with Phase A/B; do not ship empty endpoints, pretend metrics, fabricate provider access or call the system self-improving until a real automatic cycle can be reproduced. Record every decision, test, failed hypothesis and blocker. Protect one canonical project total, all recorded agent runtime, the user privacy boundary and YSWS-owned submissions throughout implementation.

Definition of done for the first addon release: one real, scheduled, isolated failure-driven improvement cycle runs end-to-end, demonstrates a defensible correction, preserves benign behavior on independent validation, survives restart, cannot mutate official time or privacy policy without the appropriate approval, and remains below the measured operating budget. The separate bounty-quality claim requires actual data, organizer approval, all original requirements and 1,000 qualifying weighted projects.
