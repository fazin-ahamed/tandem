# Tandem
## Complete product requirements, technical requirements and adaptive productive-work measurement specification

**Version:** 4.0 proposal · 6 December 2026  
**Repository baseline:** [`fazin-ahamed/tandem`, v3](https://github.com/fazin-ahamed/tandem/tree/d2461c07f17f7ba5baf16c879dffdfedd4b0314b), commit `d2461c07f17f7ba5baf16c879dffdfedd4b0314b`  
**Status:** implementation handoff and research specification; not a deployed model, approved policy, or empirical accuracy claim.  
**License:** AGPL-3.0-only for Tandem-owned software; maintain all third-party notices.  
**Scope:** this document supersedes the architectural, measurement and rollout recommendations of the prior PRD/TRD v3 and autonomous integrity addendum where they conflict. The existing source and migrations remain authoritative for already deployed API behavior.  
**Identity:** Tandem is the only product name. No separately branded engines or subsystems.

---

## 0. Executive decision

Build Tandem into a passive measurement service that learns what meaningful human-directed development looks like from the sequence of real project activity, rather than equating time with keyboard activity, prompt length, agent runtime or failed tests.

The public product remains simple: install once, work normally, view your project hours. Programs authorize access through OAuth and fetch one canonical time figure per project and date range. They own submission, reward and appeal decisions; Tandem does not become a submission platform or require users to answer quizzes, start timers, upload proof routinely or respond to challenges.

Internally, distinguish observations, inferred behavior, policy eligibility and credited time. Preserve the entire observed human and autonomous agent timelines, even when part of the activity is not eligible. Replace hardcoded definitions of meaningful work with a learned, calibrated temporal and task model. Keep a deterministic, auditable accounting kernel for conservation, deduplication, provenance, policy gating and reproducibility. Adaptive means learned and improved across versioned releases, not random or secretly different for each calculation.

The intended difference from Hackatime, Kairos, Steer and other entries is not simply using Rust, measuring prompts or providing agent duration. It is a measurable combination of:

- Contextual inference of human engagement across editors, terminals, browser previews, research, agents and project artifacts.
- Recognition of meaningful development objectives, including experiments, learning, successful first attempts and failure without eventual success.
- Assessment of human ownership and productive delegated execution without requiring continuous supervision or assigning an arbitrary universal AI discount.
- One simple, versioned estimate with inspectable evidence and frozen measurement references.
- Autonomous, isolated research that discovers both under-credit and over-credit, proposes improvements, independently tests them and promotes only authorized changes.

**Non-negotiable distinction:** a minute during which an unattended agent performs useful work is not a minute of observed human effort. It may count as policy-authorized delegated development credit if Hack Club explicitly agrees. Until then, retain the published strict human-time metric, show delegation experiments to the owner only, and do not silently redefine API hours. The quality of a resulting project cannot establish how much human effort preceded it. Rowan's CS2 browser port motivates this design; his actual activity and time allocation are not known here.

### 0.1 Decisions at a glance

| Area | Decision |
|---|---|
| Core engine | Rust, pure and deterministic for fixed inputs, policy and model digest |
| Inference | Learned probabilistic engagement, task relevance, ownership and eligibility; start with interpretable tabular models plus temporal inference |
| Credit | One published figure per policy/range; bounded by non-overlapping wall time; distinguish actual human time from weighted delegation |
| Agent time | Record all observed runtime, useful execution and waiting; no default global per-day discount as definition of meaning |
| Data | Rich task-scoped semantic and structural features, transient local content processing only with informed permission |
| External programs | Native REST, OAuth, SDK, measurement pins, webhooks, compatibility routes; no submissions |
| Improvement | Server-side automated experimentation, candidate selection, sealed evaluation, shadow and controlled promotion |
| Hardware | Windows, macOS, Linux, including low-spec devices; no mandatory local LLM, screen recording or kernel driver |
| Deployment | Existing v3 Rust/Axum/SvelteKit/PostgreSQL architecture; bounded research workers |
| Approval | ZRL/program authority defines eligibility; maintainers authorize changes to official hours and data collection |

### 0.2 What is not guaranteed

This specification does not claim that a passive tracker can read someone's mind, prove that an open-source client is truthful, objectively measure intellectual difficulty, infer unobserved activity, or guarantee the bounty. The task is statistical measurement under limited observability. Some situations remain indistinguishable even with excellent telemetry. Calibration, privacy, coverage, reviewer agreement and release control are core product requirements, not optional polish.

# PART I: PRODUCT AND CURRENT STATE

## 1. Baseline: what actually exists in v3

This section is grounded in the GitHub branch inspected at the pinned commit, including the source files listed below. Build/test claims are from the repository's own build record; they were not independently rerun for this document. The earlier hosted beta and the v3 replacement are distinct: do not infer that the new Rust services are live because the README describes a hosted beta.

| Component | Observed v3 state | Decision |
|---|---|---|
| `crates/events/src/payload.rs` | Typed allowlisted events: focus, presence, human activity, prompts, interventions, runs, tools, waiting, changes, terminal, checks, preview/research, Git/CI and health | Extend compatibly; do not replace indiscriminately |
| `crates/engine/src/lib.rs` | One integer-time engine, dedupe, input/ledger digests, policy/version, independent agent-runtime summary | Preserve as accounting baseline |
| `crates/engine/src/reconstruct.rs` | Fixed input holds, bridges, reading windows, liveness, agent operation progress/repetition | Keep raw reconstruction and hard exclusions; add learned candidate generation |
| `crates/engine/src/credit.rs` | Non-overlapping allocator, task involvement, strict and allowance modes | Introduce weighted interval mass and versioned eligibility; preserve old ledger compatibility |
| `crates/engine/src/policy.rs` | TOML versioned policies, approval state; strict, task-linked, diminishing allowance | Separate authority policy from model artifacts |
| `crates/engine/src/loops.rs` | Check failures and subsequent attempts, actor distinctions; no new credit from loops | Generalize to objectives; loops become optional evidence, not a gate |
| `crates/daemon/src/observe.rs` | Hook adapters, prompt filtering, tool categories, keyed operation signatures, local resource links | Add task-scoped features, more careful attribution |
| `crates/daemon/src/attribution.rs` | Preview attribution via local listener; research attributed to a single recently active project | Improve link confidence and task context without general browsing collection |
| `crates/server/src/reconcile.rs` | Dirty-user reconciliation, published plus shadow ledgers, revisions and atomic persistence | Extend identity with model/feature/calibration artifacts |
| `crates/server` / SDK | Account pairing, scoped OAuth, time reads, measurement pins, webhooks, compatibility; TypeScript SDK built per docs | Preserve external contract; add versioned metric metadata |
| `crates/research` | Seeded paired synthetic cases, reference validation, invariant checks, reduction, fixed diagnostic candidates | Extend to actual independent candidate training and feature search |
| `crates/research-jobs` | Durable research execution and isolated runner | Reuse job machinery, separate data permissions and validation |
| `apps/dashboard` | SvelteKit UI per build record | Keep interface and add meaningful insights, not a redesign prerequisite |

The v3 build record describes a Rust engine and server, dashboard, SDK and recorder built/tested to varying degrees. Its latest reported CI run on 5 December passed at commit `35d304f`, but this is not a fresh independent test report for the inspected branch head. It also explicitly lists gaps including live Hack Club identity verification, signed releases, low-spec hardware tests, Windows/macOS runtime tests and actual reference-scale hosting evidence. Some browser tests used throwaway Chromium with simulated idle time; this is not production platform parity.

### 1.1 Specific current behavior and criticism

1. **Strict credit:** the v3 published rule is `strict-v1`. The documented input hold is 20 s, two-sided gap up to 120 s, WakaTime heartbeats up to 120 s, and reading estimate capped at 120 s using 230 words/min plus a base. The README also describes older Python recorder rules; do not mix them with Rust v3 thresholds. These are timing approximations, not validated measures of learning.
2. **Delegation:** `delegated-v2` remains shadow. Direction precedes the run; evaluation within 24 h includes at least 60 seconds of task-linked activity other than bare clicks. Progress windows extend for 15 min after qualifying activity, a three-times human task cap applies, and eligible runtime diminishes in a 24 h rolling window (first 60 min at 100%, next 120 at 50%, next 120 at 25%). Repeated operations are excluded. The code's rolling window counts execution that could earn, not simply total runtime. This is a useful comparator, but rules favor certain chronology and can reward a slow runner until a cap binds.
3. **Problem loops:** documentation explicitly says they add no time and change no rate. `loops.rs` builds loops from failing checks and subsequent work. Check-centered evidence misses design, architecture, successful first attempts, manual visual testing and learning that doesn't produce an automated failure. An agent start can mark activity across open loops in the project; do not mistake that for a confirmed causal link. A new edit can reset tool repetition history; a new read/search is not independently proven progress.
4. **Prompt filtering:** `observe.rs` checks known automated markers, idle and exact per-task prompt repetition; from the third repeated prompt it can be classified automated. Repeating a valid requirement does not prove automation. Conversely changing an automated prompt does not prove human authorship. Use these as weak features alongside native provenance, not as a semantic verdict.
5. **Task identity:** harness conversation/session-derived IDs are an excellent starting anchor but may contain several objectives, and multiple conversations can serve one objective. Research slices may have project attribution without task links. Dynamic task linking is the missing capability.
6. **Progress versus success:** repeated legitimate tests and unsuccessful experiments can be useful. Neither new tool calls nor passing checks establish quality. Preserve result uncertainty and evidence dependence.
7. **Research:** `research/src/lib.rs` evaluates three predefined diagnostic rules in the inspected path, with alternatives marked mutation controls. No alternative in that set can become a promoted improvement under its current selection predicate. It is a valuable regression laboratory, not yet a learned measurement system. The test generator cannot supply human-struggle labels.
8. **Fractional credit representation:** v3's diminishing allocator assigns the credited amount to the earliest part of an eligible segment. If we use learned fractional eligibility, this can misrepresent date-filtered activity. New ledger must support weighted mass across a segment, not manufacture a contiguous block of fully observed human activity.
9. **Reviewer experience:** retain v3's measurement references; remove language implying users send a claim through Tandem from stale docs. Programs consume simple totals and decide rewards.

## 2. Product requirements

### 2.1 Definition of meaningful work

For the proposed policy, productive struggle is time during which a builder meaningfully engages in developing, investigating, learning about, deciding, designing, implementing, testing, evaluating or overcoming a project problem. The attempt can fail. The work may be manual or assisted. Difficulty is relative to the task and builder, not a ranking of programming languages, credentials or intelligence. A beginner learning a basic concept can be doing as legitimate work as an experienced engineer designing a compiler.

Define a second, explicitly different concept: **qualifying delegated development** is observed autonomous execution meaningfully connected to an objective the builder directs, owns and evaluates, and allowed by the approved program policy. This can occur while they are away. It does not change their historical human-presence state. Never call the combined estimate literal human hours.

A project may contain routine necessary work. Whether the program accepts it is a policy/label decision; no model should exclude mundane but essential tasks by imposing technical prestige. High-quality output alone is neither sufficient nor necessary for credit. No requirement for errors, numerous edits, large token consumption or high complexity.

### 2.2 User journeys

| Persona | Experience and acceptance |
|---|---|
| New builder | Install with clear permission manifest, pair account, automatic project recognition, first activity appears without pressing Start. Installation rollback and uninstallation restore user config. |
| AI-heavy builder | Prompts, agent execution, manual review, experiments and project previews are tracked independently; no automatic penalty merely for AI use. Pending delegated tasks update after evidence arrives if permitted. |
| Manual builder | Same credit standard; ordinary coding, design, research, first-try success can count; no requirement to use AI. |
| Quiet/assistive/remote builder | No keyboard-rhythm biometric or speed ceiling as guilt; use project and source context; missing data remains uncertainty; expose coverage and correction. |
| Program author | Authorize app, choose project, request one total and optionally pin it; use SDK/webhooks. No obligation to adopt Tandem's UI or new submission pipeline. |
| Reviewer | Normally see one total, policy and freshness/coverage status. Expand on demand for targeted evidence. No mandatory interpretation of every sensor. |
| Operator | Clear ingest/reconciliation health, isolated experiment controls, candidate registry, replayable release history, rollback and cost limits. |

### 2.3 Features and priorities

P0: robust passive tracking, project identity/mapping, time ledger, human/AI runtime breakdown, live private dashboard, account/permissions/deletion/export, WakaTime coexistence, Git links, program SDK/API and pins, supported OS releases, source coverage, no default content capture, AGPL release, reference-scale cost proof. P0 also includes the consented pilot and comparison needed to support any bounty accuracy claim.

P1: semantic feature adapters, task graph, learned engagement inference, calibrated meaningful-work and ownership classification, adaptive delegation shadow, targeted evidence, model registry and research controller, additional common AI harness integrations, low-overhead browser/preview integration. Promote only if evidence supports the new model; do not block a working tracker on a large Transformer.

P2: optional local project history and comprehension insights, design-specific adapters, cloud/remote agent providers, further operating systems, federated research only if justified by privacy and utility. No screen capture required. No new mandatory UI prompts or challenges during routine work. No arbitrary productivity ranking or punitive streak.

### 2.4 Dashboard and user feedback

Keep the current Tandem visual identity and dashboard. Main card: one canonical project total with a plainly named metric, policy and freshness; drill-down for human vs shared vs agent-only activity, coverage, and pending estimates. A private session view explains how the estimate was built, problem-solving episodes, learning/research, test/preview activity, and evidence limitations. Secondary agent analytics: union of runtime by project, optional sum of agent machine-hours explicitly distinguished from wall hours, harness/model, autonomous vs supervised execution, operation categories, revision and evaluation coverage. Provide charts of days, projects, languages, editors, OS, sessions and user-chosen goals. No default public exact activity times or sensitive repository names. Optional opt-in leaderboard is secondary and must not use unsupported scores or encourage unhealthy hours. Show the model's estimate and confidence status, not a moral judgment or intelligence score.

### 2.5 Bounty requirement mapping

| # | Requirement | Implementation / proof |
|---|---|---|
| 1 | AGPLv3 | License client, server, engine, SDK and owned integrations; notices and network source offer |
| 2 | Actual productive struggle | Held-out labeled sessions; calibrated eligible minutes; organizer-approved delegation definition |
| 3 | Intrinsically motivating | Private project and AI work insights; voluntary retention outside rewards |
| 4 | Passive | No routine prompts/timers; five-minute sessions and project switches tested |
| 5 | Central server, accounts, public-by-default profiles, projects, Git, real time | Existing v3 base; minimal pseudonymous public profile subject to organizer/youth privacy approval; detail private |
| 6 | Privacy friendly | Data contract, consent, source sanitization, retention, network capture tests, deletion |
| 7 | All models/harnesses or plugin approach | Open typed adapters, coverage flags, tested popular harnesses and browser fallback |
| 8 | Windows/macOS/Linux low-spec | Runtime tests and measured signed installation, CPU/RAM, offline recovery |
| 9 | Trustworthy time | Accuracy/recall, invariants, known absence and integrity separation, no claim of tamper-proof sensors |
| 10 | External audit | Scoped read-only measurements, evidence, random/risk sampling, correction and pin history |
| 11 | <= $500/month at 15,488 MAU / 109,759 hours | Workload replay, real invoices, storage/backup/bandwidth/research budget |
| Acceptance | 1,000 weighted projects in official Unified Projects DB | Authorized integration and organizer-confirmed counts, not local folders or installs |

# PART II: MEASUREMENT AND LEARNED INFERENCE

## 3. The measurement contract

The system receives imperfect observations `O`, reconstructs time boundaries and evidence graph `G`, estimates latent states `Z`, and applies a policy `P` to derive credit. The label is a policy-conditioned estimate, not an objective universal measure of effort. Record uncertainty in the result. All times UTC epoch integer milliseconds; use half-open spans `[start,end)`. Monotonic clocks help reconstruct local ordering; server receive time does not prove occurred time. Separate event time from observation time and evaluation cutoff.

The states of interest are distinct:

- Human: direct implementation, planning, prompt composition, investigation, evaluation, research/reading, quiet reflection, supervised waiting, unrelated, absent, unknown.
- Agent: computing, generating, tool execution, active experiment, awaiting permission, external queue, paused, finished, failed, unknown. Multiple agents may run simultaneously.
- Objective: meaningful problem-solving/learning, routine project work, irrelevant, unresolvable; independent of success and technology.
- Ownership: evidence of direction, understanding/application, evaluation, meaningful integration or rejection; unknown when evidence cannot resolve it. Do not require every stage in every task.
- Integrity and coverage: authenticated transport, device claim, independently witnessed artifact, inferred relation, conflict, unknown. Trust is not a single global rating of a person.

### 3.1 Why not one classifier of "good work"?

A single score conflates missing sensors, task challenge, human engagement, delegation, and actual policy. It may classify all agent runs as bad, punish users on unsupported OSs, or award large outputs without ownership. Train multiple heads, then estimate the *joint* eligibility event. Avoid multiplying separately calibrated marginal probabilities as if independent. A high-confidence agent runtime and high-confidence task ownership are not independent evidence of human presence. Hard constraints establish what is impossible; learned estimates handle what is plausible.

### 3.2 Observational ambiguity and the limits of inference

Two builders may have indistinguishable traces while one is learning and one is merely repeating instructions. A user-controlled device can fabricate events before signing them. A verified CI run proves a pipeline ran, not who thought about it. An impressive demo establishes artifact behavior, not intellectual effort. A failed test may be artificial, and a useful failed experiment may not leave a commit. Do not increase collection indefinitely to resolve fundamentally hidden states. Represent missing, uncertain and conflicting data distinctly; use an authorized policy fallback or defer a decision, never substitute assumptions as facts.

## 4. Evidence graph and task reconstruction

Use an object-centric temporal graph inspired by object-centric process mining [R1]. Each event can relate to project, task, resource, run, check, external witness and device at once. Events are immutable observations; task edges are versioned inferences, not causal facts. No graph database initially: bounded per-project working sets in Rust (`petgraph` or compact adjacency lists) and PostgreSQL tables for summarized edges.

### 4.1 Objects and edges

| Object | Identity and relationship |
|---|---|
| Project | stable UUID, versioned workspace/repo mapping, owner-controlled aliases |
| Objective | opaque local ID, predicted boundaries, optional coarse category, associated tasks |
| Human action | observation, project, actor basis, activity, duration, source |
| Agent task/run | parent/child, model/harness, lifecycle, liveness, operation IDs |
| Resource | scoped keyed opaque token, category, version fingerprint where allowed |
| Check/experiment | target opaque ID, result, scope, observer, artifact relation |
| External witness | provider, authorized object, receipt timestamp, provenance |
| Inferred edge | links-to, precedes, follows, affected, evaluates, same-objective, depends-on, contradicts; confidence, basis and model version |

Hard edges: native run/operation IDs; explicit project mapping; same authorized provider object. Soft edges: nearby same-project events, shared resource, task similarity, matching check target, subsequent evaluation, context shift. Time proximity alone is weak. Record common-origin source groups (editor extension, local daemon, hook, shared provider). Two reports of one event do not multiply credibility. Unrelated actions may occur simultaneously in one repo; task inference should be able to leave them unlinked.

### 4.2 Algorithm (first production-capable proposal)

1. Normalize and sort events by effective time, stable source order and event ID. Dedup exact reports, isolate conflicting identities and preserve unknown clocks.
2. Establish candidate project and native run/session links. Use file/resource and check IDs as strong local anchors. Never inspect unrelated files to discover context.
3. Build sparse candidate edges within a bounded recent horizon (default 24 h for evaluation; open-task metadata may persist up to seven days if authorized). Candidate search via resource index, run ancestry, recent objective summaries, not all-pairs graph search.
4. Train a pairwise same-objective classifier using native links as weak positives, manually annotated joins/splits as supervised targets. Time gaps, same project and common resource alone cannot be ground truth. Do not treat all pairs without labels as negatives. Predict a calibrated edge likelihood, cap candidate degree (e.g. top 8 per event), reject incompatible project joins unless explicit workspace mapping says otherwise.
5. Use constrained segmentation (initially change-point model plus union-find over high-confidence compatible edges). Splits at semantic objective changes; merges across conversations only with corroborating links. Avoid transitive chaining that merges entire repository history: maximum temporal/structural diameter and complete-link checks for large clusters. Task IDs stay stable for published revisions; later merge/split makes a new graph revision.
6. Maintain online prefixes and finalized delayed-smoothing outputs. Later evidence may change interpretation of earlier observed intervals, not invent time or erase known absence. Use event-time cutoffs and reproducible delayed evaluation. Mark a delegated run pending until evaluated or horizon expires.
7. Derive task feature vector, sequence and uncertainty. Expose why edges were created with coarse evidence labels and opaque IDs. Never store reconstructed hidden text or an LLM's imagined objective as fact.

### 4.3 Recognized development patterns (not rigid gates)

- Implementation: requirement → change → integration/evaluation; direct first-pass work can be sufficient.
- Debugging: unexpected result → investigation → attempted change → feedback; failure may persist.
- Research and learning: exploration → concept/constraint → application or considered decision; missing later application does not imply no learning.
- Design: alternative/layout/interaction evaluation; preview observations can substitute for automated tests.
- Architecture: compare approaches, constraints, dependencies, decisions and follow-up integration.
- Experimentation: hypothesis → execution → observation → interpretation, including negative results.
- Delegation: human direction → relevant execution → meaningful evaluation, integration, revision or rejection. A single objective may encompass many runs.
- Maintenance/setup: necessary project operations and their context; not automatically unproductive because routine.

The model learns distributions of such patterns rather than requiring these sequences verbatim. No failure count, code volume, token count or time-to-approval can directly mint hours. Use task graph to associate evidence with time already observed.

## 5. Telemetry: exact collection changes

Tandem should collect enough meaningful signal to differentiate workflows without converting into a screen surveillance tool. The v3 event schema is a useful privacy boundary. Add a separately versioned semantic/structural feature contract. Every new field needs purpose, origin, lifetime, failure mode, privacy review, ablation value and permission manifest. No new telemetry automatically enabled by a trained model.

### 5.1 Default event inventory

| Signal | Source | Minimized record | Limitation |
|---|---|---|---|
| Editor heartbeat | WakaTime/local integration | project, editor/language/category/write/time | event does not prove human origin |
| Edit/navigation | editor adapter | activity span, opaque resource, category, actor basis, size bucket | programmatic edits may resemble human edits |
| Focus | OS/editor/browser | project surface and boundaries, capability | no universal Wayland access |
| Presence | user-session idle/lock/suspend | coarse transitions, sensor health | idle is not proof of absence; remote work separate |
| Prompt | supported native hooks | turn/run link, composition if measured, length bucket | no prompt contents; submit alone is not a duration |
| Agent lifecycle | hooks, allowed provider logs | run ID, harness/model if allowed, duration, liveness, completion | missing stop unknown, not infinite runtime |
| Agent tool | native tool events | category, operation ID, result, keyed repeat signature where allowed | new tool does not prove progress |
| Agent waiting | lifecycle/permission | reason category, start/end | distinguish queue from work |
| Intervention | native approval/interrupt/reject/review | kind, timing, task association, origin | click alone not proof of evaluation |
| Artifact | local observer | file category, opaque ID, change bucket, actor basis | no file bodies; differentiate actual changes from generated churn |
| Terminal | shell/editor integration | operation type, start/end, exit class, source | no command text, stdout, environment |
| Check | permitted tool classification | type, opaque target, pass/fail/ran, scope | pipeline status may not represent check result |
| Browser preview | permissioned localhost/project surface | interaction class, project ID, short duration | do not store URL/title or screen |
| Research | approved development/AI site adapter | project, category, span, task link confidence | ambiguous association stays unknown |
| Git and CI | local metadata and authorized webhook | repo/commit reference, timestamp/result, independent receipt if available | not proof of human effort |
| Source health | all adapters | capability, gaps, version, sanitized code | unavailable != zero |
| Device/project mapping | local | random IDs, approved display name, mapping revision | no hardware fingerprint or path upload |

### 5.2 Optional semantic and structural feature extraction (key addition)

Process raw prompt/response, tool parameters, local diff or selected project context **only transiently on device, in explicitly enabled supported integrations**. Do not add a full transcript collector. Existing hooks sometimes receive text; use it in the process that already receives it. Consent and separate adapters for any new access. Only closed vocabulary and bounded numeric fields leave the process; no free text, raw embeddings, extracted identifiers, excerpts or unkeyed hashes of sensitive strings.

| Feature family | Derived fields (illustrative) | Why / caveat |
|---|---|---|
| Intent | multi-label plan/implement/debug/explain/compare/test/revise/learn/other; confidence | a short prompt can be meaningful, classifier can be wrong |
| Constraints | bounded count of technical requirements, feedback reference, hypothesis/reasoning flags | count isn't credit; fabricated rationale possible |
| Specificity | reference to known project component/check via local opaque link; generic/repeated flag | don't reward verbosity or English fluency |
| Prompt provenance | measured composition, source-reported generated flag, local input corroboration, unknown | paste and repetition are not fraud verdicts |
| Evaluation | inspection/reference to changed component, preview/test, accept/reject/revise category | review can be visual or quick; no mandatory duration threshold |
| Structural change | bounded component/AST change categories, dependency edge changes, integration/revert indicator | parser unsupported => missing, no semantic ranking by language |
| Investigation | alternative/approach change, check transitions, experiment variation | not every investigation needs failures |
| Execution relevance | task-linked reads/edits/operations, operation progress vs wait, verified artifact relation | never equate token volume or runtime with quality |
| Continuity | resource overlap, objective edge, revision relation, confidence/missingness | correlated features share source group |
| Evidence | source origin, observed/inferred, clock quality, capability bitset | not a person-level trust score |

Initial extractor: Rust tokenization, constrained regex/lexical predicates and optional local shallow text classifier. Train/measure a small quantized classifier only if it meaningfully improves predictions over rules. AST features via lightweight tree-sitter or language adapters on changed files only, size/time caps and ignore rules. Do not install a broad language-model runtime by default. Never use screenshots/OCR, audio, clipboard, browser cookies, passwords, private prompts/diffs uploaded by default, detailed input patterns, personal attributes, biometrics or cross-user device fingerprinting. Do not read every repository or every browser tab. If transient content extraction is disabled, use existing event metadata and a separately calibrated model path.

### 5.3 Example feature record (proposed schema v2)

```json
{
  "schema_version": 2,
  "feature_schema_version": 1,
  "extractor_id": "local-intent-v1",
  "extractor_digest": "sha256:example",
  "event_id": "opaque-event-id",
  "project_id": "project-uuid",
  "source_event_ids": ["opaque-source-id"],
  "source_group": "harness-local",
  "task_link": {"id": "opaque-local-task", "basis": "inferred"},
  "features": {
    "intent": ["debug", "investigate"],
    "constraint_bucket": "s",
    "has_hypothesis": true,
    "references_observed_check": true,
    "similarity_bucket": "unknown"
  },
  "missing": ["composition_ms"],
  "observed_at_ms": 1796550000000
}
```

Use existing UUID and closed-label types, not literal example IDs. The actual schema must reject unknown fields, arbitrary strings, excessive arrays, invalid enum values and nonfinite numbers. Fixed category IDs prevent text leaks disguised as labels. Quantize confidence, keep it distinct from truth, include extractor version and observed/missing flags. A derived feature cannot override hard absence, authorization or source validity. Source-side sanitization before persistence/upload. Use separate encrypted local optional data only when user explicitly opts into a research session; normal tracking never requires storing content.

## 6. Model architecture and implementation sequence

The recommended architecture is modular, small and testable. Do not immediately train a Transformer or use an LLM as a judge. Build baselines and only increase complexity where held-out evaluation proves a gain.

### 6.1 Inputs and unit of prediction

Create non-overlapping elementary segments from actual observation boundaries, including known locks/suspend, focus changes, user/agent state changes, and a bounded maximum stride (initially 5–15 s). Use event-time slices, not one event = one minute. For each segment, build multiscale features: current event counts and intervals, 30 s/2 min/10 min context, task graph aggregates, source coverage, recent agent phase, change/evaluation evidence and missingness. Retain time span lengths; sparse segments are preferable to dense 5 s records persisted forever. Separate training feature extraction for online prefixes and delayed finalized contexts; never let an online prediction use future events.

### 6.2 Models and targets

| Component | Initial model | Target / output |
|---|---|---|
| Human engagement | CatBoost multiclass + duration model | probabilities over mutually exclusive human states, including unknown |
| Temporal inference | hidden semi-Markov model (HSMM) | state duration and transitions; smooth evidence-supported quiet intervals |
| Task link | shallow gradient boosted classifier | same-objective edge confidence; cluster with constraints |
| Task context | CatBoost multilabel / structured features | meaningful investigation, decision, implementation, evaluation; uncertainty |
| Delegated relevance | tabular classifier over run/task sequences | relevant execution vs redundant/queue/unknown, plus ownership |
| Joint policy-conditioned estimator | calibrated stacked classifier or direct multinomial head | expected eligible interval fraction under a named approved policy |
| Optional next step | compact temporal Transformer | learn longer-range event and task context if baseline saturates |

Train using duration-weighted examples, user/project-level grouping and explicit missing labels. Use proper scoring rules (log loss/Brier), duration error, calibration metrics, and constrained decision objective. For an uncertain state, preserve `unknown` instead of imputing human/agent. For model interpretation, use feature-group ablations and stable coarse reason codes. Feature attribution is not causal proof.

### 6.3 HSMM: why and how

An HSMM models explicit state durations instead of the geometric durations implicit in a standard HMM [R2]. Useful for reading, reflection, evaluation, and variable agent tasks. Use semi-Markov segments with learned emission scores from observable context, discrete duration distribution per state, constrained transitions and hard observation masks. Model inference must not bridge known unrelated focus or confirmed absence. A user may be thinking with no input; quiet does not mean away. Inference cannot assign arbitrary time to unobserved offline gaps. Vary duration distributions by observed task/surface context, not protected demographics or a secret individual behavioral profile. Hierarchical pooling across workflows is acceptable; per-user adaptation only opt-in, bounded, and validated so rewards don't depend on historic privilege or practice. No typing rhythm or behavioral biometric.

Initial implementation: 8–12 human states, bounded sparse candidate durations, dynamic programming for log-domain forward/backward and Viterbi, duration parameters trained with annotated intervals. Complexity approximately O(T K² D) for dense state/duration exploration; cap D and window length, exploit sparse transitions. Benchmark latency and memory, use streaming windows and carry boundary state. Run on server first using minimized events; local optional inference only if the performance budget is met.

### 6.4 Temporal Transformer (experimental, not launch dependency)

If graph/tabular/HSMM models cannot capture necessary long-range structure, evaluate a 4-layer encoder, width 128, 4 heads, FFN 512, sequence 512–1,024 event tokens with relative time/log-gap encoding, source coverage mask, project/task links, role embeddings. Rough starting size 1–3M parameters depending on vocab/heads. No raw text in server sequence. Use PyTorch for offline training, export fixed model with ONNX or a compact Rust-compatible representation. INT8 only after parity and calibration tests. Compare against CatBoost, HSMM and a small temporal convolution/GRU at equal budgets. Do not claim that parameter count ensures client RSS or model accuracy. Model never directly controls filesystem or agents.

Self-supervised objectives: masked event type prediction, time-gap bins, task link prediction, next phase, contrastive matching of native run links with carefully chosen negatives. These learn development structure, not true difficulty. Supervised heads must be trained/validated on independently labeled meaningful work. Do not train against Tandem's old hours as truth; use them only as baseline features or weak labels explicitly marked and ablated. Prevent target leakage from reward status, reviewer identity and later code changes not available at prediction time.

### 6.5 Adaptation versus reproducibility

Freeze each release: exact feature schema, extractor digest, training-data manifest, model weights, calibration object, inference implementation, metric definition, rule version, rounding and policy. Same normalized observations, cutoff and release must reproduce the ledger. Quantize output to integer fixed-point (e.g. parts per million), use deterministic ordering and test golden vectors on supported architectures. If floating-point inference differs across hardware, server is authoritative and quantization/tolerance must be explicitly verified; no claim of bit parity without tests. Adaptation is via new candidate versions and approval, never silent live reinforcement from increasing reported hours. Do not optimize a particular user's credit to satisfy their preferred number.

## 7. Adaptive crediting: the canonical figure

### 7.1 Separate policies from estimates

The model estimates observable work states and calibrated eligibility under an approved policy. Policy defines what categories may count. It is not the model's job to decide whether Hack Club pays for unattended execution. Maintain `strict-v1` exactly as the current production baseline until a new authorized release. Create owner-only shadow policies `learned-human-v1` and `learned-delegated-v1` (proposed identifiers); do not expose through legacy public program endpoints. If organizer approves a delegation-inclusive definition, publish under a distinct metric name such as `human_directed_development_time_estimate`; do not relabel it `actual_human_time`. If organizer chooses strict only, the adaptive model improves human estimation and preserves autonomous project execution as analytics. Exactly one canonical policy for program API unless an explicit negotiated metric/version request is supported.

### 7.2 Mathematical contract

Let `I_i=[a_i,b_i)` be disjoint elementary segments in a user-global ledger, duration `d_i=b_i-a_i`. Determine at most one eligible project owner per segment, using explicit evidence and coverage; competing equally plausible ownership remains unresolved. Agent runtime is separately unioned per project and across the user; summed machine-hours are analytics only. A known human activity in Project B occupies that time for allocation purposes; no delegation allowance for Project A can overlap it. Multiple agents on the same project or different projects cannot multiply personal credited wall time.

For project `p`, let `Z_i` be mutually exclusive state classes including eligible human, qualifying delegation, routine/unqualified, unrelated, unknown, and absence without qualifying delegation. In a strict policy only eligible-human mass contributes. In a delegation-inclusive policy both eligible-human and policy-eligible delegated mass may contribute. Model joint probabilities over allowed classes, calibrated to independently adjudicated duration labels. Define

```
w_i = E[eligible fraction | O, G, approved policy, model version]
0 <= w_i <= 1
C(p, R) = sum over segments owned by p of weighted eligible duration intersected with R
sum_p C(p, R) <= length(R)
```

This estimates eligible elapsed time; it is not a physical measurement of every individual second, an arbitrary productivity multiplier, or a guaranteed lower bound. A weight of 0.8 means the model estimates 80% eligible mass for this segment under this policy. If a model estimates only a binary event probability, duration-weighted calibration is required before using that probability as fraction. Keep probabilities for human/delegation separate in internal diagnostics; never multiply independent marginal scores without joint calibration. Use an explicit unknown lane and policy fallback for unsupported evidence. On a no-data range return null/limited per API semantics rather than fabricating zero or high-confidence credit.

**Important correction to earlier proposals:** simply applying `q_i` to time is not enough. Validate that the output is calibrated to actual eligible *duration*, not just task labels or reviewer approval of whole projects. Do not imply `w=0.8` proves which 80% of the interval qualified. Do not truncate to earliest 80% as if it were observed contiguous time.

### 7.3 Exact fixed-point ledger

Use ppm integer weights and deterministic cumulative rounding across queries. Segment credit from any clipped range is difference of prefix integrals. For fixed `weight_ppm`, segment start `s`, `F(t)=floor((clamp(t,s,e)-s)*weight_ppm/1_000_000)`. The contribution to `[u,v)` is `F(v)-F(u)`. Keep multiplication in checked i128 in Rust. This avoids rounding each arbitrary date query separately; splitting and joining a range is additive. Reconcile all relevant projects globally before filtering by grant/range; otherwise two apps can each see duplicated time. For two internal lane weights, constrain sum to <=1,000,000, allocate one total prefix and derive lane reporting from a documented consistent apportionment convention; official total must not depend on the sum of independently rounded display values. Aggregate ms first, convert to integer seconds using documented prefix/boundary convention or expose ms as optional exact field. Avoid claiming additive independently floored seconds; pin rounding contract for SDK. See appendix for an executed arithmetic-only prototype.

New storage: weighted spans with start/end, project, weight_ppm, allowed lane, evidence reason, model/graph/policy digest, status. Preserve old v3 contiguous spans as weight=1,000,000. SQL range exclusion still prevents overlapping owned segments; no schema permitting overlapping credit across projects. Do not split at midnight to reset a credit rate. Store aggregate day totals by UTC for efficient lookup, exact range clipping for partial days. Calendar time-zone conversions happen in SDK/UI explicitly.

### 7.4 Human-state inference and evidence precedence

1. Known lock/suspend means no local human engagement, unless independently observed valid remote interaction is explicitly linked; known pause stops collection per user's choice. A lock is not evidence a cloud agent stopped.
2. Direct evidence of work on another project prevents claiming human engagement or overlapping delegated credit here.
3. Direct observed activity is strong evidence of engagement but not automatic evidence of challenge. Do not make missing actor attribution equivalent to manual authorship.
4. For plausible same-task reading and reflection, infer duration from the HSMM, supported by focus/output/context and surrounding actions; no arbitrary unlimited lookback. Missing focus support widens uncertainty; fallback based on measured coverage, not universal zero.
5. Evaluate task context jointly with engagement. A valid short intervention can be significant; avoid counting its frequency as minutes. Routine work eligibility follows policy; don't gate all manual coding on test loops.
6. Unknown/ambiguous segments use a validated fallback (initially existing strict baseline for legacy sources, marked limited), or no automatic extra credit when there is no admissible evidence. A low confidence model must not retroactively erase previously pinned totals.

### 7.5 Delegated execution: what replaces the daily staircase

The goal is to recognize productive, human-owned delegation even when unattended. A builder might design a major system, let an agent implement it for hours, return and test/refine the result. A generic overnight run with no ownership/evaluation is different. Do not impose 100/50/25% solely based on time of day or how long the person used AI earlier. Do not reward agent inefficiency, number of tool calls, model tokens or impressive artifact size.

For a run or task-linked segment, estimate these joint properties:

- Is the run actually executing relevant project work, or waiting, stalled, redundant or unknown?
- Is its objective meaningfully connected to the builder's direction/learning/engineering work?
- Does evidence establish ownership, including meaningful evaluation, integration or a justified rejection? A valid negative result can qualify; a passing test generated solely by the agent is insufficient ownership evidence.
- Is this interval eligible under the authorized policy and not occupied by other credited work?

Use calibrated joint delegated eligibility weight (or policy-approved task-level duration target refined by interval evidence). Model must distinguish observed runtime from inferred relevant execution. In shadow, compare with strict, v3 diminishing, full agent-runtime and several bounded models. Pending delegation is not credited merely because a run is still going. Delay finalization until evidence horizon or a stable evaluation event; horizon initial 24 h, configurable and validated. Late evaluation can produce a new provisional revision while raw evidence is retained, never rewrite a pinned measurement. Pending or expired task remains unknown or uncredited according to policy, not labeled abandoned or fraudulent just because a connector failed.

**Anti-inflation safeguards:** require a real observed execution interval, task link, policy approval, evidence of ownership and non-overlap. Deduplicate same operation/resource observation; allow legitimate repeated experiments with changed state. Do not accept a progress flag generated solely by a model or a new tool call. Exclude known queue, permission wait, sleep/stall and unrelated operations from delegated execution candidate by default; supervised necessary waiting may have an approved human category. Compare to equivalent completed task trajectories and label deliberately slow execution pairs; never estimate counterfactual "manual hours saved" as credit. Use task-bound allocation limits and a global safety ceiling only if organizer-approved and validated; no unbounded multiplier, no resets per conversation, no claim that all residual slow-agent incentive can be eliminated from a time-based metric. If a slower run yields more time under an elapsed-time policy, that is a remaining policy tradeoff, not a solved problem. Learn relevance, not compute throughput.

Do not learn a rate that is a proxy for agent brand, expensive hardware, output size, or user history. Two semantically equivalent traces on different harnesses should produce similar estimates within validated uncertainty. A large complex browser game isn't inherently more deserving per minute than a novice project. More project progress is evidence, not an entitlement to hours.

### 7.6 Illustrative cases (not model outputs)

| Observed scenario | Desired inference behavior |
|---|---|
| 2 h human planning/testing + 6 h substantial unattended agent execution, later evaluated | strict counts supported human component; delegation shadow may count a substantial relevant fraction of the 6 h if policy allows; no predetermined number |
| Same duration, one vague prompt and unreviewed overnight generation | record all agent runtime; little human evidence, delegation pending/unqualified unless ownership established |
| 30 min quiet debugging without edits, later meaningful observation | infer only supported engagement; do not require a commit or passed test |
| 60 min manual work on B while agent runs on A | B has priority for the same elapsed time; A retains runtime analytics, no double credit |
| Four parallel agents execute for 1 h | one hour elapsed execution union, up to four machine-hours analytics; never four credit hours |
| 20 min failed experiment, no output shipped | potentially meaningful; failure/learning can be eligible; no automatic reduction based on success |
| Browser tool unsupported or offline session | coverage limited; fallback or uncertainty; no automatic dishonesty |
| Rapid valid approval / repeated instruction | may indicate expertise or task context; not sufficient to conclude superficiality |

No fictional Rowan estimate is presented as fact. The model must be tested on real examples of AI-heavy development rather than tuned to produce a pleasing number for one anecdote.

# PART III: LEARNING, CALIBRATION AND AUTONOMOUS IMPROVEMENT

## 8. Obtain defensible labels without interrupting normal users

The biggest risk is not insufficient model capacity; it is absence of an agreed target and representative labels. The bounty announcement specifically says that many rejected hours were not fraud: the person was not pushing themselves or did not properly declare AI. Historical overall approval outcomes are useful context, but they cannot be treated as precise ground truth at the minute level. A project that receives a 50% reduction may contain excellent and poor intervals, have policy-specific exclusions, or have been affected by inconsistent review. Do not assign every event in such a project a label of 0.5.

### 8.1 Four separate datasets

| Dataset | Required content | Allowed use | Not allowed |
|---|---|---|---|
| Accounting simulator | Generated known timelines, exact overlaps, duplicate/reordered events, source dependencies and clock bounds | Verify mathematical invariants and counterexample robustness | Infer human effort from simulated truth |
| Consented observational traces | Minimized events, feature versions, source coverage; optional separately consented contextual annotations | Self-supervised event/graph representations | Treat unlabelled telemetry as automatically eligible or fraudulent |
| Annotated pilot | Observation plus adjudicated interval/task labels, uncertainty, rubric version | Train and evaluate engagement, ownership, eligibility | Use ordinary users as unaware experiment subjects |
| Historical program outcomes | Authorized deidentified decision records and reason categories, if available | Weak labels, reviewer policy learning, sampling and disagreement analysis | Infer intellectual ability or turn old denials into confirmed fraud labels |

Maintain a dataset registry with ID, collection purpose, approved access, consent scope, acquisition period, schema, creator, provenance, quality report, deletion reference, split membership and hash. Use random research subject IDs, separated from login identifiers. Pseudonymization is not anonymity. Minimize timing and project details before research ingestion; cohorts must be authorized and age-appropriate. Do not sell or share traces or send private data to third-party model APIs. Synthetic datasets never enter production event tables.

### 8.2 Pilot plan

Start with 30–50 consenting builders as a feasibility cohort, not a basis for claiming population-level 95% precision. Recruit across Windows/macOS/Linux, low-spec systems, common and less common harnesses, manual/agent-heavy workflows, experience levels, visual projects, research-heavy development and assistive/remote workflows. Obtain necessary youth consent/permissions; optional independent observation only in agreed sessions. No research participation required to earn ordinary program credit. Aim initially for 100–200 observed project hours, paired with real traces and diverse session types; expand based on cluster-level uncertainty and coverage, not an arbitrary count. Offer clear withdrawal and deletion choices, including how derived datasets and future model releases are affected.

Create observation rubrics that separate:

1. What was observed: user present, direct interaction, output evaluation, investigation, known absence, agent runtime, relevant artifact event, coverage gap.
2. What is inferred: actor identity, same-task relationship, meaningful direction, ownership, evidence of challenge or learning. Each can be unknown.
3. What qualifies under named policy: eligible duration for human work, eligible delegated duration if approved, disallowed and unresolved durations; no default deduction for AI.
4. Confidence and rationale: short coded reasons and optional voluntary deidentified context; never require a developer to narrate every action during normal use.

Research observer and participant feedback can help distinguish quiet thinking from waiting; collect it only with consent. Reviewers label windows independently while blinded to Tandem scores and, where possible, tracker identity. Use at least two reviewers on a meaningful overlapping sample, adjudicate disagreements without forcing false consensus, and record votes/rubric version. Reviewers assess a beginner's work under the same policy, not compare raw complexity. If reviewers cannot reliably agree, resolve the rubric before training a more complex model. Report disagreement by workflow and evidence level. Do not claim accuracy beyond the reference standard's reliability.

### 8.3 Example annotation schema

```
annotation_id, research_subject_id, trace_id, graph_revision
interval_start_ms, interval_end_ms, objective_id_optional
human_state: enum or unknown
observed_actor_basis: enum
meaningful_context: yes / no / uncertain
ownership: supported / unsupported / uncertain / not_applicable
agent_state: enum or unknown
relevant_execution_fraction: [0,1] or null
eligible_human_ms: integer or null
eligible_delegation_ms: integer or null
policy_id, rubric_version, observer_id_pseudonymous
reason_codes[], annotation_confidence, recorded_at
```

Check labels obey duration bounds, no overlap of separately eligible lanes, and policy restrictions. If a window cannot be reliably split, mark a duration interval or uncertainty, rather than inventing a precise label. Use interval/partial labels in loss or exclude from hard metrics, report exclusions explicitly. Keep user-provided account of their own session separate from independently verified evidence. Annotator notes must not include unnecessary personal information.

### 8.4 Splits and evaluation

Group by builder **and** project lineage, not individual events. Shared repositories, copied traces, repeated sessions, near-duplicates and related participants must not cross development and evaluation groups. Use chronological separation for future workflow drift, hold out an entire harness/version family, and hold out scenario generators for synthetic evaluation. Keep train, tuning, calibration and sealed release tests distinct. Use only tuning results to choose feature sets/architectures; calibration set for final calibrators/thresholds; sealed tests accessed through an independent validator with access budget. Do not iteratively optimize to a repeatedly opened holdout. Refresh independent evaluation cohorts and document leakage audits.

For time estimation, compute per-builder/project absolute error, signed bias, duration-weighted Brier/log loss, calibration reliability by predicted fraction, precision/recall at any policy acceptance threshold, and coverage/abstention. For uncertain labels report bounds and sensitivity; do not silently drop hard cases to improve metrics. Cluster bootstrap confidence intervals at builder/project level (not millions of correlated five-second windows as independent samples). Small cohort or subgroup sample: mark results inconclusive, do not claim generalization. Compare paired predictions on identical trace cutoffs, with identical policy definitions.

## 9. Calibration, uncertainty and release metrics

### 9.1 Baselines to beat

- Existing strict-v1 published ledger.
- Existing delegated-v2 owner-only shadow ledger.
- Plain WakaTime heartbeat coverage on the same events.
- Human-only engagement estimator that excludes agent-only execution.
- Count-all-observed project wall time (a deliberately generous baseline, not a recommendation).
- Competitor implementations when licenses and actual versions permit offline replay. Document exact commit, adapter assumptions, differences in input availability, and metric semantics. Do not force a focus tracker to predict a different policy without stating that mismatch.

Evaluate both common-feature parity and native end-to-end systems: a richer sensor suite may explain gains even without better inference. Ablations remove semantic features, graph edges, temporal smoothing, cross-source corroboration, delegation head, and source-coverage features separately. If a simple model performs equally well, prefer it. Do not keep a Transformer, solver or expensive local classifier because it sounds impressive.

### 9.2 Selective inference and fallback

Fit calibration maps on independent labels: isotonic regression for well-supported binary/fraction outcomes, logistic/temperature scaling for sparse groups, or other validated methods. For expected duration, evaluate observed fractional outcome versus predicted fraction using duration weights. The public single figure can still carry a coverage status and freshness; internal uncertainty intervals and calibrated error estimates are available to authorized programs on demand. Confidence should be tied to outcome reliability, not model certainty alone.

Use selective prediction: when the relevant coverage/uncertainty is poor, use the approved fallback model or mark a limited estimate, not a fabricated precise result. If entire project association is unresolved, no allocation is safe. Learn-to-defer research [R3] is relevant to multiple expert reviewers, but the program still controls review; no extra participant workflow. Risk-control techniques [R4] require their assumptions and validation distribution; do not claim distribution-free accuracy on arbitrary new harnesses or users. In particular, do not label a confidence interval a formal guarantee if exchangeability or shift assumptions are not met.

### 9.3 Proposed engineering go/no-go metrics

These are targets, not results or organizer-approved thresholds. Confirm the acceptable trade-off with program authorities and the pilot rubric before release.

| Metric | Initial target / rule |
|---|---|
| Automatically eligible human-minute precision | >=95% point estimate; report builder-cluster confidence interval; no claim of achievement unless prespecified lower bound and coverage pass |
| Recall of legitimate human work | >=85% on labeled supported population; report missing coverage separately |
| Absolute project-duration error | >=25% relative reduction versus v3 strict on same strict labels, or justified non-inferiority if review/time gains substantial |
| AI-heavy undercredit | >=30% reduction in signed shortfall versus appropriate policy-matched baseline; measure both over- and undercredit |
| Confirmed unattended false human credit | <=1% of known absent local intervals under strict policy, with explicit remote exceptions validated |
| Delegated duration calibration | independently labeled under approved policy; report reliability, MAE, excess and shortfall; no strict-vs-delegation cross-policy victory claim |
| Conservation | zero duplicate credited wall time, negative time, range inconsistency, invalid weight; all property tests |
| Reviewer effort | target >=3x reduction in median reviewer seconds per accepted hour, paired blinded comparison; no increase in erroneous decisions; report p90 and referral rate |
| Fairness/coverage | no material regression across tested OS, harness, workflow, low-interaction and assistive groups; prespecify margins/sample sizes; inconclusive groups remain limited/shadow |
| Routine interruptions | zero mandatory tracking interactions after setup |
| User trust | consent comprehension, opt-out success, correction path, voluntary retention; no optimizing for artificially increasing hours |

Report false-positive anomaly rates separately from time-estimation metrics. An integrity flag is not fraud. Precision alone is insufficient: a model rejecting everything may be perfectly precise yet useless. A mean error can conceal severe bias against particular workflows. Compare reviewer time while controlling for cases and label policy; not simply count clicks or output graphs.

### 9.4 Honest uncertainty in the API

The canonical total is an estimate under a named policy and revision. Return `status` such as supported/limited/conflicting/unavailable using evidence coverage and validated error conventions. Do not expose a binary fraud or trust verdict from a classifier. A limited project can still have a nonzero estimate; a true zero is different from missing data. Use a null total only when meaningful computation is unavailable and document compatibility fallback behavior. Pending delegated tasks can appear in owner analytics; no speculative official hours. Do not surface private uncertainty breakdown to public profile. Corrections and policy upgrades create new revisions; prior measurement pins remain as-of records until expiry/deletion.

## 10. Autonomous research that actually improves Tandem

Retain and expand the existing Rust research library and job worker. The attached earlier autonomous integrity directive has valuable mechanisms: paired synthetic cases, formal invariants, failure reduction, bounded synthesis and independent promotion. It also risks overengineering, self-labeling and silent policy drift if adopted wholesale. Tandem needs four distinct experimental tracks:

| Track | What can be automated | What cannot be concluded |
|---|---|---|
| Accounting correctness | generate traces, verify conservation, clock/order/replay properties, shrink counterexamples | real human behavior accuracy |
| Evidence integrity | source/provenance contradictions, calibrated anomalies, benign lookalikes | user dishonesty solely from an anomaly |
| Engagement/task inference | train candidate features/models from consented labeled data, detect under/overcredit | ground truth from model's own output |
| Policy-conditioned eligibility | compare candidates to independent approved rubric, simulate policy trade-offs | autonomous authority to redefine eligibility |

### 10.1 Durable cycle state machine

```
observe -> prioritize -> generate/sample -> validate dataset
 -> evaluate baseline -> find failures -> minimize -> diagnose
 -> propose candidate -> train/build -> independent validation
 -> shadow -> authorization gate -> release or reject
 -> monitor -> rollback if required -> archive -> repeat
```

Use existing `crates/research-jobs` and PostgreSQL leased jobs; no browser session required. Every cycle records unique ID, parent, objective, hypothesis, data manifest, split/seed, baseline/candidate release, evaluation budget, code/artifact digests, metrics with intervals, failure cases, release decision and limitations. Implement leases, fencing tokens, attempt count, retries with exponential backoff, dead letter, crash recovery, idempotent commit, pause/resume/cancel, resource limits and per-job wall-clock cap. A worker lease expiry cannot double-publish a candidate. Result artifacts must be schema/size checked; path traversal/symlink/archive bombs rejected. Reproduce using pinned dependencies and immutable input manifests.

### 10.2 Counterexample search

Start with deterministic property-based tests (`proptest`, seeded traces), then grammar-aware scenario generation, paired benign/manipulated cases, structured evolutionary search for diverse failure signatures, constraint-guided generation for temporal edge cases and delta debugging to minimize counterexamples. A reduced failure must preserve its validated preconditions and failure signature; do not reduce into an invalid trace. Keep original and reduced scenario, exact seed, reference truth, expected and actual results. Use optional model assistance only to propose closed-schema synthetic cases or research hypotheses; no unbounded shell/network credentials or production traffic. Never send attack traffic to real users or Hackatime. Never modify real event histories as a research operation.

The independent oracle checks formal time/identity/provenance properties and hidden simulator truth; it must distinguish ambiguity from violation. A synthetic case in which the observer lacks any way to identify actual hidden manipulation is an uncertainty benchmark, not a missed-detection failure. Never let the detector see scenario labels, generator secrets or reference fields. Maintain separate legitimate edge-case corpus (quiet reading, repeated valid commands, remote work, offline sync, collaboration, accessibility, slow hardware, imported Git history) so a candidate cannot improve simply by becoming stricter.

### 10.3 Genuine candidate generation

The v3 current candidate loop evaluates a tiny fixed set of diagnostic rules. Extend it in stages:

- Phase A: restricted typed rule/feature DSL with allowlisted operators, bounds, schema, monotonic and conservation constraints. Search parameter values and feature subsets against development data. Mutation controls remain ineligible candidates; real candidate configurations must be explicitly declared as such.
- Phase B: objective-guided feature discovery and CatBoost/HSMM training on approved datasets. Register candidate with exact manifest; compare cost, bias, error, calibration, coverage and reason stability. Optimize within fixed approved policy and resource bounds.
- Phase C: optional compact temporal model, only if simpler models fail. Use shadow predictions and independent labels from authorized review outcomes; never self-train on unverified production scores as truth.
- Phase D: optional coding-agent proposals in isolated branches for concrete defects. Produce patch, failing case, measured impact, tests and rollback. Code changes undergo maintainers' review; no unrestricted auto-deployment. Keep candidate generators unable to modify release criteria, sealed evaluation or privacy manifest.

Schedule experiments by unresolved failure family, expected improvement, frequency/impact, fairness risk, novelty, cost and confidence. Start deterministic priority queue; consider bandit or quality-diversity methods only with measured benefit. Keep persistent negative findings so cycles do not repeat failed ideas. A daily schedule is a budgeted operating policy, not a requirement to train every day. Stop/idle when no useful data or budget is available.

### 10.4 Governance, shadow and promotion

Separate permissions physically and logically: production ingest and reconciliation service; research read-only approved deidentified snapshot access; candidate builder; independent validator with sealed datasets; authorized release signer. Research containers have no production credentials, default no network, read-only inputs, strict CPU/memory/time/disk limits, and isolated output directory. Repository build experiments require separate sandbox and no untrusted package credentials. Keep simulated events in a separate database/schema/account; enforce a server-side guard rejecting synthetic source IDs in production, not only UI convention.

Shadow outputs must never enter program endpoints, leaderboard or official pinned measurements; owner can opt into clearly labeled experimental analytics. Only preauthorized non-consequential diagnostics or proven equivalent performance changes may auto-promote after hard gates. Anything changing canonical credit, trust/coverage flags that affect rewards, access scopes, policy definitions, telemetry or retention requires explicit authorized review and a new signed manifest. Automated rollback restores previous approved pointer; do not rewrite historical pins. Record why candidate accepted/rejected. No automatic bans, revocations, public accusations or reward actions. The program owns those decisions.

Release gates: all formal invariants; dataset leakage/consent audit; frozen benchmark and fresh independent test; no false-positive regression beyond prespecified tolerances; no subgroup regression without mitigations; model artifact signature/hash; inference deterministic golden vectors; resource caps; stable API/rounding; rollback rehearsal. A candidate's self-reported success is not evidence. When real labels are insufficient, research may improve synthetic correctness and diagnostics but **must not claim improved productive-struggle accuracy**. Shadow can collect disagreements for authorized research, not force users to submit explanations.

### 10.5 Drift monitoring

Track source version and capability changes, event rates, missingness, task-link confidence, unknown states, over/undercredit against sampled consented labels, calibration, reviewer reversals and costs. New distribution is not fraud. Trigger investigation and targeted validation rather than immediate retraining or punishment. If new extractor/harness is unsupported, keep version-specific fallback. Detect whether model accuracy degrades for newly popular workflows; run a bounded recalibration experiment or revert. Keep historical performance dashboards with sample sizes and actual executed results, not fabricated percent improvements.

# PART IV: TECHNICAL DESIGN

## 11. Architecture and exact stack

Keep the v3 modular Rust workspace and existing SvelteKit dashboard. Do not introduce a Go server, a second submission backend, or mandatory Python on clients. Build the learned components as optional versioned additions. Reuse existing account, SDK and ledger infrastructure. No Electron, Kubernetes, Kafka, or mandatory Redis. Only split services when profiling or isolation requires it.

```
WakaTime / IDE / harness hooks / scoped browser / OS / Git / CI
                           |
            Rust per-user recorder (source-side minimization)
            SQLite outbox + local project mapping + health
                           |
                  authenticated batched HTTPS
                           v
            Rust / Axum API + PostgreSQL event storage
                           |
             durable dirty-user queue / reconciliation
                           v
     normalize -> reconstruct -> sparse task graph -> features
                           |
             versioned model inference + policy gates
                           |
         deterministic weighted allocation + ledger revision
                           |
    SvelteKit dashboard / OAuth REST SDK / pins / scoped evidence

  Isolated research workers -> candidate registry -> validator
                       -> shadow ledger -> authorized release
```

| Layer | Choice |
|---|---|
| Daemon/CLI | Rust, `tokio`, `clap`, `serde`, `rusqlite`, `notify`, `reqwest` + rustls, `tracing`, `keyring` |
| Pure engine | Rust, integer time, existing `span`/policy crates, `petgraph` if needed, typed feature schema |
| Semantic extraction | Rust closed-vocabulary parser, optional tree-sitter changed-file analysis, small locally benchmarked classifier |
| Inference | CatBoost trained offline, export supported fixed representation/ONNX after parity; Rust HSMM; optional PyTorch/ONNX temporal model |
| Backend | Axum, Tokio, Tower, SQLx PostgreSQL, migrations, SSE, durable leased jobs |
| Web | Existing SvelteKit, Svelte, TypeScript, Bits UI; Tailwind, Lucide, ECharts only where existing design/needs justify; static delivery if current app supports it |
| Browser extension | Existing extension; WXT/TypeScript for cross-browser builds where migration justified; Native Messaging |
| SDK | Existing TypeScript SDK first; Python/Ruby/Rust wrappers as adoption needs; OpenAPI contract |
| Research | Rust `proptest`, `rand_chacha`, optional Z3 isolated worker; Python NumPy/Polars/scikit-learn/CatBoost/Optuna/PyTorch only for offline research |
| Release/ops | Existing CI, Docker/Compose and current deployment manifests; Caddy for self-hosting; Postgres backups, Prometheus/Grafana or existing lightweight monitoring |

Pin dependency versions and licenses after inspecting existing lockfiles and compatibility; do not blindly introduce all named libraries. Avoid bundling heavyweight inference runtime in the daemon unless resource tests support it. Prefer server-side inference on minimized features first. Local semantic extraction must be bounded and fail-open for development tools. An offline user can still record and see provisional baseline; canonical learned credit reconciles after sync. If offline local prediction is later needed, export a compact signed model and enforce parity against authoritative server.

### 11.1 Proposed repository changes

| Existing path | Implementation work |
|---|---|
| `crates/events/src/payload.rs` / `lib.rs` | Add separately versioned task/feature records and source-basis metadata; strict decode, backward compatibility; validate raw text cannot enter schema |
| `crates/daemon/src/observe.rs`, `attribution.rs`, browser/editor adapters | Minimized semantic extraction at existing hook boundary, native objective links, source coverage; relax exact-repeat verdict into provenance features where supported |
| `crates/engine/src/reconstruct.rs` | Retain hard event/lifecycle reconstruction; separate candidate evidence from timing heuristics; learned human durations in shadow |
| `crates/engine/src/loops.rs` | Keep existing check loop output; general task graph provides new context; do not silently reinterpret old loops |
| `crates/engine/src/credit.rs`, `span.rs`, `lib.rs` | Add weighted ledger version and exact prefix integration, hard gates, global reconciliation, preserve v1/v2 policy outputs |
| `crates/engine/src/policy.rs` | Versioned allowed categories and fallback, artifact approval and policy identifiers separate from inference parameters |
| New `crates/features` / `crates/inference` | Pure normalized graph/feature construction; small model inference interface, golden vectors; no network/data collection side effects |
| `crates/server/src/reconcile.rs` and time/overview routes | Pin release manifest, atomic learned shadow revisions, exact range aggregations, access checks, no shadow exposure to apps |
| `crates/research`, `crates/research-jobs` | Split generators/oracle/candidate trainer/validator, job manifests, model registry, drift and experiment control |
| Existing `sdk/typescript` | Add typed metric/model/version/status fields without breaking old clients; integration examples and contract tests |
| `apps/dashboard` | One total, owner-only experimental comparison, coverage controls and targeted evidence; preserve existing design |
| `migrations/`, `policies/`, `docs/` | Add compatible migrations and model policies; update stale Python/Go and claim-based docs once replacement is released |
| `research/` (new if needed) | Training scripts, annotation schema, dataset manifests, model card templates, calibration/benchmark scripts; no private data committed |

Create modules only when implementing actual behavior. No empty directory scaffolds or placeholder UI metrics. Do not copy competitors' AGPL code without complying with license/attribution; compare independently and preserve notices. No repository changes are made by this specification.

### 11.2 Model interfaces (illustrative Rust)

```rust
struct ReleaseId {
    engine_digest: [u8; 32],
    feature_digest: [u8; 32],
    model_digest: [u8; 32],
    calibration_digest: [u8; 32],
    policy_digest: [u8; 32],
}
struct SegmentEstimate {
    start_ms: i64,
    end_ms: i64,
    project: ProjectId,
    eligible_human_ppm: u32,
    eligible_delegated_ppm: u32,
    unknown_ppm: u32,
    coverage: Coverage,
    reasons: Vec<ReasonCode>,
}
trait InferenceModel {
    fn release(&self) -> &ReleaseId;
    fn predict(&self, graph: &TaskGraph, features: &FeatureBatch)
        -> Result<Vec<SegmentEstimate>, InferenceError>;
}
// The allocator validates probabilities, policy/absence/overlap gates and
// release identity; it never lets model output directly create time.
```

Treat this as interface intent, not compiling source. Runtime validates sum of exclusive masses, range, known project ownership, finite output before quantization and model/schema compatibility. Unknown/failure returns approved fallback and status; model cannot bypass hard gates or change privacy permissions. Version reason codes and retain readable mappings. Keep model artifacts content-addressed and signed by release authority; verify before use. No arbitrary Python pickle loading or untrusted dynamic code in production. Export format compatibility and output parity must be tested. Atomic active-release pointer; each reconciliation job captures one release before processing.

## 12. Cross-platform installation and integration

Support a native per-user daemon, offline queue, CLI, optional lightweight tray/settings; no root runtime or kernel hooks. Installation asks once for source scopes, displays reversible changes, preserves existing hooks/config and registers autostart only with consent. Pause actually stops observation; resume records new boundary. A user can exclude project, revoke integration, delete local data, disconnect account and export. Hook work bounded/asynchronous (target p95 <50 ms) and never blocks a coding tool if Tandem fails.

| Platform | Target implementation | Acceptance risk |
|---|---|---|
| Windows 10/11 x64 | `windows` Win32 foreground/session idle, per-user startup, session lock, Credential Manager, Native Messaging registry, signed installer | v3 runtime and browser host/lock gaps; test real devices, SmartScreen |
| macOS Intel/ARM | `objc2` / NSWorkspace, Core Graphics idle, LaunchAgent, Keychain, signed/notarized installer, scoped permissions | v3 actual runtime and lock testing incomplete; no screen recording needed |
| Linux x64 | X11 where permitted, logind/D-Bus, compositor IPC for Niri/Hyprland/Sway where exposed, GNOME/KDE opt-in adapters, systemd user/XDG autostart | generic Wayland lacks universal focus; fallback to editor/harness/browser |
| Remote/WSL/SSH/container | paired authenticated source, explicit workspace mapping, remote run and local interaction association | remote runtime is not human presence; no shell history scraping |
| Cloud agent | authorized provider events / supported adapter, explicit execution and waiting states | local client cannot invent off-device activity |

Minimum launch matrix: Windows x64, Linux x64 X11 + at least common Wayland workflows, macOS ARM and Intel. ARM Windows/Linux later, mobile later under OS restrictions. Test actual supported OS APIs, not just cross-compilation. Make fallback visible, not shameful. Do not turn unsupported focus into a reason to reject all work. Measure per-core CPU, RSS, disk writes, wakeups, hook latency, startup, battery where possible, old Windows laptop and typical device. Proposed targets idle RSS 10–25 MB, active <50 MB before optional local inference, average <0.5–1% one core, no GPU, tracker install <25 MB where achievable, bounded local outbox default 100 MB. Model processing budget must be measured, not assumed from parameter count.

### 12.1 Harness coverage and parity

| Integration | Target signals and strategy |
|---|---|
| WakaTime/editor ecosystem | compatible local endpoint or documented direct endpoint, project/language/category, sanitized heartbeats; preserve Hackatime coexistence opt-in |
| Claude Code | lifecycle and tool hooks, actor/permission, local transient intent features, incremental allowed usage records |
| Codex | supported hooks/app-server events or version-specific incremental local logs; distinguish client/host variants |
| Cursor | official hooks, workspace/conversation mapping, generation and tool links |
| Gemini CLI | supported lifecycle/tool hooks |
| OpenCode | plugin events; session/tool/turn graph |
| Copilot / Cline / Roo / Zed / Aider / Windsurf | adapter capability manifest, supported official events; do not promise complete coverage without tests |
| ChatGPT / Claude Web / Gemini Web | site-scoped optional extension, turn lifecycle where allowed, project attribution and composition/evaluation metadata; never general browser history |
| VS Code family / JetBrains / others | existing WakaTime support plus thin optional native adapters for richer activity where justified |
| Terminal / project preview / Git / CI | supported command classification and status, local preview association, approved repo/provider metadata |

Maintain per-version fixtures and capability matrix: supports lifecycle, prompt composition, tool links, human decision, output length, file changes, checks, focus, liveness, preview, attribution; tested platform/version and privacy fields. A model provider can be supported automatically by a compatible harness; unsupported harnesses use basic tracking plus limited attribution. Never intercept TLS or require users to send model API credentials through Tandem. Third-party adapters use strict local capability protocol with random token/ACL, size/time limits, no arbitrary privileged code, documented event schema and uninstall. An adapter can still fabricate its own claims, so record provenance.

For WakaTime coexistence: preserve the original account configuration/credentials, independent destination delivery and dedupe state. Forward original editor heartbeats only with consent, never fabricated productive-time heartbeats. Prefer source-side sanitization/local proxy; direct third-party compatible ingress may receive raw paths before stripping, so disclose and test network payloads. Historical imports marked legacy; don't retrospectively treat missing AI telemetry as verified human work.

## 13. Storage, reconciliation and consistency

### 13.1 Existing baseline to preserve

v3 stores versioned current ledgers and pinned measurements; the reconciliation job calculates published and shadow policies and persists atomically. Its event retention is documented as 34 days with frozen older credit carried forward, and measurement expiry 90 days. Keep these semantics unless a deliberate approved migration changes them. Do not expand retention merely because a model wants data. Existing server endpoints and migration names are authoritative; new schema below is conceptual and must be reconciled against actual SQL before implementation.

### 13.2 Proposed additive database design

| Entity | Important fields / invariants |
|---|---|
| `feature_events` | event/ref identity, feature schema, extractor digest, project, payload, missingness, origin, created/expiry; unique source/version identity |
| `objective_graphs` / `objective_edges` | user/project, graph revision, cutoff, source IDs, bounded confidence and basis; deletion cascades |
| `model_releases` | content-addressed manifest, approved/shadow/retired state, artifact refs, calibration/policy/schema hashes, approval record |
| `weighted_credit_spans` | user/policy/revision/project, `[start,end)`, weight ppm, reason, coverage, release ID; range exclusion per user/policy/revision |
| `ledger_releases` | ledger revision, pinned model/feature/graph digest, cutoff, input digest, retention boundary, exact total; atomic current pointer |
| `daily_weighted_totals` | user/project/policy/revision/day, exact ms sum; not sole source for partial-date requests |
| `research_datasets`, `annotations` | separate restricted research storage, provenance/consent/split/deletion lineage |
| `research_jobs`, `cycles`, `experiments`, `candidates` | lease/fencing, status, seed, budgets, artifacts, failures, approvals, rollback history |
| `research_results` | per-cohort metrics, CI, coverage, model card, independent evaluator identity/digest; no fake metrics |

Illustrative constraint (adapt existing migration structure; extension `btree_gist` if needed):

```sql
CHECK (end_ms > start_ms),
CHECK (weight_ppm BETWEEN 0 AND 1000000),
EXCLUDE USING gist (
  user_id WITH =, policy_id WITH =, revision WITH =,
  int8range(start_ms, end_ms, '[)') WITH &&
)
```

No overlapping owned segments even for two projects. Existing fully credited contiguous spans migrate as weight 1e6; maintain original metric/policy and pinned revision, not recalculated historical estimates. Store denominator and rounding version in release manifest. Date-range queries use the prefix integral, not `span_length * rate` rounded independently. If a correction changes project mapping or late event, mark dirty for the complete affected user-global window, include lookback and task context, recompute, create new revision, atomically publish current pointer. A request pinned to old revision returns the old total if still authorized/unexpired. No in-place edits of frozen references.

### 13.3 Ingest and reconciliation pipeline

Device token is scoped to ingest and project mapping, never account read. Server derives user ID from authenticated device. Validate envelope, allowed actor, project ownership, version, timestamp bounds, monotonic epoch, size and event ID. Store received timestamp and canonical payload hash; exact duplicates acknowledged without new credit; conflicting copies isolated. Do not trust arbitrary source label as independent provider authentication. Database transaction persists before acknowledgement, dirty-user mark in same durable transaction. SQLite outbox retains accepted/duplicate/invalid result semantics, retries with backoff and jitter, monotonic sequence per device/boot, bounded offline age; on pressure notify user and degrade with explicit health signal, never silently invent continuity.

Reconciliation job loads approved release + source data at stable cutoff, dedupes and computes both baseline and permitted shadow. Publish atomic revision with content/input digest; repeat job idempotent. Use per-user lease/lock, `SKIP LOCKED`, debouncing and fencing. SSE only invalidates views; clients re-fetch authorized aggregates. Webhook changes emitted via transactional outbox after successful publish. Separate research queue and resource quota from production; disable research if ingest latency or budget degrades. Late events after retention boundary are rejected/limited rather than reinterpreting unavailable history. Model upgrades apply prospectively from an explicit effective boundary; experimental replay uses still-retained authorized data. Never silently combine incompatible metric definitions in one range response.

## 14. Program-facing API, SDK and integration

The API is a tracking interface, never a submission system. Existing v3 routes and authorization contracts must not be broken; the following are intended native contracts, with additive adaptive fields, not an assertion all these exact routes are deployed. Verify against the repository OpenAPI/route definitions and SDK tests before coding. Program developer experience: authorize the user's account, list authorized projects, retrieve one canonical total, optionally pin it. Additional investigation is exceptional.

### 14.1 Public contract

Base `/api/v1`; JSON; all times RFC 3339 UTC; half-open date ranges `[from,to)`; integer ms internally, integer seconds in compatibility responses. Use stable typed errors (`application/problem+json`), request IDs and safe error messages. Scope every read to user/app/project/range. Cursor-based pagination, rate limiting, cache key includes grant/revision, no shared private CDN cache.

| Method and path (verify existing spelling) | Purpose |
|---|---|
| `POST /devices/register` | one-time pairing, device-limited credential |
| `GET /devices`, `DELETE /devices/{id}` | owner device management |
| `POST /events/batch` | authenticated idempotent ingestion |
| `/api/compat/wakatime/v1/...` | compatible heartbeat ingest; sanitized storage |
| `GET /me`, `GET /projects`, `GET /projects/{id}` | scoped identity and project metadata |
| `PATCH /projects/{id}` | owner mapping/name/exclusions |
| `GET /projects/{id}/time?from=&to=` | canonical total for one project |
| `GET /time?from=&to=` | aggregate across authorized projects after global reconciliation |
| `GET /projects/{id}/days` | daily statistics with policy boundaries |
| `GET /projects/{id}/analytics` | owner or explicit analytics scope; human and agent detail |
| `POST /measurements` | program pins a revision/range; idempotent reference, not submission |
| `GET /measurements/{id}` | authorized frozen accounting result |
| `GET /measurements/{id}/evidence` | scoped reason/evidence summary on demand |
| `GET /integrations` | source coverage and connection status |
| `GET /stream` | authorized SSE invalidation |
| `GET /public/{handle}` | minimal public profile respecting settings |
| `POST /webhooks`, `DELETE /webhooks/{id}` | registered app subscription management |
| `POST /export`, `DELETE /account` | owner and recent authentication; privacy operations |
| `GET /openapi.json` | documented API types; no secrets |

Example proposed additive native response (fictional values; don't expose shadow through program routes):

```json
{
  "project_id": "project-uuid",
  "from": "2026-12-01T00:00:00Z",
  "to": "2026-12-06T00:00:00Z",
  "total_seconds": 45720,
  "total_milliseconds": 45720000,
  "metric_definition": "human_directed_development_time_estimate",
  "policy_id": "approved-policy-id",
  "policy_digest": "sha256:example",
  "model_release": "approved-release-id",
  "model_digest": "sha256:example",
  "revision": "revision-id",
  "status": "supported",
  "provisional": false,
  "as_of": "2026-12-06T00:00:00Z"
}
```

`total_seconds` is the familiar number; consumers may use exact milliseconds if supported. This metric name is appropriate only after authorized delegation policy; otherwise use existing strict definition. Do not silently reinterpret older API clients. Document whether exact seconds are rounded down from the total and how aggregations work; ms is the additive unit. A supported estimate is not a guarantee of correctness or approval. Unavailable may be null in native API; compatibility routes need explicit migration documentation, not fake heartbeats. If a date range crosses incompatible policy definitions, return a typed boundary error or explicit negotiated aggregation semantics; do not sum incompatible units without notice.

### 14.2 Program integration and SDK

```typescript
// Illustrative native contract; adapt to the actual v3 SDK exports.
const projects = await tandem.projects.list();
const time = await tandem.projects.time(projects.items[0].id, {
  from: "2026-12-01T00:00:00Z",
  to: "2026-12-06T00:00:00Z"
});
if (time.totalSeconds === null) throw new Error("Tracking unavailable");
if (!acceptedPolicies.has(time.policyId)) throw new Error("Unsupported metric");
const hours = time.totalSeconds / 3600;
// The YSWS owns eligibility, submission and reward decisions.
```

TypeScript SDK first (existing source, publication separately verified), Python/Ruby/Rust SDK wrappers according to program demand. Generate types from OpenAPI and add ergonomic helpers; use bounded retries only on idempotent operations, typed errors, authentication and refresh, pagination, date conversions, webhook verification and examples for Next.js/Express, Flask and Rails. The SDK must not send app secrets to browser code. A new program should be able to adopt in a few calls, not rewrite its review system. Provide an integration developer portal: register app, exact redirect URLs, grants, keys, sandbox data, quickstart, metric/version changelog, revoke and test webhooks. Keep published examples executable in a mock integration test.

Use OAuth authorization code + PKCE S256, state and redirect checks; validate issuer/audience when using OIDC, short-lived tokens, rotation and reuse detection, secure cookies and CSRF. Separate Hack Club identity sign-in from third-party app authorization. Scopes: profile, projects, time, measurements, optional analytics and separately approved evidence. Service account may not fetch arbitrary members without an authorized grant. Device keys cannot read private activity. Keep permissions project/range scoped and revocation immediate. Do not invent access to a Hack Club admin API or Unified Projects DB: obtain actual contract, identity mapping and authorization first.

### 14.3 Measurement pins and evidence

A program may pin a total with expected revision and idempotency key. Response includes measurement ID, project/range, exact total, metric definition, policy/model/release digests, ledger revision, cutoff, integrity digest, expiry. A revision mismatch is a conflict requiring re-fetch. Pins neither reserve time nor approve a reward; they are accounting references. Multiple programs may pin the same project, subject to their own reward policy. Tandem prevents duplicated time in its user ledger, not duplicated external rewards. Recomputed data supersedes old reference via signed webhook; never alters the historical value in place. Privacy deletion/revocation/expiry can remove access; no claim of immutable personal data forever.

Default reviewer UI: one number, status, freshness and policy. Drill-down shows concise reason groups, source coverage and relevant objective summary, not a wall of telemetry. When authorized, provide representative and risk-selected intervals from a frozen revision. Random sample seed chosen server-side after pinning, recorded version/commitment; include coverage and explicitly distinguish random sample from targeted risk samples. Sampling can miss problems and is not proof of unsampled intervals. Additional local evidence remains optional, explicitly scoped, expiring and user-authorized, with access log. A program can request an explanation through its own workflow; normal Tandem tracking requires no response or submission. Correct tracker errors within Tandem, but external reward decisions remain external.

Webhooks: retain `project.time.updated`, `project.mapping.updated`, `measurement.superseded`, `grant.revoked`, ping. Minimal data only, signed HMAC-SHA256 over timestamp and body, unique delivery IDs, retry with bounded backoff, dead letter, manual resend, replay window. Protect outgoing requests from SSRF: HTTPS, resolve and reject private/local/metadata targets, pin connection to checked IP, no redirects, rate/time/size limits. SSE is authorized change notification, not public live presence. Native SDK and compatibility endpoints must negotiate the metric; never disguise a new weighted estimate as conventional Hackatime time.

## 15. Privacy, integrity, security and governance

Tandem is intended for teenagers and privacy-conscious builders. Privacy is a design constraint, not a slider that trades personal data for rewards. Additional telemetry may improve measurement only if its incremental value is demonstrated and its collection is authorized, minimized and reversible. Do not disadvantage users solely because they decline optional content processing; use an honest coverage/fallback status and a reasonable alternative verification path with program agreement.

### 15.1 Data lifecycle

- Local raw prompts, output, code and tool args are never retained by default. Existing tools may already hold them; Tandem must not copy them wholesale. Any newly enabled transient extraction reads only approved context and drops content before logging or writing an event.
- Local mapping and minimized observation queue are private, bounded, removable; credentials stored in OS keychain. Proposed 30-day local default, server raw retention existing 34 days and measurements 90 days, subject to policy/legal confirmation. Research retention separate, consented, strictly bounded; no indefinite research memory of real teenagers' sessions.
- Server retains only needed aggregate history and minimized events; after event expiration freeze eligible credit and disclose that old inputs are unavailable for new inference. Do not secretly extend raw storage for a model upgrade. Event/policy/model digests do not contain raw personal content.
- User-visible privacy manifest: exact fields, destination, purpose, on/off, retention, examples. Export and deletion include linked graph features, research copies according to consent and legal requirements, model-training lineage, cached data, backup deletion schedule and revoked grants. Explain limits of removing an individual contribution from an already trained model; future retraining/retirement policy must be documented rather than promise impossible instant unlearning.
- Public-by-default requirement: negotiate minimal pseudonymous public profile and coarse user-selected statistics; no email, school, location, full name unless chosen, exact timestamps, live presence, private project identifiers or raw traces. Explicit opt-out and safety controls. No default public evidence/agent prompt info or public risk labels. If organizer requires a more invasive default, resolve before rollout rather than silently exposing minors.

### 15.2 Threat model and evidence provenance

| Threat or benign lookalike | Defense | Limit |
|---|---|---|
| Duplicate delivery, clock shifts, offline sync | stable IDs, canonical hashes, monotonic epochs, server receipt, temporal constraints | offline timestamps not independently attested |
| Parallel agents / overlapping devices | global user interval allocation and DB constraints | uncertain ownership abstain/limited |
| Modified client / malicious adapter | server recomputation, scoped auth, integrity diagnostics, independent witnesses | authenticated device can fabricate claims in real time |
| Generated editor events | actor basis, run/resource correlation, unknown when attribution missing | uninstrumented AI can resemble manual work |
| Slow/no-op runs, repeated tools | infer relevant execution, use validated anti-inflation constraints, exclude known queue/wait | genuine slow hardware or repeated experiments must not be punished |
| Scripted activity vs assistive/remote use | multiple evidence sources, no behavior biometric, benign controls | observationally identical cases cannot be separated |
| False Git evidence / shared repository | provider-authenticated receipt, source dependency, collaboration-aware mapping | a push or CI success doesn't prove human contribution |
| Research data contamination | consent registry, split isolation, dataset hashing, sealed evaluation | ongoing monitoring and independent approval needed |
| Overprivileged app/reviewer | least privilege, per-project/range grants, audit log and expiry | authorized misuse still possible; incident process |
| Public scraping | minimal profile, throttling, no detailed timestamps, opt-out | public data can be copied; disclose |
| Model artifact tampering | signed release manifest, verified digest, isolated artifact loader, rollback | signatures verify bytes/origin, not correctness |
| Secret leak via feature values | closed vocab, keyed opaque tokens, limits, redaction, network capture tests | metadata can still be sensitive; minimize |

Separate `device_claim`, `native_observation`, `provider_witness`, `derived_inference` and `conflict`. Common-source correlations do not create new independent witnesses. Use bounded interval constraints, explicit clock uncertainty, partial order and minimal inconsistent evidence sets. A conflict reduces reliability; it is not automatically an accusation. Avoid comparing a person's activity rhythm to a unique behavioral signature. Cryptographic device signatures or periodic commitments can protect received history from later alteration under a documented threat model. They cannot prove the original claim was true. Sign release manifests with established Ed25519 tooling, rotate keys, separate release authority and verification; do not confuse checksum with signature. Do not use private text hashes as a substitute for privacy.

Security controls: TLS, OS credential store, scoped rotating tokens, input validation/size and rate limits, CSRF/origin checks, secure cookies, audit logs with bounded retention, authenticated webhooks, encrypted backups and restore test, least-privilege DB roles, dependency/license checks (`cargo-audit`, `cargo-deny`), secret scanning, reproducible signed installers, SBOM and artifact verification. No broad local filesystem or admin privilege, no arbitrary code execution from telemetry. Research container restrictions and production exclusion must be independently tested. Incident plan: disable affected connector/model, revoke credentials, freeze release, notify as applicable, restore known-good release, preserve necessary logs under privacy policy. Never silently expand permissions or punish participants automatically.

## 16. Capacity, performance and hosting

Bounty reference load: 15,488 monthly active users and 109,759 observed hours/month. At one heartbeat per 30 seconds of work, this is 13,171,080 heartbeats/month, about 5.08 per second averaged over a 30-day month. Average does not represent school/evening peaks, offline replays or concurrent sessions. Minute-level summaries are 6,585,540 records/month. A hypothetical 300-byte raw heartbeat averages ~3.95 GB/month before indexes, overhead, other events and replication. Additional features are not free. At 2 KB of total compressed feature/event data per tracked minute, reference volume is ~13.17 GB/month; actual local batching and storage measured separately. Dense five-second materialization alone would be ~79 million segment records/month; prefer sparse event boundaries and coalesced spans, no persistence of every model input timestep.

Benchmark with actual representative batch size, idle users, 30-day backfill, peak factor 10–30x as a load-test starting point (not observed traffic), retries, concurrent reads, webhook failures, raw retention/compaction, research shadow backlog. Use existing deployment where possible, modular service and PostgreSQL, precomputed aggregates, query profiling, bounded queues. No continuous LLM calls per event. Recompute only affected windows; use incremental graph features and cache by release/input digest. Schedule model training in a separately budgeted worker, disable research before impacting production. Long experiments are optional and can run on dedicated volunteer research compute only with permission and separate budget accounting; hosting evidence must include actual mandatory compute costs.

| Monthly planning allocation | USD |
|---|---:|
| API/worker host and static web | 85 |
| PostgreSQL/storage and redundancy allowance | 105 |
| Off-host backups/object storage | 35 |
| Bandwidth/monitoring | 30 |
| Bounded production inference | 45 |
| Isolated research jobs | 75 |
| Contingency | 75 |
| **Total** | **450** |

This is an allocation, not a current provider quote or measured bill. Hard cap $500; alert at $350, throttle optional research at $400, prevent optional jobs from exceeding approved budget. Reserve production ingest/reconciliation and backups. If real cost exceeds cap, reduce retention/feature volume only through approved privacy/contract changes, coalesce segments, scale efficient compute, and defer expensive models. Do not claim the bounty cost requirement until sustained representative load and actual invoices or reproducible provider pricing support it. Include object storage, transfer, backup, monitoring, model inference/training required for operation; distinguish one-time code signing and development costs. Target p95 online visibility <5–30 s depending batch, API p95 <300 ms for cached common stats, no user-facing blocking from research. Measure and publish actual service latency and recovery objectives (initial backup RPO 24 h/RTO 4 h to validate), queue lag, event rejection, model latency, storage growth and CPU/RSS.

# PART V: EXECUTION, TESTING AND ACCEPTANCE

## 17. Implementation plan: ship the improvement in stages

| Stage | Work | Gate / exit |
|---|---|---|
| 0: Baseline freeze | Record current commit, run all Rust/backend/frontend/SDK tests, inspect migrations and deployment, benchmark v3, reproduce published vs shadow policies | signed baseline report; resolve documentation contradictions; no fake passing status |
| 1: Adoption blockers | real Hack Club OAuth and Unified Projects DB contract, Windows/macOS runtime and signed installer, actual harness/browser tests, source payload audit, simple developer SDK quickstart | real users can install and track passively; verify permission/reversal; pilot can start |
| 2: Weighted ledger | implement exact prefix integration, global owner constraints, additive migrations, release manifests, old pin parity | all old policies unchanged, reference parity and property tests pass |
| 3: Features and objectives | add consented feature extraction and task graph; collect pilot with independent annotation; keep current output authoritative | privacy/network tests, graph link accuracy and coverage measured |
| 4: First learned model | CatBoost + duration model, calibrated joint outputs, strict learned shadow, ablations against baseline | held-out human metrics show meaningful improvement or keep baseline |
| 5: Delegation shadow | relevant execution/ownership model, compare diminishing baseline and alternatives, organizer approval for definition | no public delegated metric until policy approval and empirical calibration |
| 6: Autonomous research | extend current simulator and job queue, candidate generation, sealed validation and registry, shadow/rollback | actual candidate improvement demonstrated with correct provenance, no production effects |
| 7: Controlled release | canary approved model, SDK version negotiation, privacy/fairness/cost validation and rollback | measured acceptance gates; stable program-facing metric and reference pins |
| 8: Adoption | outreach to consenting builders, easy Hackatime coexistence, program integration and official weighted project mapping | organizer confirms 1,000 qualifying weighted projects and all bounty criteria |

Run parallel work streams: platform reliability/SDK and measurement science. Do not hold the working beta hostage to training a Transformer. If v3 baseline is already live, avoid data migration until backup, dual read/parity and rollback are verified. Separate v3 migration from new feature changes. Any gate not met is reported as blocked, not implemented or inconclusive. No estimated completion promise without actual team capacity. No rewrite of proven Rust code solely to rename components.

### 17.1 Engineering acceptance catalog

Each row has an observable pass criterion; all except the arithmetic prototype in Appendix A are specified future work or existing tests to rerun. Preserve old reference cases and add these tests; IDs are new for this spec, not claims that source already includes them.

| ID | Test | Pass condition |
|---|---|---|
| M01 | five-minute session, no timer | accurate tracking starts automatically after setup |
| M02 | known absent with running AI | strict human credit zero for absent segment, runtime preserved |
| M03 | active manual work during AI | human work can qualify; no overlap bonus |
| M04 | agent on A / human on B | B owns time, A retains analytics only for overlap |
| M05 | four parallel agents | wall union <= elapsed, machine-hours separate |
| M06 | equally plausible project conflict | unresolved; never double allocate |
| M07 | quiet debugging without edits | supported by temporal context; measured recall, no mandatory failure |
| M08 | difficult first-attempt success | no automatic rejection for no test failure |
| M09 | failed experiment | can qualify despite no success |
| M10 | visual design/game testing | preview evidence works without check loop |
| M11 | necessary repetitive tests | repetition alone doesn't remove legitimate work |
| M12 | short valid prompt | no word-count-based rejection |
| M13 | same prompt repeated legitimately | remains uncertain or supported based on provenance, not automatic fraud |
| M14 | auto-generated prompt while user active | actor basis remains correct or unknown |
| M15 | uninstrumented AI | no false claim of human authorship; coverage limited |
| M16 | unsupported Wayland focus | tracking works via fallback; no unsupported sensor verdict |
| M17 | remote work while local lock | only independently linked remote activity can override local absence |
| M18 | cloud agent while local asleep | provider runtime retained; no human presence invented |
| M19 | same conversation, distinct tasks | graph can split; annotated edge accuracy evaluated |
| M20 | different conversations same task | graph can join without unrelated merging |
| M21 | same repo unrelated concurrent objectives | graph avoids transitive merging |
| M22 | delegated result evaluated later | pending -> new shadow revision under approved horizon; old pin unchanged |
| M23 | abandoned or unavailable evaluation | no invented ownership; explicit pending/unknown or policy exclusion |
| M24 | successful agent-only test | no automatic human ownership |
| M25 | queue/approval wait | not delegated execution by default; separate supported human waiting if policy |
| M26 | slow equivalent run | quantify incentive/overcredit; policy-approved bound if needed |
| M27 | unsupported semantic feature | optional-off path calibrated, missing field not negative label |
| M28 | prompt contains sensitive text | no raw prompt, extracted names, embeddings or secret in local/server logs or wire |
| M29 | code diff contains secret | no private source content persisted or sent by tracker |
| M30 | malformed feature event | strict validation rejects unbounded strings/enums/arrays |
| M31 | source coverage gap | uncertainty increases, not automatic accusation |
| M32 | duplicate same event | same digest/result after replay |
| M33 | conflicting same ID | conflict detected and isolated without overcredit |
| M34 | shuffled arrival | same ledger at identical cutoff and input set |
| M35 | clock drift/UTC conversion | equivalent valid traces reconcile, uncertainty retained |
| M36 | delayed offline sync | new revision, no time minted from missing period |
| M37 | partial weighted interval | clipped prefix integral exactly additive in ms |
| M38 | midnight / timezone split | no rounding inflation or policy reset |
| M39 | overlapping model outputs | allocator rejects or resolves globally, DB constraint holds |
| M40 | invalid weight/NaN/sum | rejected or approved fallback; no illegal credit |
| M41 | identical frozen release and inputs | exact quantized output/golden digest reproduces |
| M42 | model missing or incompatible | published baseline/fallback with explicit status |
| M43 | model artifact tampered | signature/digest verification fails, release not loaded |
| M44 | late evaluation changes graph | reproducible new revision, no rewrite of pinned value |
| M45 | legacy span migration | old totals/date queries/pins identical |
| M46 | policy definition boundary | API explicitly refuses or negotiates; no silent mix |
| M47 | shadow owner view | clearly labeled experimental; no external app access |
| M48 | scoped OAuth read | only authorized projects and allowed fields returned |
| M49 | revoked grant or expired pin | access denied, caches invalidated |
| M50 | pinned measurement idempotency | same request gives same result; changed revision conflicts |
| M51 | webhook replay / SSRF | duplicate handled, invalid signatures/private targets refused |
| M52 | compatibility ingest | actual plugin single/bulk/offline behavior tested; original Hackatime optional forwarding unchanged |
| M53 | install/uninstall | existing configs preserved, consent visible, no privileged runtime |
| M54 | pause/exclusion | collection stops and no silent reconstruction across gap |
| M55 | public profile | no exact time, private repo, email or evidence leakage |
| M56 | export/delete | all applicable local/server/research lineage operations verified |
| M57 | real Windows x64 | idle, lock, browser, actual harness, installer and recovery tests |
| M58 | real macOS ARM/Intel | same as above, signed/notarized installation |
| M59 | real Linux X11/Wayland | native and fallback sources, actual preview, installer tests |
| M60 | low-spec laptop | measured CPU/RSS, hook latency, disk footprint within accepted limits |
| M61 | reference load | representative peak/backfill/reads plus inference and research quota; cost <=$500 verified |
| M62 | synthetic case leakage | production refuses synthetic source IDs; separate DB roles |
| M63 | oracle independence | candidate never sees hidden reference labels |
| M64 | legitimate edge cases | false-positive regressions block release |
| M65 | reduction | minimized scenario retains validated signature and preconditions |
| M66 | job crash / lease | restart safely, no duplicate candidate/release |
| M67 | invalid/oversized research artifact | rejected before registry, no path escape |
| M68 | candidate attempts policy change | authorization gate refuses it |
| M69 | model update changes hours | explicit approved release and effective boundary required |
| M70 | rollback | restore approved release pointer, pins unchanged |
| M71 | dataset split leakage | builder/project/temporal grouping and near-duplicate audit pass |
| M72 | held-out calibration | reported with uncertainty, no test-set tuning |
| M73 | under/overcredit comparison | paired project labels, policy-matched baselines, signed error and recall |
| M74 | reviewer burden | paired measured reviewer time and accuracy; default one figure |
| M75 | hardware/harness fairness | compare supported cohorts, inconclusive marked limited |
| M76 | pilot withdrawal | data/lineage handled according to consent and documented policy |
| M77 | ordinary use | no mandatory quizzes/check-ins/submission flow |
| M78 | weighted project integration | official organizer-confirmed counts; no internal surrogate |

### 17.2 Validation commands and evidence bundle

Use repository commands and CI rather than inventing green badges: `cargo fmt --check`, `cargo test --workspace` with the documented PostgreSQL test environment, `cargo clippy` where supported, existing `pnpm` dashboard checks and browser tests, SDK contract tests, actual signed release artifacts on supported OSs, `proptest`/fuzz/golden vectors, migration upgrade/rollback and restore. Use `cargo-nextest`/Criterion/k6 or equivalent as justified. No destructive database test against production. Capture exact commit, dependencies, command, environment, exit status and sanitized artifacts. Keep per-platform and inference parity reports, consented dataset manifests, label rubric, calibration plots, benchmark and invoice evidence, release signatures and rollback exercises. A passing synthetic test is only evidence for that tested invariant, not user-level model accuracy.

## 18. Remaining decisions and blockers

| Decision or blocker | Owner / next action |
|---|---|
| Meaning of productive struggle and whether routine necessary work qualifies | obtain organizer-approved rubric, include unsuccessful learning/experimentation |
| Unattended agent allowance | ZRL approval of explicit delegation-inclusive metric; until then strict only published |
| Label availability and consent | obtain authorized historical outcomes and recruit pilot; do not train on private unconsented sessions |
| Real accuracy | independent, policy-matched held-out validation; no guaranteed success |
| Current source scope | branch inspected read-only; full tests not rerun; confirm later changes before implementation |
| Platform gaps | real Windows/macOS and low-spec tests, live harness integrations, code signing |
| Live Hack Club integration | verify identity/provider scopes, weighted-project definition and DB contract |
| Cost | load-test, measure inference/research costs and real invoices; $450 plan not validated |
| Competition | prior comparisons are directional; inspect current versions and replay fairly before claiming superiority |
| Model release authority | appoint approvers and independent validator; prevent candidate service from changing policy |
| Privacy requirements | confirm minimal public-by-default behavior for young users; verify feature opt-in and deletion obligations |
| API migration | maintain old strict responses, explicit metric/version migration; no silent change to program rewards |

Suggested exact organizer questions: (1) Should human-directed unattended execution that is subsequently evaluated receive reward-credit, and if so what is the intended unit and any limits? (2) How should necessary routine work, supervised waiting, research and unsuccessful attempts be treated? (3) Can we obtain deidentified, permissioned reviewer decisions and a rubric for pilot labeling? (4) Which integration and public-profile settings satisfy the bounty, and precisely what counts as a weighted project? (5) What target precision/recall and audit burden would constitute acceptance? Request policy guidance before publishing a new credit definition. Do not present a hypothetical example as Rowan's actual hours.

## 19. Final implementation directive

Keep one product, one authoritative number, one shared accounting implementation, and a controlled research system. The practical sequence is: preserve v3, fix observed platform and release blockers, build weighted ledger and rich permissioned features, train and validate simple models, compare adaptive strict and delegation shadow, improve through bounded experiments, publish only approved and empirically supported releases. The distinction from competitors is a hypothesis to prove through lower project-duration error, better recovery of genuine AI-heavy development, less manual review and a reliable integration experience, not a collection of names or a bigger telemetry dashboard.

Tandem should learn to recognize meaning, not assign an arbitrary value to a prompt, failure or agent minute. Its computation must remain honest about uncertainty and the policy definition. The user should not have to manage any of this. The program receives the number and can inspect the evidence when warranted.

---

# Appendix A: Executable arithmetic reference and results

This small, self-contained Python experiment demonstrates only the weighted interval accounting contract. It accepts preconstructed, already-owned segments and supplied eligibility masses; it does not infer engagement, train a model, verify evidence or implement the production allocator. It is not a test of the repository. Run the block below with Python 3. No external dependencies.

```python
from dataclasses import dataclass
from random import Random

SCALE = 1_000_000

@dataclass(frozen=True)
class Segment:
    start: int
    end: int
    project: str
    human: int
    delegated: int
    absent: bool = False
    # In real engine: owner is assigned before this layer; these are
    # policy-conditioned masses, not proof of engagement.
    def __post_init__(self):
        if self.end <= self.start:
            raise ValueError('invalid span')
        if min(self.human, self.delegated) < 0 or self.human + self.delegated > SCALE:
            raise ValueError('invalid mass')
        if self.absent and self.human:
            raise ValueError('known absence cannot carry human mass')

    def prefix(self, t, delegation_allowed=False):
        length = max(0, min(t, self.end) - self.start)
        weight = self.human + (self.delegated if delegation_allowed else 0)
        return length * weight // SCALE

    def credit(self, lo, hi, delegation_allowed=False):
        if hi < lo:
            raise ValueError('invalid range')
        return self.prefix(hi, delegation_allowed) - self.prefix(lo, delegation_allowed)

def ledger(segments, lo, hi, delegation_allowed=False):
    ordered = sorted(segments, key=lambda x: (x.start, x.end, x.project))
    if any(a.end > b.start for a, b in zip(ordered, ordered[1:])):
        raise ValueError('overlapping globally owned spans')
    out = {}
    for s in ordered:
        out[s.project] = out.get(s.project, 0) + s.credit(lo, hi, delegation_allowed)
    return out

def total(segments, lo, hi, delegation_allowed=False):
    return sum(ledger(segments, lo, hi, delegation_allowed).values())

# Synthetic supplied masses; not outputs from a trained model.
example = [Segment(0, 1000, 'a', 700_000, 0),
           Segment(1000, 2000, 'a', 0, 800_000, True),
           Segment(2000, 3000, 'b', SCALE, 0)]
assert ledger(example, 0, 3000, False) == {'a': 700, 'b': 1000}
assert ledger(example, 0, 3000, True) == {'a': 1500, 'b': 1000}
assert total(example, 1000, 2000, False) == 0
assert total(example, 1000, 2000, True) == 800
assert Segment(0, 3, 'a', 500_000, 0).credit(0, 3) == 1
assert sum(Segment(0, 3, 'a', 500_000, 0).credit(i, i+1) for i in range(3)) == 1
for bad in [lambda: Segment(0, 0, 'a', 0, 0),
            lambda: Segment(0, 1, 'a', -1, 0),
            lambda: Segment(0, 1, 'a', SCALE, 1),
            lambda: Segment(0, 1, 'a', 1, 0, True),
            lambda: ledger([Segment(0, 3, 'a', 1, 0), Segment(2, 4, 'b', 1, 0)], 0, 4)]:
    try:
        bad()
        raise AssertionError('bad input accepted')
    except ValueError:
        pass

rng = Random(20261206)
for case in range(3000):
    spans = []
    t = 0
    for j in range(rng.randint(1, 25)):
        t += rng.randint(0, 20)
        length = rng.randint(1, 10000)
        absent = bool(rng.randrange(4) == 0)
        h = 0 if absent else rng.randint(0, SCALE)
        d = rng.randint(0, SCALE-h)
        spans.append(Segment(t, t+length, str(rng.randrange(4)), h, d, absent))
        t += length
    lo, mid, hi = sorted(rng.randint(-10, t+10) for _ in range(3))
    shuffled = spans[:]
    rng.shuffle(shuffled)
    for policy in (False, True):
        a = total(spans, lo, hi, policy)
        assert 0 <= a <= hi-lo
        assert a == total(spans, lo, mid, policy) + total(spans, mid, hi, policy)
        assert ledger(spans, lo, hi, policy) == ledger(shuffled, lo, hi, policy)
        for project in ledger(spans, lo, hi, policy):
            assert ledger(spans, lo, hi, policy)[project] == (
                ledger(spans, lo, mid, policy)[project] + ledger(spans, mid, hi, policy)[project])
    assert total(spans, lo, hi, False) <= total(spans, lo, hi, True)
print('11 targeted checks passed; 3000 randomized traces passed in both policy modes.')
```

Executed result in this document's authoring environment: `11 targeted checks passed; 3000 randomized traces passed in both policy modes.` The targeted checks comprise six positive assertions and five invalid-input rejection tests. Randomized checks use a fixed seed and verify duration conservation, split-range additivity (also per project), order independence and strict/delegation monotonicity for already-owned synthetic spans. They do not test task ownership arbitration, genuine agent relevance, calibration, real user traces, source authenticity, or the Rust repository. Port to Rust with checked i128 and property tests before production use. This is an arithmetic proof-of-concept, not evidence of model superiority.

# Appendix B: Research and source notes

## Repository sources inspected

Pinned commit: `d2461c07f17f7ba5baf16c879dffdfedd4b0314b`, v3 branch. The branch is a moving target; use pinned links for claims here. Source review was targeted, read-only, not a full repository audit or live deployment check.

- [README](https://github.com/fazin-ahamed/tandem/blob/d2461c07f17f7ba5baf16c879dffdfedd4b0314b/README.md): earlier hosted beta and recorder semantics; distinguish from v3 build.
- [v3 build record](https://github.com/fazin-ahamed/tandem/blob/d2461c07f17f7ba5baf16c879dffdfedd4b0314b/docs/v3-build.md): stages, policies, tests reported by project, known limitations.
- [Productive struggle](https://github.com/fazin-ahamed/tandem/blob/d2461c07f17f7ba5baf16c879dffdfedd4b0314b/docs/productive-struggle.md): check loops as context, not credit.
- [Event payloads](https://github.com/fazin-ahamed/tandem/blob/d2461c07f17f7ba5baf16c879dffdfedd4b0314b/crates/events/src/payload.rs): strict typed events.
- [Engine entry point](https://github.com/fazin-ahamed/tandem/blob/d2461c07f17f7ba5baf16c879dffdfedd4b0314b/crates/engine/src/lib.rs), [policy](https://github.com/fazin-ahamed/tandem/blob/d2461c07f17f7ba5baf16c879dffdfedd4b0314b/crates/engine/src/policy.rs), [credit](https://github.com/fazin-ahamed/tandem/blob/d2461c07f17f7ba5baf16c879dffdfedd4b0314b/crates/engine/src/credit.rs), [reconstruction](https://github.com/fazin-ahamed/tandem/blob/d2461c07f17f7ba5baf16c879dffdfedd4b0314b/crates/engine/src/reconstruct.rs), [loops](https://github.com/fazin-ahamed/tandem/blob/d2461c07f17f7ba5baf16c879dffdfedd4b0314b/crates/engine/src/loops.rs): measurement baseline and implementation weaknesses.
- [Recorder observation](https://github.com/fazin-ahamed/tandem/blob/d2461c07f17f7ba5baf16c879dffdfedd4b0314b/crates/daemon/src/observe.rs), [attribution](https://github.com/fazin-ahamed/tandem/blob/d2461c07f17f7ba5baf16c879dffdfedd4b0314b/crates/daemon/src/attribution.rs): current hook, prompt/repetition and preview/research behavior.
- [Reconciliation](https://github.com/fazin-ahamed/tandem/blob/d2461c07f17f7ba5baf16c879dffdfedd4b0314b/crates/server/src/reconcile.rs): current published and shadow revision flow.
- [Research library](https://github.com/fazin-ahamed/tandem/blob/d2461c07f17f7ba5baf16c879dffdfedd4b0314b/crates/research/src/lib.rs), [research runner](https://github.com/fazin-ahamed/tandem/blob/d2461c07f17f7ba5baf16c879dffdfedd4b0314b/crates/research-jobs/src/runner.rs): seeded simulation, fixed candidates, sandbox and result handling.

## Prior project materials

Inspected earlier local specifications `Tandem_PRD_TRD.md`, `Tandem_Autonomous_Integrity_Addendum.md` and the prior supplied autonomous-integrity directive (`Pasted text.txt`). These inform the product, ledger, SDK, security, research isolation and acceptance requirements. Their earlier Go/React proposal, fixed delegation policies and submission-oriented terminology are superseded where inconsistent with this document. The bounty text supplied by the user is the source for requirements, reference scale and 1,000 weighted-project threshold; actual organizer interpretation is still unresolved.

## Relevant methods and external references

- [R1] [OCEL 2.0 standard](https://www.ocel-standard.org/) and [specification overview](https://www.ocel-standard.org/specification/overview/): object-centric event relationships; inspiration for the graph, not a claim it establishes human effort.
- [R2] [Hidden Semi-Markov Models: Theory, Algorithms and Applications](https://www.sciencedirect.com/science/book/9780128027677): explicit state duration modelling; proposed adaptation to development engagement, not a validated Tandem model.
- [R3] Verma, Barrejon, Nalisnick, [Learning to Defer to Multiple Experts: Consistent Surrogate Losses, Confidence Calibration, and Conformal Ensembles](https://proceedings.mlr.press/v206/verma23a.html), AISTATS 2023: calibration and deferral in settings with multiple experts; informs uncertainty/label disagreement design.
- [R4] [High Probability Risk Control Under Covariate Shift](https://proceedings.mlr.press/v266/almeida25a.html): relevant risk control methods; assumptions must be checked for Tandem.

Competitor repositories previously discussed: [Hackatime](https://github.com/hackclub/hackatime), [Kairos](https://github.com/hackclub/kairos), [Steer](https://github.com/some-du6e/steer) and [HackAI](https://github.com/crabby605/hackai) as linked in v3's own productive-struggle notes. Prior conversation also referenced another Steer owner/path; verify current canonical repository and commit before benchmarking. The v3 documentation describes Kairos as detailed focus/reading timing, Steer as gap/interaction estimation and HackAI as error-related struggle episodes. Those are directional project notes, not independent exhaustive current competitor audits. The specific differentiator proposed here is dynamic task-level inference with policy-conditioned adaptive credit and continuous independently evaluated learning. No global novelty, superiority or bounty-win claim until controlled comparisons establish it.
