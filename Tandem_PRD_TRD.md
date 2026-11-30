# Tandem
## Complete product requirements, technical requirements and productive-time policy

**Version:** 3.1, 30 November 2026. Adds the proposed delegated-execution model (section 9.7).  
**Status:** Implementation specification; policy and empirical accuracy not yet validated  
**Primary objective:** Hack Club's $10,000 AI time-tracking bounty  
**License:** GNU AGPLv3 (Tandem-owned client, server, engine, extensions and SDKs; preserve third-party license obligations)  
**Product identity:** Tandem is the only name. Subsystems are described by their function.  
**Supersedes:** The earlier Tangle PRD/TRD v2.0 and subsequent conceptual proposals. This file stands alone. Do not merge incompatible old submission, review or time-accounting requirements into it.

---

## 0. Executive decision — what to actually build

Tandem is a passive, privacy-first, AI-native time-tracking infrastructure service. Install it once, work normally, and see a single computed productive-time total per project. External programs retrieve that same total using an authorized API or SDK. They retain their own submission, eligibility, shipping and reward processes. Tandem supplies independently inspectable tracking evidence when authorized; it does not run a YSWS platform.

**Proposed canonical metric (3.1), pending ZRL's approval:** *the time spent meaningfully developing a project through direct human effort and qualifying human-directed AI execution, subject to evidence-based accounting and diminishing autonomous credit* (`delegated-v2`, section 9.7). Tandem should discourage meaningless delegation, not delegation itself. Because the bounty describes productive struggle as time teenagers spend, Tandem does not redefine agent runtime as literal human effort without that approval. Until then, `strict-v1` is published and `delegated-v2` runs in shadow. The tracking infrastructure is the same either way.

**The central design is a conserved time ledger with independently observed human and agent activity, task-local reconciliation, and a versioned, empirically calibrated crediting policy.** It preserves every observable autonomous agent run without automatically treating runtime as human labor. It counts actual supported human work at full value, including while an agent runs; recovers supported reading, thinking, research and manual testing; and can recognize a strictly bounded task-management allowance for otherwise uncredited delegated work if Hack Club explicitly accepts that definition. It never grants extra time for code volume, token consumption, number of agents, test failures, or a subjective difficulty score.

The one headline number is `total_seconds`. It is always attached to an immutable policy identifier, metric definition, revision and date window. In ordinary use, the UI and SDK choose the canonical deployed policy automatically. Detailed evidence is available behind an inspect action, not presented as several competing hour totals. Private personal analytics may show human/agent overlap and delegation statistics without implying that they are additive or reward-eligible.

### 0.1 The critical distinction

The bounty asks for a clock hour of actual productive struggle, not an hour of compute. A builder's planning and evaluation of a delegated task can be effortful; the middle of an unattended run is not evidence of human exertion. There is no mathematical trick that changes that fact. We can acknowledge workflow value without misrepresenting it as human time.

- **Strict canonical policy, default until approval:** count supported human productive activity and defensible inferred engagement. Record all observed unattended runtime but award no credit for known absence. Necessary supervised waiting is eligible only if engagement evidence supports it or the organizer explicitly permits a bounded waiting allowance.
- **Proposed for organizer approval (3.1):** `delegated-v2` credits delegated execution that a person meaningfully directed and later evaluated, with diminishing rates inside a rolling 24 hours and at most three times the human time put into the task. It is an accounting convention, not observed human effort. Never publish it as bounty-facing `total_seconds` without agreement on the semantics. It replaces the earlier small allowance (`delegated-v1`) and the 50% model as the delegation proposal.
- No public selector for a more generous policy. Experimental policies run in shadow mode; programs cannot cherry-pick a user's highest result. A policy change requires published rationale, comparative tests, an effective date and migration behavior. A program may impose its own reward rules after fetching Tandem hours.

Version 3.0 replaced an earlier formula (50% of unattended AI runtime, capped at 50% of human time) with a narrower allowance. 3.1 finds that approach too conservative: it penalises the AI-native development ZRL wants to encourage, where a builder designs the architecture, delegates implementation, tests the result and directs the next round. Absence of interaction during a run does not mean absence of meaningful project work. Unattended is not the same as abandoned:

| Situation | Proposed credit (`delegated-v2`) |
|---|---|
| AI runs while you monitor its progress | Full supported engagement time |
| AI runs while you research the implementation | Full supported engagement time |
| You delegate a substantial task and return to test it | Eligible for delegated execution credit |
| You delegate a task and never evaluate it | No delegated credit |
| AI runs unnecessary repetitive operations | No additional credit for those operations |
| You leave an agent running overnight | Bounded credit if meaningfully directed and subsequently evaluated |
| Several agents work at once | Elapsed time once, not combined agent hours |

### 0.2 Decisions at a glance

| Decision | Requirement |
|---|---|
| Installation | One-time consent/configuration; no timers, check-ins, manual task labels or routine interactions |
| Tracking coverage | Reuse WakaTime ecosystem; native user-space observer and harness/browser adapters enrich it |
| Agent coverage | Record runtime, lifecycle, operations, reported models, parallelism, delegation and unknown states |
| Privacy | No screen capture, raw keys, clipboard, global browser history or cloud prompt/code ingestion by default |
| Credit | One canonical scalar; no opaque productivity/difficulty multiplier; no duplicate seconds. Delegated execution only under an approved policy (proposed: `delegated-v2`) |
| Audit | One total, compact evidence status and on-demand read-only evidence via scoped API; no submission queue |
| Compatibility | Windows/macOS/Linux, low-spec machines, offline operation, supported remote environments |
| Infrastructure | Rust throughout the critical path (Axum API, shared engine crate, collector), PostgreSQL, SQLite local, SSE, SvelteKit static dashboard in the current Tandem design. Python only for optional offline research |
| Integration | REST/OpenAPI, OAuth authorization code + PKCE, SDKs, webhooks, compatibility routes |
| Bounty proof | Real reviewer-calibrated accuracy, actual hosting cost, organizer-recognized 1,000 weighted projects |

### 0.3 How to read this document

MUST/P0 = launch/bounty requirement; SHOULD/P1 = enhancement after core; MAY/P2 = optional. All parameter defaults and numerical quality goals are experimental targets unless explicitly reported as a run result. Source references [S1–S20] appear at the end. The bounty numbers are from the announcement supplied by the user, not an independent claim about current totals. This document does not assert that a working Tandem implementation exists or has been inspected.

---

# PART I — PRODUCT REQUIREMENTS

## 1. Problem, objectives and acceptance

The organizer's announcement reports 123,400 submitted Stardance hours and 27,600 approved after review (22.37%). This is not a fraud rate: insufficient challenge and undeclared AI explain substantial reductions. A better heartbeat timer alone will not solve that gap. The bounty is awarded to the first qualifying system tracking 1,000 weighted projects in the Unified Projects DB, not the most novel research proposal.

### 1.1 What productive struggle means

Proposed operational definition for organizer review: *elapsed time spent by a builder meaningfully engaging with a project to resolve uncertainty, learn, design, implement, evaluate, test or overcome a challenge, with or without AI*. Difficulty is relative to the builder. Fast success is valid; failures and typing are neither necessary nor sufficient. A shipped outcome can corroborate development but cannot retrospectively prove that an earlier hour was worked.

Separate four questions internally:

1. Was a person actually engaged (including bounded inferred engagement)?
2. Which project did that engagement concern?
3. Was it part of a meaningful development activity under the program's policy?
4. If an agent was working alone, does the agreed policy allow any of that elapsed interval as delegated workflow credit?

Question 3 is only partly observable. A beginner and an expert may produce identical event traces while experiencing very different challenge. Tandem must not pretend that high confidence about question 1 resolves question 3. Software can supply a useful, testable estimator, not direct access to mental effort. An optional small statistical model may eventually estimate reviewer agreement, not intelligence or personal worth.

### 1.2 Users and jobs to be done

| User | Needs | Success experience |
|---|---|---|
| Teen builder | Passive tracking without giving up Hackatime or exposing personal content | Starts work for five minutes; it appears automatically; same installation works all week |
| AI-first builder | Time spent prompting, evaluating, researching and coding while tools run | Their work is not arbitrarily discounted because an agent is running |
| Manual builder | Fair ordinary coding tracking | No requirement to use AI or manufacture failures |
| Low-spec / assistive-tech user | Low overhead; inclusive defaults | No GPU or behavioral biometrics; unsupported sensors are clear and not fraud labels |
| YSWS developer | One authorized number, stable identity, date filters, simple integration | Connect account, select project, fetch hours; program handles submission and rewards |
| Reviewer / Fraud Squad | Quickly understand questionable totals | Normal case: one number and a brief status; exceptional case: scoped reasons and evidence |
| Operator | Cheap reliable self-hosted service | Measured capacity, backups, versioned updates and abuse controls |
| Integration contributor | Documented adapter protocol | Adds a harness without changing accounting semantics or collecting private content |

### 1.3 Success metrics (targets)

- Activation: >=90% of consenting pilot users successfully install and record first project within five minutes, measured with failures included.
- First-event visibility: p95 <=30 s online after receipt, no manually started timer; five-minute sessions are not rounded away.
- Quality: >=95% precision of automatically credited minutes relative to adjudicated reference policy; >=85% recall of valid minutes; false credit in confirmed unattended time <=1% under strict policy. Policy-weighted delegation evaluated separately, never mislabeled human precision.
- Reviewer effort: at least 3x reduction in median seconds per accepted hour versus a paired conventional review, without higher error or excessive referral. Measure p90, review coverage, false approvals and exclusions too.
- Reliability: no over-credit from overlapping agents, devices or project aliases in all accounting property tests; offline sync and recovery validated on all three OSs.
- Usability: retained voluntary users outside incentives, 7/30-day retention, weekly dashboard usage, successful project mapping; do not optimize for maximizing hours or streak anxiety.
- Cost: recurring hosting <=$500/month at 15,488 MAU and 109,759 tracked hours/month, including backups, monitoring, transfer and realistic storage.
- Adoption: 1,000 organizer-confirmed weighted projects. Installs, tracked folders and internally linked projects are not equivalent to official qualifying weighted projects.

## 2. Bounty traceability matrix

| # | Bounty requirement | Tandem requirement | Evidence needed before claiming pass |
|---|---|---|---|
| 1 | AGPLv3 open source | Complete corresponding source, reproducible build instructions, license notice, hosted source link | License/dependency review, public source and release |
| 2 | Accurate productive struggle | Human/agent timeline, task evidence, policy and calibrated decision model | Held-out reviewer benchmark; organizer agreement on time semantics |
| 3 | Motivating in itself | Personal activity/agent workflow insights, project history, optional weekly goals, export | Voluntary-use feedback and retention outside rewards |
| 4 | Passive | Autostart, existing plugins, hooks, browser permissions once, offline queue | No routine prompts, small sessions, project-switch, sleep tests |
| 5 | Central server and public-by-default profiles | Accounts, minimal pseudonymous profile, projects, Git links, live dashboard | End-to-end tests; organizer/privacy confirmation of public defaults |
| 6 | Privacy friendly | Source-side sanitization, explicit permissions, selective disclosure, deletion | Packet capture, security/privacy review, user comprehension |
| 7 | All models/harnesses or extensible popular coverage | Adapters independent of model vendor; generic fallback with unknown attribution | Version-pinned support matrix, real tool fixtures and third-party SDK example |
| 8 | Windows, Mac, Linux; low spec | Native daemon, user-mode permissions, low resource target | Clean installs on old Windows hardware, macOS Intel/ARM, Linux X11/Wayland |
| 9 | Trustworthy hours | Time conservation, bounded inference, provenance, independent corroboration, calibration | Accuracy/abuse benchmarks and transparent limitations |
| 10 | External audibility | Scoped evidence access, versioned metric snapshots, exportable reason records | External program can reproduce decision without a Tandem submission workflow |
| 11 | <=$500/month | Batched metadata, partitioned storage, no server LLM/video | Load replay, actual invoices or priced deployment config |
| Win | First qualifying 1,000 weighted projects | Program SDK, migration and organizer-approved project mapping | Confirmation of counting rules and official project IDs |

## 3. Competitive research and where to outperform

Reviewed public project documentation, not private code or exhaustive performance tests. Recheck exact commits before implementation; competitor features evolve. Avoid unsupported claims that other tools lack features.

| Project | Documented strengths | What to incorporate / improve |
|---|---|---|
| Hackatime [S1–S3] | Existing editor plugins, heartbeats, configurable endpoint, project/hour OAuth reads | Compatibility, familiar onboarding, historical continuity; add agent-aware attribution and evidence |
| Kairos [S4] | Focus tracking across AI and normal tools; limited telemetry, local prompt/code privacy; compatible read API, self-hosted Postgres, simulation tooling | Match focus, reading, prompting, testing and agent runtime coverage; compatible API is parity, not a unique advantage |
| Steer [S5] | Bounded post-agent gaps, repetitive instruction filtering, optional check-ins for calibration, reviewer links and YSWS integration | Match bounded inference, intervention and prompt features; keep normal operation passive; API-native audit instead of mandatory review-page generation |
| Tally [S6] | Decision-based accounting, substance caps, proposed judge and trust anchors | Learn from decision/evidence concepts but avoid assuming a decision proves all preceding time or making a model call essential |
| Hackatime-SP [S7] | Public project describes passive AI-native engineering telemetry | Evaluate reproducible rule coverage and provenance; exact accuracy and current algorithm not confirmed |
| Existing visual recorders / activity tools | Timelapse and project/activity reconstruction have prior art | Optional event-based context, not screen surveillance or novelty claim |

**HackAI:** the exact bounty tracker referred to by the user could not be reliably identified in public search. Do not conflate it with Hack Club's AI API or claim parity. Obtain its repository/link and run the same comparison before launch. Earlier discussion mentioned exact Kairos reading/typing rates and Steer decay constants; do not hardcode or advertise those as current facts without pinning and inspecting the respective source revisions.

### 3.1 What the competitive advantage actually is

| Tracker | Primary objective |
|---|---|
| Hackatime | Measure coding activity |
| Kairos | Estimate human focus |
| Steer | Estimate human involvement in AI workflows |
| **Tandem** | Measure creditable human-directed development, including qualifying delegated execution |

That is the intended difference, more than collecting more telemetry. It holds only if ZRL accepts delegated execution as creditable and calibration shows the rules work. Re-read each competitor's current code before repeating this table publicly.

The strongest testable differentiator is **recovering legitimate work across tool boundaries while conserving elapsed time and producing one program-ready total**. For example, link a human's interaction with a game preview, a failed local run, a subsequent agent intervention and evaluation of the revised game. Preserve the autonomous interval too. Credit only the supported human intervals and any expressly permitted allowance. No one source needs to explain all of the activity.

This architecture is not claimed to be globally unprecedented. Agent lifecycle tracking, focus sensing, temporal inference, event correlation, audit sampling and compatible APIs all have prior art. The product must win by measured accuracy, adoption, ease of integration and privacy rather than a named invention.

## 4. Scope, priorities and UX

### 4.1 P0 feature catalog

| ID | Feature | Acceptance criterion |
|---|---|---|
| P01 | Login / identity | Hack Club identity if approved OAuth/OIDC integration available; independent stable user UUID; no email exposed in public views |
| P02 | Native tracking | Signed/verifiable per-user installation, autostart, tray/status and CLI doctor; no admin requirement for core |
| P03 | WakaTime | Standard and bulk heartbeat contract tested against representative plugins, coexistence and restore config |
| P04 | Projects | Stable IDs, local root mapping, Git remote link, aliases, archive, rename, monorepo overrides, user correction |
| P05 | AI adapters | Claude Code, Codex and Cursor first; Gemini CLI/OpenCode next; capability/version detection, runtime, operations, human turns |
| P06 | Human observations | Project focus, idle/lock/suspend, editor input categories, terminal/preview where supported, no content logging |
| P07 | Canonical engine | Per-user conserved intervals, direct/inferred engagement, task context, deterministic result and reason code |
| P08 | Live dashboard | One productive-time headline, project list, date filters, daily trends; p95 latency target |
| P09 | Personal analytics | Language/editor/OS, agent usage and parallelism, project trends, source health; secondary optional view |
| P10 | Git integration | User-authorized links, public or permissioned metadata, webhook verification; no repository-wide read requirement by default |
| P11 | API / OAuth / SDK | Read scoped hours and project data, snapshots, integration examples, webhook delivery, documented errors |
| P12 | Audit | Compact status, optional authorized reason breakdown and sampled evidence; no Tandem submission/approval pages |
| P13 | Privacy | Clear permissions, local exclusions, pause, access log, revoke, export/delete, data retention controls |
| P14 | Offline/reliability | Retry, monotonic sequencing, backfill, recomputation, no tracking loss on ordinary disconnect |
| P15 | Operations | Backups, rate limits, observability, security response, measured load budget |
| P16 | Open source and program adoption | AGPL source, installer checks, contributor docs, program SDK pilot and authorized project links |

P1: Firefox/Chromium AI site adapters, remote dev/SSH bridges beyond initial support, additional AI harnesses, non-editor project surfaces (Godot, Blender, KiCad through explicit adapters), private project development history and optional comprehension exercises. Promote needed browser coverage into P0 if pilot shows substantial uncovered usage. P2: mobile/tablet project adapters, richer local replay, opt-in visual project artifacts only if privacy and value justify them. No continuous screenshots or desktop video in the initial product.

### 4.2 Non-goals

No program submission, reviewer assignment, reward approval, shipping queue, point economy or auto-written devlogs. No timer buttons required for routine tracking. No global surveillance, remote keylogging, facial monitoring, keystroke timing biometrics, hidden prompt upload, device fingerprinting, kernel driver or persistent local LLM. No score that rewards longer prompts, harder-looking code, more failures or bigger changes. No blanket claim that unknown attribution equals human or fraud. No public productivity leaderboard for minors by default. No monetization requirement or fictional Pro plan.

### 4.3 Main screen and information hierarchy

- Sidebar: Overview, Projects, Activity, Integrations, Settings, Developer apps. One product name; avoid a proliferation of branded feature labels. Use neutral graphite/cream or near-black, restrained accent, real typography, compact tables and chart accessibility; no decorative glows or unnecessary glass. Responsive web UI; keyboard navigation, AA contrast target, reduced motion.
- Overview: primary total (hours/minutes), date range, active project and sync status, time trend, top projects, language/editor/OS breakdown. One canonical number, including explicit label if policy is experimental. Real-time provisional marker only where necessary.
- Project page: total, date filter, repository, last activity, optional coverage/status; simple time history. Secondary tab can show AI runtime, human activity and evidence categories as diagnostics, with overlap warning.
- Personal workflow analytics: autonomous runtime, human/agent overlap, observed testing/evaluation patterns and tool use. No implied time savings without a counterfactual. Let users hide insights, choose optional weekly goals, pause streaks or disable them; do not pressure long work sessions.
- External program view: project name + one total + evidence status + freshness + inspect link. Detail hidden by default. No reviewer must interpret ten separate time figures.
- Settings: source health, permissions, exact exported fields preview, project mapping, exclusions, local journal retention, account/device access, developer OAuth apps and data deletion.

### 4.4 User flows

**First install:** authenticate, choose coexistence or Tandem-only, show what each sensor observes and permission boundaries, detect existing supported editors/harnesses, configure selected integrations with backup, test one heartbeat, show live status. Optional browser permissions only for approved origins. If installation cannot configure a tool, show a specific remedy; no claim of full coverage.

**Daily:** start editor or agent normally, switch projects, suspend laptop, return offline, sync. No question prompts. Tracker can record an agent-only run and show a task's allowance as pending if that policy is enabled, but never needs user confirmation to count normal activity. Corrections to project association are optional exception handling, not routine tagging.

**Program connect:** program redirects to Tandem authorization; user grants selected project/time scopes, returns to program. Program lists projects and requests canonical total for required dates. Program may pin a measurement revision; its own form attaches the reference. No user must create a Tandem submission.

**Dispute:** program with authorization sees concise reason summary and requests allowed evidence. Optional additional disclosure uses a separately scoped consent step; absent evidence is marked unavailable. Program decides eligibility/appeals itself. User can dispute a Tandem mapping or calculation and receive a new revision; Tandem doesn't adjudicate rewards.

---

# PART II — TIME MEASUREMENT AND CREDIT POLICY

## 5. Critique of prior proposals (and corrections)

| Earlier idea | Failure mode | Revised rule |
|---|---|---|
| Exclude all agent-running time | Loses coding, research, evaluation, supervision occurring concurrently | Human and agent timelines are independent; no AI penalty for supported human work |
| Count all agent runtime | Overnight jobs and parallel agents inflate hours | Preserve runtime analytically; no automatic human credit for absence |
| Fixed 50% of AI runtime capped by 50% of human work | Rewards slow models below cap, unrelated human time, abandonment, artificial task splitting | Task-local capped allowance, independent human support, finite expiry, no overlap, shadow evaluation and policy approval |
| Treat focus as effort | An open tab can be unattended | Focus is a prerequisite/context not proof of engagement; bounded reading and corroboration |
| Treat difficulty as complexity/novelty | Disadvantages beginners, UI, hardware, efficient experts | Recognize modes of problem-solving, retain uncertainty, calibrate relative challenge with human labels |
| Use successful tests/commits as backward anchors | One success launders idle time; biased toward tested code | Evidence links do not create past seconds; explicit boundaries and caps; support failed attempts and visual/manual work |
| Reward prompt length or specificity | Verbosity and generated prompts inflate value; short decisions penalized | Features only support event interpretation, never earn standalone seconds |
| Strict instrumentation-only approval | Punishes privacy-conscious users and unsupported tools; encourages concealment | Coverage-aware fallback, explicit limitations and equivalent evidence routes; full AI disclosure never reduces credit merely for AI use |
| Show all ledgers to reviewer | Raises review cost, cognitive load | Single number with concise diagnostic status; detail on request |
| Build review/submission system | Duplicates YSWS infrastructure, increases scope | Read APIs and measurement references; external programs own lifecycle |
| Hash-chained logs prove effort | Client owner can fabricate in real time | Hashes establish continuity/commitment only; independent evidence and calibration |
| Continuous recording or local LLM | Privacy, resource, cost and installation problems | Content-minimized event sensors, optional transient local text features, deterministic engine |
| Optimize for maximal precision only | Zero-credit classifier looks accurate but useless | Joint precision, recall, calibration, reviewer cost and subgroup coverage targets |

## 6. Formal accounting model

### 6.1 Definitions

Use UTC integer milliseconds internally, half-open intervals `[start,end)`. Monotonic time within a boot epoch is preferred for elapsed duration; UTC maps time for cross-device correlation. Durations must be nonnegative, and recorded sleep is a hard boundary. Integer milliseconds prevent floating point drift; API seconds = floor(sum of credit milliseconds / 1000), once per query, never per event. Daily aggregates are not rounded before summing. Times are independent of local timezone except display/date conversion.

For a user and project over a window:

- `P`: union of observed project-associated intervals, including verified agent runtime. Unknown gaps do not become project time merely because two commits surround them.
- `A`: union of observed executing-agent intervals for this project. Sum of individual agent runtimes is an optional separate metric and can exceed wall time.
- `H_direct`: non-overlapping intervals supported by direct human observations.
- `H_inferred`: bounded intervals with corroborated human engagement (e.g. reading); labeled as inferred and disjoint from direct.
- `W`: attended but weakly evidenced necessary task waiting; not automatically human struggle.
- `X`: known absence/unrelated work/conflicting or missing coverage, with distinct reason classes; unknown is not confirmed absence.
- `H`: qualifying human intervals from `H_direct ∪ H_inferred` after relevance and policy checks.
- `D`: optional policy allowance attributed to actual otherwise uncredited delegated execution/waiting intervals. It never overlaps any credited human interval for the user across all projects/devices. Not measured human time.
- `T`: canonical credit under an explicitly published policy, `measure(H) + measure(D)`; strict policy uses empty `D`.

The agent lane remains intact even when human time overlaps. The project metric must not be a sum of all processes or all devices. A project worked by multiple people has a separate ledger per person. Team aggregates are clearly labeled person-time, not elapsed project wall time.

### 6.2 Hard invariants

1. Per user, total allocated credit across all projects in a wall-clock interval <= interval duration. At most one project owns each credited millisecond; an unresolved conflict gets no automatic ownership.
2. Credit is a subset of observed project-associated elapsed intervals, not output volume or an invented bonus bucket.
3. An AI event alone cannot assert human presence. A tool call, commit or automated test does not become a human anchor because its author string says user.
4. Known away/lock/suspend cuts human intervals for that device; a concurrent verified human action on another device may still count. Explicitly approved unattended allowance is not human time, may apply only to observed remote/continuing agent execution, never invent runtime across gaps.
5. No heartbeats or input on Project B may justify credit for A without a separately established causal association; no identical seconds credited to B and to A's delegation.
6. No blanket gap filling; last event followed by silence does not automatically accrue indefinitely. Bounds and source expiry are policy parameters.
7. Same canonical event set + mapping version + policy + computation cutoff => same allocated timeline and hash, regardless of ingestion order, duplicates or query window.
8. Late data may increase or decrease current results by publishing a new revision. Frozen measurement references remain identifiable, subject to deletion/revocation; never silently rewrite a pinned value.
9. Unknown coverage is explicit. The system distinguishes zero measured seconds from lack of records; API returns status, not misleading certainty.
10. User corrections cannot directly mint credit. Aliases remap actual intervals; manual explanations do not create observed events.

## 7. Passive engagement reconstruction

### 7.1 Sources and precedence

Normalize events into three lanes: human, agent, artifact. Each carries actor attribution `human|agent|unknown`, origin `native_hook|editor|os|browser|git|ci|legacy`, source version, project confidence and coverage. A heartbeat isn't necessarily human-authored. The server must know whether an adapter observed actor identity or merely inferred it. Prefer source-specific lifecycle and direct human interaction over generic file writes. Independent witnesses increase integrity, not human presence.

| State | Positive evidence | Limit / boundary |
|---|---|---|
| Direct | Human-originated edit, prompt composition activity, user-initiated terminal action, preview interaction, active scoped design tool | Focus/project continuity and finite event hold; never count agent writes as direct |
| Evaluation | Human navigation of relevant output/diff, user-initiated test or preview, inspected result and subsequent action | Scope and actor required; automatic output alone insufficient |
| Research | Authorized docs/AI research tab attached to project plus relevant interaction | No global browser history; unrelated/unmapped pages not auto-attributed |
| Reflection / reading | Same relevant surface, no absence, positive bounds around gap; length may cap plausible reading | Inferred, finite; no minimum pace or literacy assumption |
| Attended waiting | Active project focus, recent human involvement and agent/build state, but no strong evidence of evaluation | Separate state; candidate allowance only with policy approval |
| Autonomous | Agent executing; no supported human work on project in interval | Keep runtime; absence vs unknown tracked distinctly |
| Away | Explicit lock/suspend, user pause, known unrelated activity, or reliable absence signal | Stop human eligibility; idle alone is weak evidence and can represent thought |
| Unknown | Missing adapter, ambiguous ownership or contradictory evidence | Retain uncertainty, no blanket fraud label |

### 7.2 Initial deterministic engagement parameters (shadow-test defaults)

| Parameter | Initial value | Notes |
|---|---:|---|
| Event aggregation | 5 s | Coalesce input categories; preserve exact hard boundaries |
| Direct activity forward hold | 20 s | Only while same surface/project is valid; explicit interaction span preferred |
| WakaTime-only heartbeat gap | 120 s | Compatibility fallback; same project, human attribution not contradicted; never silently make every AI heartbeat human |
| Two-sided quiet-gap limit | 120 s | Both ends strong project-related observations; no conflicting focus/absence; bridges bounded gap only |
| Output reading window | up to 120 s | e.g. `min(120, 60 * visible_word_count/230 + 10)` as an upper bound, not automatic credit; focus + observed navigation/next action required |
| Prompt composition | measured spans | No backfill by word count alone; fallback gap bounds when only submit event exists |
| Focus validity | 30 s after last observation | Renewed by valid sampler; no global window titles; adapter-specific capability |
| Idle warning | 60 s input silence | Weak evidence only; do not automatically reject reading |
| Agent lifecycle liveness | adapter-specific, default 60 s | Explicit running signals/heartbeat; close at last confirmed execution + bounded tolerance, mark uncertain thereafter |
| Normal task inactivity expiry | 30 min | Does not authorize filling a 30-min gap |
| Max task linkage horizon | 24 h | Experimental; long jobs beyond horizon still recorded, no retrospective allowance without clear linkage and approved limit |

The 230 wpm example is a conservative bound used for an experiment, not an assumption that all teenagers read at that speed. Do not force users to scroll or type to prove they are reading. Evaluate alternate caps, reading styles, accessibility and different languages. If focus or input observation is unavailable (Wayland, macOS permission denied, remote workspace), lower evidence coverage and fall back to supported editor/harness data rather than declaring no work. Generic WakaTime observations produce a conventional estimate, with evidence tier; a bounty-facing strict policy must validate whether that tier alone qualifies.

### 7.3 Reconstruction procedure

1. Validate schema, timestamps, authorization and source capabilities. Resolve dedup IDs and reconstruct boot epochs. Do not consume raw text on server.
2. Map each event to canonical project ID using stable local root, repository provider ID, explicit override, then session/workspace relation. Names alone are insufficient for merges.
3. Build finite candidate spans from source-specific event rules and explicit lifecycles. Cap generic heartbeats; close on lock, suspend, pause, changed project or source expiry. Preserve unknown tails rather than inventing end times.
4. Partition timeline at all span endpoints, human/agent state boundaries, task boundaries and day cutoffs. Implement sweep-line over sorted endpoints, not an all-user global 5-second grid.
5. Resolve human ownership globally across devices. Strong project-specific direct input > credible explicit task surface > bounded corroboration > generic focus. If top candidates of distinct projects tie, mark conflicting; do not split one second into arbitrary fractions. Same project duplicate sources union, never add.
6. Independently union agent execution per project, retaining individual run IDs for diagnostic parallelism. Distinguish active execution from tool waiting for approval, queued jobs and stale sessions. A human might work during any of these states.
7. Construct bounded reading/reflection intervals only with required corroboration; do not bridge across known absence. Same-project meaningful observations may support context, not indefinite lookback.
8. Associate intervals with project tasks and development modes; apply policy predicates below. Mark uncertainty and provenance separately from integrity flags.
9. Allocate optional task allowances only after all user human intervals are fixed. Resolve cross-project delegation collisions without duplication. Produce credited spans and reasons; aggregate by date only afterwards.
10. Materialize canonical revision. Live open intervals can be provisional. Recompute affected intervals/tasks when a delayed event changes evidence.

## 8. Deterministic evidence of meaningful work

### 8.1 Why a scalar struggle score is inadequate

A prompt-length score can be gamed and is not a measure of effort. A file-change score penalizes thinking. A failure count rewards creating bugs. A static complexity score penalizes beginners or people doing design. We instead ask whether the human's evidenced engagement belongs to a plausible development mode. Each mode has alternative evidence paths, neither a checklist the user must perform nor an automatic proof of challenge.

| Mode | Candidate evidence predicate (source-grounded) | Avoid |
|---|---|---|
| Direct implementation | human-originated project edit/navigation sequence or design manipulation with coherent artifact context | minimum lines/commits or mandatory success |
| Design/planning | active project-specific composition/design work and linked constraints, plan edits or design artifact | rewarding word counts or arbitrary long prompt gaps |
| Investigation/debugging | observed problem or unexpected behavior plus human investigation/correction/testing | requiring fail-to-pass; agent-only fixes insufficient |
| Learning/research | project-associated research interaction plus related subsequent application/evaluation, or established project research task | recording general browsing or claiming every docs visit is work |
| Experiment | human-initiated measurement/test or design variation plus evaluation | counting repeated automated tests as human actions |
| Delegation/evaluation | human-directed task plus observed evaluation, meaningful decision, revision or acceptance with context | bare approvals/"continue" alone as evidence of all preceding runtime |
| Manual testing / creative work | human interaction with authorized preview or design surface and relevant iteration | requiring code diffs for visual/hardware work |

Direct work can qualify without an explicit test or Git commit. A complete pattern increases confidence in relevance, not automatically in intellectual difficulty. Missing a mode match can mean under-instrumentation. Preserve lower-confidence tracked work for calibration rather than punishing users. The final policy must specify what counts for ordinary routine implementation and which evidence thresholds are appropriate. In the initial engine, `qualifying` is a deterministic mode/relevance predicate with coverage conditions, not a claim that challenge is objectively established.

### 8.2 Tasks and causal links

A task is an internally inferred connected development activity, not a user-created ticket. It has stable ID, project, root agent session/run IDs if applicable, human direction event, observed related artifacts, start/end, linkage evidence and status. Manual work need not have a task ID to count; synthetic project activity episodes group it for analysis.

Strong links: explicit harness parent/run ID, operation-to-file association, user initiated run tied to workspace, same source session and repository ID. Weak links: temporal proximity or shared language alone; never sufficient for delegation. Human event may supply support to only one allowance task, selected by explicit relation then deterministic ownership; ambiguous association yields no allowance. Different prompts within one agent task do not reset the allowance. Subagents inherit root task. Consecutive retries on same objective remain one task. A new task requires explicit objective/session boundary and independent support, not a new prompt count. Merge task aliases before computation. No unrelated manual hours funding overnight delegated work.

### 8.3 Local text features (optional, parity with interaction-oriented trackers)

If the user explicitly permits local processing, adapter may read the harness's existing prompt/result just long enough to extract bounded features: length bucket; language-independent token/character count; local project-identifier references; repeated/near-duplicate instruction; links to observed error/test ID; constraint/alternative/rationale markers; whether the event appears a plan revision. Use deterministic tokenizer and keyed local similarity fingerprints; do not send raw tokens, excerpts, embeddings, exact identifiers, file content or reconstructible hashes of text. Purge working memory promptly; no logs on parser error. Prompt features aid classification and debugging only; no standalone credits, no word-count floors and no suspicion solely for short/generic/non-English/pasted prompts. A human may use dictation, assistive tools or a generated draft and still make a legitimate decision. If text processing off, use lifecycle and artifact signals with documented coverage.

### 8.4 Future model

Compare rule baseline with a small duration-aware temporal model (HSMM) for engagement or monotonic/regularized tree classifier for reviewer-policy agreement. Train offline on consented labeled examples; version feature schema, model and thresholds. No continuous LLM or remote prompt analysis. Use calibrated selective prediction with an abstain state; hard accounting invariants outside the classifier. Do not multiply minutes by opaque predicted probability; classification controls eligibility under public policy, not a hidden hourly score. An unvalidated model stays shadow-only.

## 9. Delegation: the proposed policy and its alternatives

### 9.1 What we can and cannot claim

Ignoring agent runs makes the product incomplete, and excluding *all time during* an agent run is incorrect. Excluding *confirmed unattended time from human effort*, however, is logically required if the metric is literal human productive struggle. The fix is to recover human reading, planning, investigation and supervision that would otherwise be missed, and to preserve agent runtime as an independent diagnostic. A bounded delegation allowance may be desirable for program economics, but it is a policy change, not a discovery about human presence. Do not choose the policy merely because its totals are closer to Hackatime or more attractive to users.

### 9.2 Candidate policies to compare

| ID | Behavior | Deployment |
|---|---|---|
| strict-v1 | Human productive time only, including bounded inferred evaluation/reflection and concurrent work | Default canonical until organizer-approved alternative; pilot, not claimed validated |
| attended-v1 | Strict + bounded necessary attended waiting with positive recent engagement and subsequent evaluation | Shadow; only if waiting is expressly eligible |
| delegated-v1 | Strict + attended waiting / task-linked non-overlapping autonomous allowance | Shadow comparison arm. Superseded as the delegation proposal by `delegated-v2` |
| **delegated-v2** | Strict + evaluated, human-directed delegated execution with diminishing credit (section 9.7) | **Proposed canonical.** Shadow until the organizer approves it, including what an hour means |
| legacy-baseline | Conventional heartbeat timeout | Private comparison and migration only; never quietly exported as verified productive struggle |
| all-agent-baseline | Union of human and agent elapsed project time | Research comparison, never bounty canonical without a fundamentally different policy |

Only one production policy is advertised as the canonical metric for an applicable date/policy epoch. Historical or shadow totals are not available as alternative reward claims. Avoid selecting parameters on the test set or on the objective of maximizing paid hours.

### 9.3 Narrow, task-local allowance

For a completed linked task `j`, let:

- `h_j`: qualifying human milliseconds uniquely assigned to this task (no reuse across tasks).
- `p_j`: qualifying planning/direction milliseconds, subset of `h_j`.
- `r_j`: qualifying review/evaluation milliseconds, subset of `h_j`, disjoint from `p_j` for allowance calculation. A short legitimate decision can be strong evidence but only observed elapsed time is credited.
- `w_j`: otherwise uncredited, necessary attended waiting intervals linked to the task, with positive context; not any idle time.
- `a_j`: otherwise uncredited observed autonomous execution intervals on the task. Includes confirmed away only under the approved delegated policy; excludes stale/unknown runtime, queue/approval pauses and all conflicting project time.
- `valid_j`: explicit task linkage, observed human direction and subsequent evaluation, attributable execution, no material unresolved integrity contradiction. It does not require tests to pass or a commit to exist.

Shadow candidate allowance budget (all calculations in integer milliseconds):

```
b_j = 0                                      if not valid_j
b_j = min(floor(0.25 * h_j),
          2 * min(p_j, r_j),
          600_000)                           otherwise
w_cap_j = floor(0.50 * measure(w_j))
a_cap_j = floor(0.25 * measure(a_j))
```

The 25% human budget, 25% autonomous rate, 50% attended-wait rate, 2x direction/evaluation bound and 10-minute cap are explicitly **candidate parameters for a controlled trial**; none is currently validated. The example uses integer rationals `1/4`, `1/2` instead of binary float. `w_cap_j` simplifies to half of observed waiting; no independent bonus is created. Allocate `min(b_j, w_cap_j)` to waiting first, and at most `min(b_j - allocated_wait, a_cap_j)` to observed autonomous time. Under strict-v1 both allowances are zero. Under attended-v1 autonomous cap is zero. Under delegated-v1 both are eligible subject to the task evidence and constraints.

These weights are a public policy convention, not a probability of human work. The bound reduces the effect of slow execution but cannot eliminate it below the cap; that trade-off is why the strict baseline and alternatives must be evaluated. A policy seeking complete independence from AI speed could instead give a fixed **task management recognition in the personal UI, not reward time**. If the organizer insists on literal human hours, that is the correct alternative. Do not disguise fixed rewards as minutes.

### 9.4 Allocation and anti-inflation constraints

Compute all human intervals first, including other projects. Exclude every human-occupied second from all delegation opportunities (even when the human activity is observed but not itself credited as productive; conservative prevents crediting delegated work while known doing unrelated things). Exclude paused/excluded/private work from eligibility. Known unattended execution can be an opportunity only under a policy that allows it; never during an unobserved suspended local agent. For multiple tasks overlapping the same opportunity, select the single strongest explicit linkage, with deterministic tie => no automatic allowance. Do not pool project budgets or borrow human support from earlier tasks. If task is still running or no evaluation exists, no allowance yet; store a pending state, recompute after valid evaluation. If task never closes, expire after policy horizon; human time already recorded is unaffected.

Allocate allowance to earliest eligible intervals within each waiting/agent lane (chronological, stable timestamp; clear reason codes). This is an accounting convention, not a claim the credited minute was more valuable than the next. A later human event can remove an earlier provisional opportunity; reconcile and publish revision. The same canonical global timeline is used for all API windows: never calculate the allowance independently per date query. Querying a task across midnight, overlapping program windows or paging does not regenerate the cap. Bound linkage across days and revisions; if mapping changes, recompute affected tasks and user-level overlaps atomically.

No credit for token count, process CPU time, subagent count, tool count, prompt verbosity or repeated approvals. Parallel executions are unions, not sums. Agent queued, idle or blocked on approval isn't active runtime; separate state. Retrying or splitting one objective must not create fresh task budgets. Even when task boundaries are falsely split, disjoint human support and the linear human cap prevent multiplying allowance beyond total associated human time; fixed per-task caps can still be loosened by splitting, so linkage and global cap tests matter. For v1 shadow trial, add a user-level **maximum 30 allowance minutes per UTC day** as safety ceiling; never cap genuine human time. This daily cap is optional policy parameter, not an assertion about effort, and may disadvantage cross-midnight workflows; test a rolling 24h cap as alternative. Do not reset by local timezone or program. Allocate chronologically after task caps, with earlier attended lanes preferred over autonomous within each task. Unused allowance is not carried to another task/day.

### 9.5 Worked examples (shadow policy, illustrative)

Assume no conflicts; `h` is qualifying time, all runtime disjoint from human activity unless stated. The direction and evaluation subsets are actual supported time. Values below omit daily cap unless it binds. `strict` counts only h; `delegated` applies the candidate above.

| Case | h | p / r | Uncredited w / a | Strict | Delegated candidate | Why |
|---|---:|---:|---:|---:|---:|---|
| Manual coding | 60m | — | 0 / 0 | 60m | 60m | No AI penalty |
| 5m planning then unattended overnight, no review | 5m | 5 / 0 | 0 / 480m | 5m | 5m | No valid closed task |
| 10m planning, 2m review, overnight | 12m | 10 / 2 | 0 / 480m | 12m | 15m | min(3,4,10,120)=3m |
| Balanced 30m human with 30m agent | 30m | 15 / 15 | 0 / 30m | 30m | 37m30s | Human and runtime caps each 7.5m |
| 60m human with 120m agent | 60m | 20 / 20 | 0 / 120m | 60m | 70m | 10m task ceiling |
| 20m human plus supervised waiting | 20m | 8 / 8 | 8m / 0 | 20m | 24m | Waiting half-rate cap 4m; strict counts actual evaluation instead where evidenced |
| 30m human, 30m fully concurrent agent | 30m | 10 / 10 | 0 / 0 | 30m | 30m | Runtime still 30m, zero new opportunity |
| 30m human A; agent A runs while person works B | 30m A | 10 / 10 | 0 / 0 after global mask | 30m A | 30m A | B's human time separate |
| 20m human unrelated to agent objective | 20m | 0 / 0 for task | 0 / 60m | 20m | 20m | Cannot use unrelated work as budget |
| Strong short decision, little evaluation time | 8m | 5 / 0.5 | 0 / 40m | 8m | 9m | Review-time bound limits allowance, not direct human credit |

A slower model cannot earn more than the same task budget; below cap slower runs can still produce more policy allowance. No formula can both reward duration and be invariant to duration. If test evidence shows delay incentives, remove unattended allowance entirely. For unattended jobs running in a cloud provider, only verified provider/harness execution intervals are opportunities; the device being asleep does not imply the job is still running.

### 9.6 Honest API semantics and rollout

Until approved, name the number `productive_time_estimate` in the user-facing copy, and expose `total_seconds` with `metric_definition: human_productive_time_estimate`. If `delegated-v2` is approved, the metric becomes `human_directed_development_time`. If an allowance is approved, change the policy and metric definition to e.g. `qualifying_development_time_with_delegation_allowance` and document the difference in the program consent/SDK guide. Do not market the latter as a literal hour of human struggle. Programs can refuse an unsupported policy. The primary UI still shows one number. A second diagnostic tab can show agent runtime, not another reward figure. Never silently mix seconds under incompatible definitions into a single historical result; the API requires a compatible pinned policy or responds with a policy-boundary error and documents how to request a recomputation or use separate periods. Organizer must decide whether a cross-epoch aggregate is meaningful.

### 9.7 `delegated-v2`: evaluated delegation with diminishing credit (proposed)

Sections 9.3 to 9.5 describe `delegated-v1`. This section is the delegation proposal to put to ZRL. The rates are experimental and need calibration.

**Credit.** Human time is credited exactly as in `strict-v1`, including supervision, research and testing while an agent runs. Delegated credit is added only for execution that overlaps no human time on any project or device.

| Earning execution within a rolling 24-hour window | Rate |
|---|---:|
| First 60 minutes | 100% |
| Next 120 minutes | 50% |
| Next 120 minutes | 25% |
| Beyond 300 minutes | 0% |

- A task's delegated credit is at most **three times** the human time invested in that task. Human time on other tasks funds nothing.
- The window covers all of a user's projects, tasks and agents. A new prompt doesn't reset it.
- Parallel agents count elapsed time once. A moment two tasks share goes to the task whose run started first.
- So at most 150 delegated minutes (60 + 60 + 30) can be credited in any rolling window.

**Qualification.** A run's execution qualifies only when all of these hold, judged by deterministic rules with no questionnaire, screenshot or LLM:

| Test | Rule in the engine |
|---|---|
| Direction | A credited human direction (prompt, redirect or plan change) linked to the task, no later than the run's start and at most 24 hours before it |
| Execution and progress | The run stopped and reported at least one non-repeated development operation: edit, read, search, shell, test, build, web or subagent. A failed experiment counts. Results don't matter |
| Repetition | An operation repeated (same keyed signature) with no edit in between earns nothing, from the previous operation's end to the repeat's end. Waiting for approval, queues and sleep are never execution |
| Evaluation | A credited human evaluation linked to the task (review, approval or rejection, test, preview, or bounded reading of the reply), no earlier than the run's end and at most 24 hours after it, plus at least **60 seconds** of your credited time on the task after the run. One review click, or a bare follow-up prompt, is not an evaluation |
| Progress window | Execution counts only within **15 minutes** after the latest operation that wasn't a repeat (or the run's start), and while such an operation is still running. Files the agent changed count as operations, so harnesses without tool events can still qualify |
| Integrity | Duplicated events count once, and conflicting copies of an event are dropped |
| Ownership | Direction, evaluation and invested human time all link to the same task. No separate effort score is inferred |

A directed run without an evaluation is **pending**: it earns nothing yet and is reported as `TASK_PENDING_EVAL`. A run with no development operations is `NO_PROGRESS`, and repeats are `REPEATED_OPERATION`.

**Accounting conventions.** The window holds only execution that earned, so execution past a task's cap or beyond 300 minutes doesn't use up other tasks' rates. Within a stretch at a partial rate, the earliest part is credited. Credit is assigned over one global timeline before any date query.

**Worked examples** (no earlier use of the window, no overlap, eligible execution):

| Human | Autonomous AI | Earlier 50% formula | `delegated-v2` |
|---:|---:|---:|---:|
| 30m | 30m | 45m | **1h** |
| 30m | 1h 30m | 45m | **1h 45m** |
| 1h | 2h | 1h 30m | **2h 30m** |
| 2h | 3h | 3h | **4h** |
| 3h | 5h | 4h 30m | **5h 30m** |
| 5m | 8h, abandoned | 5m | **5m** |

Two builders make the same feature. A works manually for 4 h and earns 4 h. B works 2 h with 2 h of evaluated agent execution and earns 3 h 30 m. Delegating alone shouldn't make the totals far apart. Equally, someone who spends five minutes generating an app is not owed four hours because the app is impressive: three times their investment is at most 15 delegated minutes.

**Known incentives, to calibrate before approval:**

1. **Slow models and long runs.** Below the caps, a slower model or harness still earns more for the same task, at 100% for the first hour. The caps and the 15-minute progress window bound it, and padded or stalled stretches earn nothing. Compare matched tasks across model speeds, and lower or drop tiers if slowness pays.
2. **Cheap evaluation.** A single click no longer qualifies, but a minute of checking does, and 20 minutes of direction and review still unlock up to 60 delegated minutes from a run that keeps working. Measure how often reviewers would accept such credit, and tune the 60-second minimum.
3. **Overnight runs** can earn bounded credit once evaluated the next day.
4. **Harness coverage.** Harnesses that report no tool operations can qualify only through observed agent file changes, and those without signatures get no repeat detection, which also makes the progress window more generous to them. Report credit and abstention per harness, so coverage differences aren't read as effort.
5. **Late evaluation** of an earlier run can move later runs into lower tiers. Totals stay deterministic, but a project's figure can change in a later revision.
6. **Task linking** depends on adapters tagging the same task on prompts, runs and reviews. Splitting one task gains nothing, because human time is never shared between tasks. Wrong linking loses credit.

---

## 10. Integrity, uncertainty and evidence without a submission system

### 10.1 Evidence status

Use a compact nonnumeric status separate from the time calculation. `supported` = sufficient coverage under policy and no material known contradictions; `limited` = material missing instrumentation, pending inference or legacy data; `inconsistent` = material contradictions affecting attribution or timing; `unavailable` = no usable records. A `supported` status is not proof of authenticity, absence of fraud or program approval. An empty time range with complete tracking may legitimately return zero; missing coverage returns limited/unavailable and a nullable total when no estimate is possible. UI explains the top one or two reasons, not a red/green character judgment.

Example reason codes: `HUMAN_EDIT`, `HUMAN_PROMPT_COMPOSE`, `HUMAN_PREVIEW`, `HUMAN_TEST`, `RESEARCH_LINKED`, `BOUNDED_READ`, `TWO_SIDED_BRIDGE`, `LEGACY_HEARTBEAT`, `AGENT_EXEC_ONLY`, `ATTENDED_WAIT`, `POLICY_DELEGATION`, `UNKNOWN_ACTOR`, `MISSING_FOCUS`, `TASK_UNLINKED`, `TASK_PENDING_EVAL`, `IDLE_UNCERTAIN`, `DEVICE_LOCK`, `DEVICE_SUSPEND`, `EXCLUDED_PROJECT`, `CROSS_PROJECT_CONFLICT`, `CLOCK_CONFLICT`, `LATE_EVENT`, `DUPLICATE`, `SOURCE_EXPIRED`, `RETENTION_EXPIRED`, `POLICY_CAP`. Each reason includes observed vs inferred distinction, rule ID and source coverage, without exposing content. Reason counts are for inspection and model calibration, not extra user-facing eligibility metrics.

### 10.2 Program measurement and audit flow

1. User authorizes program scopes and project range. Program requests live canonical total. Tandem returns metric, policy, revision, coverage status and optional link.
2. Program may create a **measurement reference**, a read-only record of computed inputs/range/result, not a submission or reward application. Reference ID, policy digest, ledger revision, cutoff and integrity digest are returned. No human action required beyond the initial authorization. Program stores its own reward decision and external project ID.
3. Normal reviewer sees one time figure, freshness and status. If necessary, program opens authorized evidence view with top reasons and representative interval samples. No mandatory review screen for ordinary projects.
4. For deeper investigation, a privileged reviewer requests minimal scoped evidence for selected intervals, with purpose, audit log and expiry. Independently selected samples can be chosen using server-secret HMAC seed after reference creation, stratified across credit lanes, days and source coverage. Include unbiased random sample as well as risk-based samples; never present biased sample as prevalence estimate. Persist selection seed commitment/version and sampled spans for reproducibility. Samples do not automatically prove unsampled minutes. Avoid showing irrelevant local data.
5. If private supporting evidence remains local, request optional selective disclosure or allow an equivalent public artifact; user may decline and program can determine consequences under its policy. No silent filesystem upload, no blanket access. Evidence expiration shows `unavailable`, not dishonesty. Program owns appeals and approval. Tandem owns correction of erroneous tracking, attribution, or computation.
6. Reference is immutable as an accounting observation, but privacy revocation/deletion may make it inaccessible. Never promise immutable personal data forever. Programs handle their legally required retained decision records independently. A corrected revision supersedes old result and triggers webhook, without rewriting pinned program history.

### 10.3 Threat model

Trust the server for canonical calculation under audited source; do not trust client claims simply because client binaries are signed. Threat actors include accidental duplicates, dishonest user, compromised device, malicious adapter, overprivileged app/reviewer, abusive public profile scraping and compromised server.

| Threat | Mitigation | Residual limitation |
|---|---|---|
| Agent writes create editor heartbeats | Actor-aware events, operation matching, unknown fallback | Uninstrumented AI can look human |
| Idle loops / input automation | Compare focus, project events, lifecycle, scope and independent evidence; no typing-rhythm biometric | Scripted activity can resemble genuine work |
| Modified open-source client | Server-side reconciliation, schema limits, per-device credentials, optional commitments, independent witnesses and audit | Client can fabricate in real time; no guarantee |
| Replays, duplicate delivery | Event UUID, per-source sequence, idempotency, stable canonical payload digest | Malicious newly fabricated IDs remain possible |
| Clock backdating | Monotonic boot epochs, server receive time, time-offset diagnostics, bounded offline history | Offline timestamps not server-attested |
| Multiple devices/agents/project aliases | Global user ledger, conflict resolution, canonical repo IDs, atomic correction | Ambiguous identities require correction |
| Slow agent / splitting tasks | Task-bound caps, unique human basis, day cap, no unreviewed run allowance | Residual incentive below cap, policy-dependent |
| Generic prompts / copied generated rationale | No time bonuses for words or semantics; corroboration and uncertainty | Meaning cannot be proved from metadata |
| Hidden AI browser | Site-scoped extension, voluntary declaration, don't assume unobserved = manual | Cannot detect all unknown use without invasive inspection |
| Fabricated Git history | Server-observed push/CI metadata corroborates artifact chronology only | Git does not prove human work; automation possible |
| Shared accounts / identity theft | Device management, session revocation, rate limits, anomalous overlap review | Cannot prove which person physically used device |
| Audit cherry-picking | Server-selected samples, frozen reference, explicit coverage | Sampling can miss abuse; no absolute assurance |
| Reviewers snoop | Project/range scopes, least privilege, expiration, disclosure logs, audit role approval | Authorized users may misuse information; incident response |

Optional continuity commitments: device signs batches using key stored in OS keyring, server records receipt and digest; daily append-only hash manifest uses canonical encoding and domain separation. These prove what was received and detect alteration, not whether events are true. Do not hash raw passwords/prompts/paths as privacy protection. Use random IDs and keyed local fingerprints only where justified. Independent CI/Git webhook timestamps are stronger witnesses of artifact events but not of human effort. Defer cryptographic complexity until basic event correctness is proven; use TLS, auth, server-side revision and tamper-evident storage first.

---

# PART III — TECHNICAL REQUIREMENTS

## 11. System architecture

```
WakaTime plugins ──┐       harness hooks / incremental logs ──┐
                  ├─> local ingress + sanitization <─────────┤
OS focus/idle ────┤       scoped browser / preview adapters ──┘
Git/terminal ─────┘
                         │
             Rust collector + SQLite outbox
             local project mapping / bounded journal
                         │ TLS batched minimized events
                         ▼
             Rust (Axum) API / auth / ingest validation
                         │
             PostgreSQL event + revision store
                         │ dirty-user queue
                         ▼
             deterministic Rust reconciliation worker
             (batch CLI or long-lived local process, no per-event spawn)
                         │ transactional materialization
                         ▼
             per-user interval ledger + daily aggregates
                         │
       ┌─────────────────┼─────────────────┐
       ▼                 ▼                 ▼
   SvelteKit dashboard  REST/OAuth/SDK   scoped audit / webhooks
   SSE invalidation  external programs  authorized evidence
```

One modular deployment at launch, not a microservices zoo. Axum handles HTTP, auth and the database, and the Rust engine is a pure library the server, recorder and research tools share, so there is one implementation of the rules. The API and the reconciliation worker are separate processes from one binary. PostgreSQL job table with `FOR UPDATE SKIP LOCKED`, bounded retries and lease expiry; no Redis/Kafka requirement. SSE events carry invalidation metadata, not raw events. Self-host with Compose; separate backups off-host. Consider splitting ingress/storage only after profiling.

### 11.1 Repository layout

```
/
  LICENSE, README.md, SECURITY.md, CONTRIBUTING.md, PRIVACY.md
  Cargo.toml
  crates/events/           event envelope and strict payloads
  crates/engine/           pure deterministic accounting + fixtures
  crates/server/           Axum API, auth, ingestion, OAuth, webhooks, worker
  crates/daemon/           recorder, CLI and platform adapters
  crates/research/         bounded failure-driven evaluation (addendum)
  apps/dashboard/          SvelteKit + TypeScript, static build
  apps/browser-extension/  WXT + TypeScript
  adapters/                harness plugins in the harness's own language
  sdk/typescript|python|ruby/
  policies/                versioned TOML policies
  migrations/              SQL, retention jobs
  deploy/                  Compose, Caddy, Cloud Run, backup and restore
  docs/                    setup, integration, privacy, policy, support
```

Choose dependencies with AGPL-compatible licensing and document external protocol/client license boundaries. Do not copy competitor code without reviewing licenses and maintaining notices; independent implementations can use documented concepts. AGPLv3 obligations for modified network services, complete corresponding source and distribution must be reviewed before release [S16].

## 12. Exact telemetry and privacy contract

### 12.1 Data inventory

| Field / event | Local observation | Default synchronized value | Purpose / sensitivity |
|---|---|---|---|
| Device | Random ID, boot epoch, adapter version | Pseudonymous ID, version | Dedupe; not hardware fingerprint |
| Time | UTC, monotonic offsets, receipt | UTC interval, seq, clock quality | Accounting; detailed routine is sensitive |
| Project | Root path, repo remote, workspace mapping | Stable project UUID, user-approved display name, provider ID if linked | No raw absolute paths; repo names may identify user |
| Heartbeat | Entity/file, language/editor, write/category | Opaque entity ID or no entity, language/editor/category, origin | Legacy plugin may send raw path to local proxy; never forward unsanitized to Tandem server |
| OS | Platform/version class | OS family, adapter capability | Compatibility; avoid hardware serial/username |
| Focus | Foreground project surface identity | Coarse project-associated category, interval, confidence | Do not upload window titles/process args or all apps |
| Presence | Idle threshold crossing, lock/sleep | Coarse state and boundaries during tracked project context | No continuous global presence monitoring |
| Input | Editor or approved surface aggregate active window | Presence flag/category, coarse count bucket if needed | No keys, coordinates, exact typing rhythm, clipboard contents |
| Prompt | Existing hook/session record, transient text optional | Human turn ID, timing, counts/buckets, optional derived features | Never raw content by default; local feature opt-in |
| Response | Lifecycle and visible length when available | Duration, completion, optional count bucket | No answer contents |
| Agent | Root run/parent IDs, start/end/state, reported model/harness | Run IDs pseudonymous, lifecycle, tool category, counts, model if opted | No API keys, tool parameters, shell text |
| Intervention | Approval, rejection, interruption, plan change | Event type, timestamp, linkage, origin | Human actor only when adapter supports it |
| File change | Watcher or editor diff metadata | Change size bucket, file category, actor confidence, opaque resource ID | No raw diffs; ignore excluded/sensitive roots |
| Terminal | Project-associated shell integration events | Human/agent/unknown invocation, category, exit status/duration | No command text, output or environment |
| Test/build | Integration result | Status, count buckets, duration, opaque operation ID | No error/log bodies |
| Preview | Authorized localhost/design surface activity | Project, interaction category, focus/time | No screenshot or page contents |
| Research | Approved site/project association | Coarse documentation/AI category, duration; no URL/title by default | No general browsing history |
| Git/CI | Authorized repo metadata / provider webhook | Repo ID, public commit ref if authorized, timestamps/result | No private code cloning or broad repo access |
| Source health | Hook version, capability, failures | Coverage flags, gap durations, sanitized error code | Distinguish unavailable from zero activity |
| Account | Identity provider token/identity | Private stable subject, display handle, email only if needed | Never public email, Slack ID or access token |
| Audit | Optional selected local evidence | Only separately authorized minimized records | Scoped access, expiry and revocation |

Data minimization is default, not an optional privacy tier. Telemetry must stop when no approved project context exists, except minimal lifecycle of already-authorized running agents. A user can exclude projects/folders and pause tracking; default ignore `.env`, secret files, home directory as a project, unrelated workspaces and known sensitive locations. The collector may learn a path to map it, but must not persist absolute path outside its necessary local mapping. Redact debug logs, crash reports and request bodies. Do not capture global clipboard or raw key events even if a library makes it easy. No webcam/mic, screen recordings, behavioral biometrics, location/GPS, network packet inspection, browser cookies, passwords or private source bodies. Do not use IP for fingerprinting; infrastructure IP logs short retention only for security, not public or productivity logic. Exact integration payload must be audited with network captures; direct third-party heartbeats may contain raw fields before server sanitization, so prefer local ingress and warn clearly for legacy direct mode. Do not claim "never receives paths" until test confirms it for that path.

### 12.2 Source capability matrix (targets, not installed-version verification)

| Source | Desired observations | Method | Degraded behavior |
|---|---|---|---|
| WakaTime CLI / editors | project, heartbeat, category, language, editor, actor if reported | local compatible endpoint or direct sanitized service | legacy evidence tier; unknown actor if missing |
| VS Code / compatible forks | active workspace, document navigation, human-originated edit where knowable | optional thin extension | use heartbeat only; document change event alone doesn't prove actor |
| Claude Code | session, prompt submission, tool starts/ends, stop, permission/interruption where exposed | documented hooks, incremental local log parsing | missing event state unknown; no hook blocks execution |
| Codex | thread/turn/item, run/task state, tool events | documented app-server/hook or versioned session parser | supported client variants separately; do not assume all hosts same |
| Cursor | prompt and agent lifecycle, tool/edit events where available | official hooks | unknown if version missing; no parsing entire IDE DB by default |
| Gemini CLI | lifecycle and tool event hooks | official hook reference | version fallback |
| OpenCode | plugin events for sessions/tools/messages | plugin API | version fallback |
| Browser AI (Chromium/Firefox) | approved origin, project association, turn start/finish, focus, composition/evaluation flags | optional site-specific content script + native messaging | no general browsing; user association or unknown when no project context |
| Terminal | human command initiation, cwd association, exit code | shell integration, process metadata | no reading history or args; unknown actor if no initiation signal |
| Local preview | user interaction within registered localhost/preview | browser/native integration | unsupported app unknown; no screen capture |
| Git | local repo mapping and public commit refs | lightweight file watcher, bounded Git queries, provider API/webhooks | offline queue / no repo link still allows tracking |
| External CI/cloud agents | provider-reported execution lifecycle and artifacts | authorized remote connector/webhook | no claiming local client can observe cloud runtime when offline |

Maintain a version-pinned matrix with `supports` bitset for every event type, fixtures from actual tools, license, tested OS, install/uninstall steps, privacy fields and expected behavior on failure. Prioritize pilot usage; all model providers supported through harness events, not API interception. No requirement to route AI traffic through a Tandem proxy or decrypt TLS. Generic adapter SDK available for every model/harness; coverage isn't guaranteed automatically. Official documentation links in sources [S8–S13].

### 12.3 Platform implementation

- **Windows:** per-user background service/startup task, foreground window and idle APIs in user mode (only project classification; do not retain titles), session lock notification, sleep/resume. Signed installer and verified update manifest; avoid admin, unsigned-driver or AV bypass instructions. Test Windows 10/11, x64 and ARM where supported, non-admin account and old laptop.
- **macOS:** user LaunchAgent, app activation/idle state through permitted APIs, accessibility only if optional adapter requires and user consents; no Screen Recording permission for core. notarization/signing plan; Intel and ARM builds. Never silently grant permissions.
- **Linux:** user systemd or XDG autostart. X11 active window/idle where permitted; Wayland compositor-specific interfaces only with user consent, editor/browser adapters fallback on GNOME/KDE/wlroots. No bypass of compositor restrictions or privileged input devices. Test Fedora/Ubuntu plus common Wayland environments.
- **Remote/WSL/SSH/containers:** agent/editor observation may occur remote; link to authenticated local foreground or explicit workspace session. Remote runtime alone is not human presence. Use paired device/source IDs, same canonical project ID and global dedupe. Never scrape remote shell history. If no presence info, honest coverage flag. Cloud agents record provider events when integrated, not guessed runtime.

Core resource targets: daemon steady RSS <=50 MB, p95 <=80 MB under normal activity; avg CPU <1% of one logical core while active over a representative session, idle near zero; report CPU as core-seconds and device specs to avoid ambiguity. No GPU. Bounded disk queue <=100 MB default, configurable local retention 30 days, graceful degradation on pressure. Native tray UI optional; no always-open Electron process. Event-driven watchers, debounce, incremental parsing; never rescan entire repository or transcript repeatedly. Hooks must enqueue asynchronously with small bounded timeout (<50 ms local target) and fail open for user's tooling.

## 13. Installation, coexistence and adapter protocol

### 13.1 WakaTime ingress

WakaTime CLI documents multi-endpoint delivery [S14]. This can enable coexistence, but a raw direct second endpoint may send private path metadata. Preferred route: local authenticated/loopback proxy accepts standard heartbeat and bulk endpoints, sanitizes for Tandem, and forwards unchanged to Hackatime only if the user chose coexistence and explicitly authorized that existing destination. Preserve original config and auth separately; do not replace or export Hackatime keys without consent. Use distinct credentials and per-destination queue state. Other apps on localhost are untrusted: random local token, bind loopback only or OS socket with ACL, no arbitrary target proxy or browser-accessible CORS wildcard. Direct Tandem endpoint remains for plugins unable to use local proxy, with documented path hiding/legacy ingress limitations. Test single/bulk/duplicate/offline responses against actual plugins; support expected response envelope, auth and HTTP codes. Never acknowledge a batch as durable until locally queued or remotely accepted. Forward only original editor activity, never synthesized productive seconds as fake Hackatime heartbeats.

Existing Hackatime OAuth supports project/hours/latest-heartbeat reads [S3], not a documented complete event history feed. Imported data remains `legacy_import`, separate from evidence-supported productive time unless organizer authorizes historical policy. No claim that account linking reconstructs all past agent activity. Configure carefully with reversible changes and source health diagnostics.

### 13.2 Adapter interface

```rust
// Illustrative interface, exact types generated from versioned schema.
trait Adapter {
    fn descriptor(&self) -> AdapterDescriptor; // id, version, capabilities, privacy manifest
    fn install(&self, granted: Grants) -> Result<InstallReceipt>;
    fn normalize(&self, input: LocalObservation) -> Result<Vec<Event>>;
    fn health(&self) -> Health;
    fn uninstall(&self, receipt: InstallReceipt) -> Result<()>;
}
```

Adapters declare input scope, whether transient text processed, emitted fields, known limitations and liveness. Prefer bundled audited native adapters. Third-party adapter SDK is a protocol, not permission to execute arbitrary unreviewed plugins inside privileged process. Out-of-process extensions use local socket/token, bounded messages, capability restrictions, no direct account access; sandbox where available. A malicious adapter can still lie about its own observations; label origin. Reject undeclared fields, size limit, schema and version mismatch. Test sample adapters and document migration. Hook files must preserve existing user hooks and uninstallation restores only our changes, not overwritten user configuration.

## 14. Canonical event schema and ingestion

### 14.1 Envelope v1

```json
{
  "schema_version": 1,
  "event_id": "uuid-v4",
  "device_id": "uuid-v4",
  "boot_id": "uuid-v4",
  "source_id": "claude-code",
  "source_version": "adapter-version",
  "sequence": 481,
  "event_type": "agent.tool.end",
  "actor": "agent",
  "actor_basis": "harness_event",
  "project_id": "uuid-v4",
  "project_basis": "workspace_binding",
  "session_id": "opaque-session-id",
  "root_task_id": "opaque-task-id",
  "run_id": "opaque-run-id",
  "parent_run_id": null,
  "occurred_at_ms": 1795903200000,
  "monotonic_ms": 832193,
  "duration_ms": 1200,
  "coverage": ["agent_lifecycle", "tool_category"],
  "payload": {"tool_category": "test", "result": "failed"}
}
```

Server determines user from authenticated device token; never accepts client-provided user ID as authority. `duration_ms` only for events with defined span semantics; bound by schema and timestamps. `actor_basis` enum (observed interaction, native agent event, inferred correlation, unknown) must not falsely claim OS input is human verified. `project_basis`: explicit mapping, provider ID, workspace, local root, inferred, unknown. IDs opaque and scoped; no raw cwd, file path, prompt or provider credential. Server adds `received_at`, payload digest, source quality and processing status. Allow only event-specific payload fields; strict JSON schema, maximum body and nesting; avoid arbitrary text. Unknown future schema => quarantine/sanitized error, not silent acceptance.

### 14.2 Minimum event types

| Type | Payload fields (allowlisted examples) |
|---|---|
| `editor.heartbeat` | entity opaque ID, language enum/string sanitized, editor ID, category, write flag |
| `human.activity.span` | surface category, activity kind, start/end via duration, count bucket optional |
| `focus.change` / `focus.sample` | approved surface ID, project association, state |
| `presence.change` | lock/unlock/idle-threshold/suspend/resume/pause; state, no global history |
| `human.prompt.submit` | turn ID, composition duration when measured, length bucket, optional feature flags |
| `human.intervention` | approval/reject/interrupt/redirect/plan-change, target run |
| `agent.run.start/end/liveness` | harness, state, model optional, status, run and parent IDs |
| `agent.tool.start/end` | tool category, operation ID, result, duration |
| `agent.wait.start/end` | reason category: approval, queue, external dependency |
| `artifact.change` | resource opaque ID, size bucket, change category, actor basis |
| `terminal.run.start/end` | operation ID, actor, exit status category |
| `test.result` / `build.result` | operation ID, outcome, optional count bucket |
| `preview.activity` / `research.activity` | approved surface, interaction category, project |
| `git.commit` / `git.push` / `ci.result` | authorized provider reference, external witness timestamp |
| `source.health` | supported capabilities, gap/error code, status |
| `project.mapping` | project UUID, mapping version, action enum; path stays local |

### 14.3 Delivery, offline and clock

- Local SQLite WAL; transaction appends normalized event and destination outbox. Batch up to 200 events or 128 KiB compressed, whichever first; flush within 10–15 s online, jitter, exponential backoff with cap and respect Retry-After. Max decompressed payload 1 MiB; no decompression bombs. Event idempotency key `(device_id,event_id)` plus unique source sequence within boot epoch; digest mismatch is contradiction, not overwrite. Return per-event accepted/duplicate/rejected status and cursor; retry only unacknowledged. Auth failure pauses sync and prompts re-login on dashboard, not every session.
- Sequence gaps are diagnostics. Server may receive batches unordered and duplicate; normalize event set before computation. Offline local timestamps labeled unwitnessed; accept within configured backfill horizon (30 days default, explicit longer import path), never infer missing days. Future events beyond small clock tolerance (e.g. 2 min) quarantined; compare monotonic durations and wall-clock shifts; timezone changes don't change elapsed time. Across boot epochs, require explicit boundaries; no negative span or inferred sleep.
- Queue retention 30 days / 100 MB; if disk pressure, keep essential time/coverage and lifecycle boundaries, drop optional high-resolution features first and emit coverage-gap event. Do not silently delete unsynced credit-critical events. Expose status and export. User exclusion/deletion scrubs queued records before send. Retention and truncation must not make a previously detailed record falsely look complete.
- Server batching validates credentials, schema and rate limits, inserts durable minimal data, updates dirty-user affected range; 202 accepted after transaction; SSE only after committed aggregate. Rate limit per device/user/app and global abuse; e.g. 60 requests/min and 2,000 events/min per device as initial ceilings, tune for real burst/backfill; allow controlled bulk replay. No unlimited payload or arbitrary file uploads.

## 15. Persistence, reconciliation jobs and consistency

### 15.1 Logical schema

| Table | Key fields / purpose |
|---|---|
| users | UUID, identity issuer + subject unique, handle, visibility, consent versions, created/deleted state |
| devices | UUID, user_id, token hash, public key optional, platform, capabilities, last_seen, revoked_at |
| projects | UUID, user_id, display_name, provider repo ID optional, visibility, archived_at, mapping_revision |
| project_aliases | user_id, opaque workspace/root ID, project_id, valid time interval, revision |
| events | user_id, device_id, event_id, occurred_at, received_at, source, sequence, project_id, event_type, actor, normalized payload, digest |
| event_keys | device_id/event_id unique, payload digest, expiry; dedupe across event time partitions |
| source_coverage | user_id, device_id, source, range, capability flags, known gaps |
| tasks | task ID, project/user, root run, direction/evaluation evidence references, state, mapping/policy version |
| policies | immutable policy ID, canonical JSON, digest, engine version, approval status, effective_at |
| dirty_users | user_id, affected range, input watermark, lease, attempts, next_run |
| ledger_revisions | user_id, revision, policy_id, input watermark, coverage, created_at, supersedes |
| credit_spans | user_id, revision, project_id, start_ms, end_ms, credit class, reason ID, task_id, evidence refs |
| daily_project_stats | user_id, project_id, UTC day, revision, policy_id, credit_ms, observed project/human/agent diagnostic totals, status |
| measurement_refs | UUID, program app, user/project, range, revision, policy digest, total_ms, coverage, consent ID, expiry |
| oauth_apps / grants / tokens | app identity, exact redirects, scopes, user/project grants, token hashes, revocations |
| webhook_outbox | UUID, app_id, event type, payload, attempts, delivery state |
| audit_access | actor, grant, purpose, project/range, action, timestamp, expiration; no private content |
| external_project_links | program ID, external project ID, Tandem project ID, verified association, provenance |
| deletion_jobs | user/project scope, stage, retry, tombstone expiry |

Partition events by UTC occurrence month; index `(user_id, occurred_at)` and `(user_id, project_id, occurred_at)` for reconciliation and queries. Separate dedupe table because PostgreSQL partitioned unique indexes must include the partition key. Limit normalized payload sizes; prefer typed columns for hot paths and compact JSONB for sparse fields. Keep high-frequency local sampling aggregated before upload. Avoid global joins and full table scans on every heartbeat. Track bloat and index amplification in load tests. Store independent Git/CI records in a separate witnessed-events table or typed events with validated provenance. Project IDs stable across rename; don't merge by case-insensitive string alone. For monorepos, explicit user mapping of subpaths; prevent overlapping ownership. Alias history is effective-dated; retroactive corrections require intentional remap and revision, not silent merge of unrelated projects.

### 15.2 Database invariants (illustrative PostgreSQL DDL)

```sql
CREATE EXTENSION IF NOT EXISTS btree_gist;
CREATE TABLE credit_spans (
  user_id uuid NOT NULL,
  revision_id bigint NOT NULL,
  project_id uuid NOT NULL,
  span int8range NOT NULL,
  kind text NOT NULL CHECK (kind IN ('direct','inferred','waiting_allowance','delegation_allowance')),
  policy_id text NOT NULL,
  reason_code text NOT NULL,
  task_id uuid,
  CHECK (NOT isempty(span) AND lower_inc(span) AND NOT upper_inc(span)
         AND NOT lower_inf(span) AND NOT upper_inf(span)),
  EXCLUDE USING gist (user_id WITH =, revision_id WITH =, span WITH &&)
);
-- Add foreign keys to a revision owned by the same user and to a project
-- owned by that user. Production partitioning must retain the per-user
-- global exclusion constraint across all projects; do not partition by project.
CREATE TABLE daily_project_stats (
  user_id uuid NOT NULL, project_id uuid NOT NULL,
  day date NOT NULL, revision_id bigint NOT NULL,
  policy_id text NOT NULL,
  credit_ms bigint NOT NULL CHECK(credit_ms >= 0),
  agent_wall_ms bigint NOT NULL CHECK(agent_wall_ms >= 0),
  evidence_status text NOT NULL,
  PRIMARY KEY(user_id, project_id, day, revision_id),
  CHECK (credit_ms <= 86400000)
);
```

Exclusion constraint is a defense-in-depth check, not a replacement for engine invariants. In production, revision storage must avoid copying the entire historical ledger on every sync. Use versioned immutable interval chunks (e.g. per UTC day), manifests referencing unchanged chunks, atomic current pointer, and retention of old revisions needed by references. Enforce no cross-day span or split at day boundary. The shown DDL is a simplified single-revision validation model; choose equivalent cross-chunk checks before migration. Check per-user sum across projects, not only per-project daily limit.

### 15.3 Incremental reconciliation

Ingest coalesces dirty ranges per user. Worker obtains per-user lease/advisory lock, reads a consistent input snapshot, resolves mapping, expands affected bounds by maximum inference window and linked task horizon. Recompute all overlapping projects and allowance tasks, including any later evaluation that changes an earlier run. Global daily allowance caps require recomputing the complete affected UTC days; propagate task/dependency changes until fixed point, with full recompute fallback. Never calculate independently by project and merge totals afterwards. Publish all new day chunks and manifest in one transaction; compare input watermark before replacing current pointer. If newer input arrived, keep dirty job; no lost updates. Emit webhook/SSE invalidation from transactional outbox. Crash before commit leaves old revision valid. Jobs idempotent. Canonical digest over sorted event IDs, normalized inputs, policy digest, mapping revision and cutoff; canonical serialization must specify field ordering, numeric representation and Unicode rules. Hash is an integrity reference, not proof of human presence.

Bound frequent recalculation: debounce 5–15 s, batch per user, compute only affected days/linked tasks; hot dashboard requests read precomputed aggregates. For arbitrary date queries, use daily totals for complete UTC days and clip exact spans on boundaries. Revisions preserved until configured measurement retention; older compact aggregate history can remain while detailed evidence expires, with explicit evidence status. Late data or corrected mappings produce revised total, webhook and visible change log. No exact replay promise beyond retained normalized inputs; references disclose retention limits.

## 16. API specification — no submissions endpoint

All routes below are proposed Tandem contracts, not actual deployed URLs. Base `/api/v1`; JSON; integer seconds; RFC 3339 UTC timestamps; all date ranges half-open `[from,to)`. SDKs accept ISO timestamps or convert user-local dates explicitly. Do not use ambiguous inclusive end dates on native API. Every data operation enforces user, app, project and range scopes. Public profile routes expose only user-selected aggregates, never private detail. Return `application/problem+json` error objects per RFC 9457 [S17]; include stable code and request ID, no sensitive payloads. Cursors opaque and stable, limit <=100. Rate limits per principal; Retry-After. ETag/If-None-Match on stats; no caching private responses in shared CDN.

| Method / route | Auth / purpose |
|---|---|
| POST `/devices/register` | authenticated user + one-time pairing code; issue scoped ingest credential |
| GET `/devices` / DELETE `/devices/{id}` | user; manage/revoke |
| POST `/events/batch` | device ingest scope; idempotent minimized events |
| POST `/wakatime/v1/users/current/heartbeats` | compatible credential; validated heartbeat |
| POST `/wakatime/v1/users/current/heartbeats.bulk` | compatible bulk; exact legacy response tested |
| GET `/me` | `profile:read`; minimal identity |
| GET `/projects` | `projects:read`; authorized projects only |
| GET `/projects/{id}` | `projects:read`; stable ID, repo link, status |
| PATCH `/projects/{id}` | owner; rename/archive/mapping correction, revision |
| GET `/projects/{id}/time?from=&to=` | `time:read`; canonical result, range and revision |
| GET `/time?from=&to=` | `time:read`; all allowed projects, global sum |
| GET `/projects/{id}/days` | `time:read`; daily totals, policy boundaries |
| GET `/projects/{id}/analytics` | owner or explicit `analytics:read`; secondary metrics, not reward totals |
| POST `/measurements` | `measurements:create` + time grant; pin accounting reference only |
| GET `/measurements/{id}` | originating app/user with current grant; frozen result or revoked/expired |
| GET `/measurements/{id}/evidence` | `evidence:read` plus project/range; concise reason summary |
| POST `/measurements/{id}/evidence-requests` | approved auditor scope; purpose-bound optional disclosure request |
| GET `/integrations` | user; source health and coverage |
| GET `/stream` | user session; SSE invalidations; re-fetch authorized stats |
| GET `/public/{handle}` | public only if enabled; minimal profile + shared coarse aggregate |
| POST `/webhooks` / DELETE `/webhooks/{id}` | registered app owner; verified HTTPS target |
| POST `/export` / DELETE `/account` | owner + recent auth; asynchronous export/delete with status |
| GET `/openapi.json` | public documentation, no secrets |

### 16.1 Native time response

```json
{
  "project_id": "6d4d39f0-b925-4ce6-8ac0-0650f5d1a479",
  "from": "2026-11-01T00:00:00Z",
  "to": "2026-11-30T00:00:00Z",
  "total_seconds": 45720,
  "metric_definition": "human_productive_time_estimate",
  "policy_id": "strict-v1",
  "policy_digest": "sha256:example",
  "revision": "rev_187",
  "status": "supported",
  "provisional": false,
  "as_of": "2026-11-30T00:03:02Z",
  "evidence_url": "/api/v1/projects/6d4d39f0-b925-4ce6-8ac0-0650f5d1a479/evidence"
}
```

Example values are fictional. `total_seconds` is nullable if no usable records exist; distinguish missing data from genuine zero. `status` is evidence coverage, not approval or fraud. If a requested period crosses incompatible policy definitions, return 409 `POLICY_BOUNDARY` with compatible ranges, not silently mix. If a same-definition ruleset updates, document effective version and either return segmented metadata under one approved aggregation convention or require pinning. `provisional` means open intervals/pending reconciliation can change; programs decide when to pin. No arbitrary `userId` override to access someone else's hours; token determines subject and permitted projects. Avoid returning raw user email/Slack ID except explicitly needed and scoped. The illustrative evidence link must be implemented as scoped project summary or replaced by a measurement route, not a public bearer link.

### 16.2 Measurement reference

```http
POST /api/v1/measurements
Authorization: Bearer <user-authorized app token>
Idempotency-Key: <random-key>
Content-Type: application/json

{"project_id":"6d4d39f0-b925-4ce6-8ac0-0650f5d1a479",
 "from":"2026-11-01T00:00:00Z","to":"2026-11-30T00:00:00Z",
 "expected_revision":"rev_187"}
```

Response 201 with measurement ID, same canonical fields, revision and expiry. Revision mismatch 409; program can re-fetch and choose whether to pin updated result. No submission body, screenshots, project eligibility, approval status or reward amount. Idempotent by app + key + request digest. References do not create credit or reserve hours; program-specific duplicate reward prevention belongs to program. Tandem enforces non-overlapping elapsed ledger per user, not global YSWS reward policy. Externally linked project records may be reused only if organizer rules permit; no internal "weighted project" counter asserted official.

### 16.3 Developer SDKs

TypeScript P0, Python/Ruby P1 or P0 if active program needs them. Generate types from OpenAPI; ergonomic wrappers and retry policy for idempotent reads only. Never expose app secret to frontend. Authorization code exchange happens server-side for confidential apps. Native apps use PKCE. Example conceptual TypeScript (package name reserved only after publishing; no actual install claim):

```ts
import { Tandem } from '@tandem/sdk';
const tandem = new Tandem({ accessToken: userAccessToken });
const projects = await tandem.projects.list();
const time = await tandem.projects.time(projects.items[0].id, {
  from: '2026-11-01T00:00:00Z', to: '2026-11-30T00:00:00Z'
});
if (time.totalSeconds === null) throw new Error('Tracking unavailable');
// Program owns eligibility decision. Check supported metric definition/policy.
if (!acceptedPolicies.has(time.policyId)) throw new Error('Unsupported policy');
const hours = time.totalSeconds / 3600;
```

SDK functions: `oauth.authorizeUrl`, `oauth.exchange`, `oauth.refresh`, `projects.list/get/time`, `time.get`, `measurements.create/get`, `evidence.summary`, `webhooks.verify`. Typed errors, timeouts, bounded retries, token storage guide, examples for Next.js/Express, Flask and Rails, mock server and contract tests. Use scopes: `profile:read`, `projects:read`, `time:read`, `measurements:create`, `analytics:read`, `evidence:read`; elevated `evidence:request` only approved program staff, separate authorization. Ingestion credentials cannot read user data; app read tokens cannot ingest. Service account cannot read arbitrary users without an active explicit grant or organizer-approved legal basis. Avoid default blanket admin scope.

### 16.4 Hackatime compatibility layer

Kairos already documents a compatible API [S4]; this is required adoption parity, not novelty. Pin Hackatime OpenAPI snapshots and implement supported read shapes (`/api/v1/authenticated/me`, `/hours`, `/projects`, `/streak`, `/heartbeats/latest` where privacy permits). Native and compatibility routes must have explicit metric semantics. Because legacy clients may assume conventional activity time, expose compatibility mode only when the program explicitly configures Tandem's productive metric and policy; do not silently swap conventional hours for weighted estimates. Document unsupported fields, especially filenames/email and any trust-level mapping. Never return a fake latest heartbeat; return null/limited if unavailable. Integration migration: change base URL, auth grant, metric acceptance and project ID mapping; not promise zero changes. Legacy raw activity imports cannot masquerade as newly verified credit. Test response compatibility, date inclusivity and timezone, pagination and error semantics against a real client. Keep original Hackatime forwarding opt-in.

### 16.5 OAuth, webhooks and live dashboard

Use audited OAuth/OIDC components, authorization code + PKCE S256, exact registered redirect matching, state, issuer/audience verification, short-lived access tokens (15–60 min), refresh rotation/reuse detection, secure cookies, CSRF protection, revocation and app verification [S15]. Never implement password authentication from scratch if identity provider works. Hack Club identity integration requires actual organizer credentials and approved scopes. Separate login identity from third-party delegated API access. Audit permissions and revocation propagate immediately; cache keys include grant/revision.

Webhook types `project.time.updated`, `project.mapping.updated`, `measurement.superseded`, `grant.revoked`; payload minimal IDs, revision, policy, no private evidence, signed HMAC over timestamp + raw body, unique delivery ID; replay window, exponential retry for 24h, dead letter and manual resend, receiver dedupe. SSRF protection for outbound webhooks: verified HTTPS, resolve/recheck public IP, deny private/loopback/metadata endpoints, bounded redirects/timeouts and body. SSE sends `revision.changed` / `sync.status` only, auth required, reconnect using last event ID or refetch. No exact live presence on public profile. Use CDN for static assets only; no cross-user private cache leakage.

## 17. Privacy, retention, abuse and security requirements

### 17.1 Retention defaults (proposals pending legal/organizer review)

| Data | Default | Rationale |
|---|---|---|
| Transient raw text if opted in | memory only; discard immediately after feature extraction | no prompt archive |
| Local normalized detailed events | 30 days, <=100 MB configurable | bounded troubleshooting/audit |
| Unsynced outbox | 30 days, warn before expiry; preserve essential events under pressure | offline support |
| Server minimized raw events | 30 days hot, up to 90 days if justified and consented for evidence | calibrate/inspect without indefinite routines |
| Credit spans and daily aggregates | account lifetime or shorter user-controlled policy | historical stats; compacted evidence may expire |
| Measurement references | 90 days by default or program-specific justified retention | stable reference without permanent dossier |
| Optional disclosed evidence | <=30 days after request resolution, hard expiry | purpose-limited access |
| Security access logs | 30–90 days, restricted | abuse response, no content |
| Backups | 30 days rolling encrypted, deletion tombstones reapplied on restore | recover without resurrecting deleted accounts |

No promise of permanent replay: once evidence expires, total can remain historical but exact re-derivation may not be possible; show status. User can export machine-readable normalized data, project totals, policy and consent history. Account deletion disables tokens immediately, queues deletion of personal records and local uninstall/purge instructions, removes public profile, revokes references; notify programs via minimal revocation webhook where appropriate. Target active-store deletion within 30 days, backup expiration within configured window, explain legal exceptions. Separate program's retention responsibilities. No selling data, ads, training external AI on user data or unapproved secondary use.

### 17.2 Youth safety and public-by-default requirement

Bounty requires public-by-default profiles, not public minute-level timelines. Proposed default: pseudonymous handle and optionally coarse total / shared project count, no email, exact age, school, country, precise live status, detailed timestamps, private repo names, machine identifiers or prompt features. Public profile easily disabled, no search-engine indexing by default until youth/privacy review; public project-level sharing explicit. Delay/aggregate activity to avoid revealing school/sleep routine. If age-appropriate design guidance or law requires higher privacy, negotiate exact acceptance with organizer before launch. Do not treat Hack Club bounty text as legal authorization. Consult applicable child privacy, data protection, identity and parental consent requirements in served jurisdictions; no legal compliance claim solely from this spec [S18]. Anti-harassment: no DMs, ranking pressure or public trust/fraud badge. Rate-limit profile crawling, prevent enumeration and allow pseudonym change without exposing previous aliases.

### 17.3 Security engineering checklist

TLS everywhere; secure credential storage (OS keyring; hashed server tokens); rotate signing keys; least-privileged DB role; no secrets in logs or examples. Validate project ownership and row/property-level authorization on every endpoint. Tests for IDOR/BOLA, cross-app scope, revoked grant, OAuth redirect, CSRF, webhook SSRF, malformed event JSON, compression bombs, rate abuse, XSS in project name/labels, SQL injection, path traversal in local adapters, malicious plugin and log parser input. Use parameterized SQL, strict JSON schemas, CSP, secure cookies, sanitized Markdown if displayed, secret scanning, pinned deps and SBOM, signed release manifest and rollback. Verify updater downloads and avoid remote code execution from adapter config. Local server not publicly accessible. Least permissions for Git provider; verify webhook signatures and repository ownership; no broad private repo read by default. Security.md vulnerability disclosure, emergency key revocation, incident response and user notification plan. [S19] for API security reference.

## 18. Capacity, performance and deployment

### 18.1 Workload model

Reference: 15,488 MAU, 109,759 tracked hours/month = 6,585,540 minutes. At one heartbeat per 30 s of tracked time: 13,171,080 records/month, ~5.08 events/s average over a 30-day month. Additional summarized telemetry at 4 events/min adds 26,342,160 records/month. Combined ~39.51M records/month (~15.24/s average). A 20x peak ~305 events/s; test 500/s sustained plus bursts/offline backfill. These assumptions are illustrative and depend on agent runtime, source density, active days and concurrency. Agent runtime can exceed tracked human hours, so benchmark a 2–4x AI-heavy scenario too. If all users upload minute-level summaries, event overhead decreases; do not sync every five-second local input sample or every streaming token.

Assume 250–500 bytes per normalized event *before* DB overhead: 39.5M * 250–500 = ~9.9–19.8 GB decimal/month raw; with ~2–3x storage/index overhead, ~20–60 GB/month hot data. 90-day retention can require 60–180 GB before backups and ledger, so start with 250–500 GB storage headroom and measure. Use batch compression, bounded payloads, partition retention, local aggregation, compact typed spans and daily materializations. If 4x observed load exceeds budget, reduce optional high-frequency telemetry or shorten justified retention; do not drop critical boundaries silently. Test request traffic separately: 15k MAU does not mean 15k concurrent SSE; simulate 1k and 3k connections, reconnect storms and polling. Worst-case sync and database capacity must be measured.

### 18.2 Budget envelope (planning allowances, not vendor quotes)

| Item | USD/month |
|---|---:|
| Compute: API + reconciliation workers | 90 |
| Database / fast persistent storage | 115 |
| Encrypted offsite backups / object storage | 40 |
| Transfer / CDN / DNS | 25 |
| Monitoring, logs, email / operations services | 30 |
| Redundancy / peak capacity / contingency | 100 |
| **Total planning ceiling** | **400** |

$100 headroom below $500 ceiling; actual deployment price depends on region, storage, redundancy, traffic, tax and provider. Cost must include any paid identity, audit object storage, model service or external API; avoid a per-minute cloud classifier, no video uploads. Labor not counted unless organizer includes it. Baseline single host or small API+DB separation with Postgres, reverse proxy and external backups; self-hosting instructions. Scale worker count independently only when measured. Do not purchase infra on the basis of this table; get actual current quotes and benchmark before claiming compliance.

### 18.3 Load test and service objectives

- Replay synthetic and consented anonymized event distributions at 1x, 2x, 4x reference; 500/s sustained, 2,000/s short bursts, multi-day offline backlog, high agent concurrency, 1k/3k SSE; measure ingest p50/p95/p99, dirty backlog, reconciliation lag, stats query latency, CPU/RAM/IOPS/disk growth, transfer and actual cost. Set p95 ingest <=250 ms normal batch, stats <=300 ms hot, visible <=30 s online; backlog recovers after surge within tested SLA.
- Collector benchmark on low-spec Windows (e.g. 4 GB RAM old CPU/HDD or SSD), macOS Intel/ARM, Linux Wayland/X11; no GPU, measure battery/CPU/RSS and hook latency. Script real sessions with editor, multiple agents, browser, build. Publish hardware, tool versions and methodology. Targets not claimed measured.
- Availability target 99.5% initially; tracking offline tolerates downtime. RPO <=24 h for aggregate server backups initially, RTO <=4 h; local outbox can recover events if server state lost, but acked data must not be assumed available indefinitely. Test restore with deletion tombstones, revision consistency and credential rotation. Backup verification daily/weekly as appropriate; migration rollback plan. Health endpoint no secrets; metrics by aggregate counts rather than user/project labels; alerts on queue age, disk, API errors and backup failures.

---

# PART IV — VALIDATION AND EXECUTION

## 19. Calibration and scientific evaluation

### 19.1 Dataset and label protocol

Start with 20–30 diverse consenting builders for usability and sensor coverage, then 50–100+ independent builders for calibration and held-out validation as resources allow. Need organizer-approved rubric and appropriately anonymized historic High Seas/Stardance decisions if available; older labels may reflect different policies and should not be treated as universal minute truth. Sample diverse skill levels, languages, platforms, assistive input, game/UI/hardware, manual coding, agent-heavy development, browser AI, quiet research, remote jobs, interrupted tasks and known unattended runs. Use scripted sessions for known boundary ground truth, and natural projects for ecological validity. Do not induce excessive work or record minors' screens privately by default. Research observation/check-ins are opt-in separate from production, optional consent and safe retention; no mandatory prompts in normal tracking. Use self-report, independently observed task context and reviewer judgment; none is perfect. No forced disclosure of secrets or private repo contents.

Label intervals for human engagement (yes/no/unknown), project association, development mode and policy eligibility (yes/no/uncertain). Label delegated allowance policy separately from observed human time. Reviewer rubric must distinguish ordinary routine work, genuine struggle, failed attempts, supervision and waiting; request clarification from ZRL. Two reviewers per sample blinded to tracker totals where practical, adjudicate disagreement, report agreement (e.g. Cohen's kappa and raw agreement; prevalence caveats). Preserve uncertainty and report sensitivity to ambiguous labels. Split by builder AND project/session, not random adjacent seconds, to avoid leakage. Training, validation, held-out test distinct; no threshold tuning on held-out test. Publish aggregate metrics with confidence intervals clustered by user/session. Do not infer causal benefits from observational correlations.

### 19.2 Compare on identical traces

| Arm | Description |
|---|---|
| A | Hackatime/WakaTime heartbeat baseline, actual pinned behavior |
| B | Exclude all agent-running time (negative control) |
| C | Count union of project + autonomous runtime (upper-bound baseline) |
| D | Kairos pinned engine; exact inputs/coverage matched where possible |
| E | Steer pinned engine; same traces and scope, document missing features |
| F | Tandem deterministic engagement/relevance rules, strict policy |
| G | F + attended-wait allowance if evaluated as separate policy |
| H | F + bounded delegated allowance (`delegated-v1`), comparison arm |
| H2 | F + diminishing evaluated delegation (`delegated-v2`), the proposal |
| I | F + temporal classifier / calibrated eligibility model (shadow) |

Pin competitor commit IDs and license obligations, use documented local fixtures/API; don't assume parity from README. Compare on intersection of supported sensors AND real default installations (report both), otherwise richer telemetry may masquerade as algorithm improvement. Measure ablation: heartbeat only; + agent lifecycle; + focus; + preview/research; + cross-tool evidence; + optional local prompt features. Cut signals with no measurable improvement or unacceptable privacy cost. If HackAI identified, add equivalent arm. Do not tune a formula simply to beat competitors on hours credited.

### 19.3 Metrics and go/no-go

`precision = true credited eligible seconds / all credited seconds`, `recall = true credited eligible seconds / all eligible seconds` for strict policy, computed on adjudicated known labels. Report unknown coverage separately, with optimistic/pessimistic bounds. Report false credit fraction during confirmed absence, false exclusion on quiet work, time-weighted MAE per session/project, signed bias, coverage, subgroup error and percent of projects requiring review. Use bootstrap confidence intervals clustered by participant. For allowance policy, compare against organizer-defined policy reference and report human-only overlap plus allowance separately in research, not a misleading claim of human-minute precision. Need minimum samples, especially rare false approvals; 95% point estimate with tiny sample not acceptable. Gate auto-eligibility only when validated precision/recall targets meet confidence and subgroup safeguards, not just an average. If disagreement on challenge high, report policy ambiguity, improve rubric or limit claims. No deployment of a statistical classifier simply because it improves in-sample accuracy.

Reviewer paired experiment: same project evidence and policy, randomized order/balanced reviewer allocation, standard baseline vs Tandem one-number summary + optional drill-down; measure time to decision, approved-hour error, percent needing expanded evidence and satisfaction. Avoid showing both versions of same project to same reviewer without controlling carryover. Target >=3x lower median seconds per accepted hour; report rejected cases and zero-approved separately to avoid dividing by zero. Program-owned review labels can be imported with approved agreement and user privacy, not by building Tandem submission UI. Publish evidence status calibration and correction process.

### 19.4 Critical research questions

1. What observable signals recover quiet reading without falsely crediting unattended runtime? Tune bridge/hold bounds using precision-recall, not assumed reading speed.
2. How much real developer work happens during agent execution? Report observed overlap and unknown, not blanket AI discount.
3. Does task linking improve review decisions over focus estimates? If not, simplify to cheaper state machine.
4. Is local prompt feature processing worth privacy/coverage tradeoff? If no lift, remove.
5. Does delegated allowance match organizer's intended unit? If not, keep strict canonical and show runtime privately. User retention cannot override bounty semantics.
6. Is automatic challenge inference achievable from minimized data? If not, state limits, preserve evidence, let programs apply project context. Do not invent a false definitive score.

## 20. Executable reference accounting experiment

The following small Python reference was actually executed for this document. It operates on already normalized and labeled one-second candidate observations, not real editor or harness telemetry. It demonstrates conservation and allowance allocation, **not accuracy at detecting human engagement or challenge**. Production uses interval sweeps with integer milliseconds, not a per-second dictionary. Reference input has one user, stable canonical projects/tasks, finite observations, and precomputed policy qualification. The reference is deliberately more conservative in ambiguous task/role cases; apply the same conservative choice in production unless a stronger explicit relation resolves ambiguity. Slots must be bracketed by direction and subsequent evaluation; the task's human support budget is limited to the bracket. For multi-turn tasks, production must preserve explicit subtask lineage and exclude unrelated gaps rather than treating a whole day as one task. The test model does not implement liveness, task linking, timestamps, signature verification, privacy, or the 24-hour horizon; those are separate acceptance gates. A `blocked` second represents an already resolved global exclusion (not a per-device lock). Known unattended opportunities are passed only to an approved delegation policy. No test below establishes that allowing them is correct.

Save this fenced code as `reference.py` and run `python reference.py` (standard library only):

```python
from collections import defaultdict
from dataclasses import dataclass
import random

@dataclass(frozen=True, order=True)
class Human:
    project: str
    task: str = ''
    role: str = 'other'  # direction, evaluation, other
    qualified: bool = True

@dataclass(frozen=True, order=True)
class Opportunity:
    project: str
    task: str
    lane: str = 'agent'  # waiting or agent

# Input: already normalized, source-validated one-second observations.
# No raw events, evidence interpretation, or clock trust are implemented here.
def compute(human, opportunities, closed, blocked=(), policy='strict', day=86400):
    if policy not in {'strict','attended','delegated'}: raise ValueError(policy)
    ledger, support, slots = {}, defaultdict(list), defaultdict(list)
    blocked = set(blocked)  # e.g. pause, unrelated, or unresolved scope
    for s, observations in sorted(human.items()):
        observations = set(observations)
        if s in blocked or len({o.project for o in observations}) != 1: continue
        q = {o for o in observations if o.qualified}
        if not q: continue
        project = next(iter(q)).project
        ledger[s] = (project, 'human')
        # Ambiguous task or role: keep human credit, don't fund an allowance.
        if len(q)==1 and len(observations)==1:
            o = next(iter(q))
            if o.task: support[(project,o.task)].append((s,o.role))
    if policy=='strict': return ledger
    for s, observations in sorted(opportunities.items()):
        if s in human or s in blocked: continue  # even unqualified human occupancy
        obs = set(observations)
        if len(obs)!=1: continue  # no arbitrary cross-task tie-break
        o = next(iter(obs))
        if o.lane not in {'waiting','agent'}: raise ValueError(o.lane)
        if o.lane=='agent' and policy!='delegated': continue
        if (o.project,o.task) in closed:
            slots[(o.project,o.task)].append((s,o.lane))
    proposed = []
    for key, vals in sorted(slots.items()):
        hv = support[key]
        p = [s for s,r in hv if r=='direction']
        r = [s for s,r in hv if r=='evaluation']
        if not p or not r: continue
        # Conservative reference: only slots bracketed by direction and evaluation.
        vals = [(s,l) for s,l in vals if min(p)<s<max(r)]
        if not vals: continue
        # Support must be local to this bracket; each role is disjoint.
        hv = [(s,role) for s,role in hv if min(p)<=s<=max(r)]
        budget = min(len(hv)//4, 2*min(sum(role=='direction' for s,role in hv),
                     sum(role=='evaluation' for s,role in hv)), 600)
        for lane, rate in [('waiting',2),('agent',4)]:
            seconds = [s for s,l in vals if l==lane]
            n = min(budget, len(seconds)//rate)
            proposed += [(s,key[0],lane) for s in seconds[:n]]
            budget -= n
    day_used=defaultdict(int)
    for s,project,lane in sorted(proposed):
        assert s not in ledger
        if day_used[s//day] < 1800:
            ledger[s]=(project,lane); day_used[s//day]+=1
    return ledger

def span(start,end,item): return {s:[item] for s in range(start,end)}
def count(ledger,p=None,kind=None):
    return sum((p is None or v[0]==p) and (kind is None or v[1]==kind) for v in ledger.values())
def fixtures():
    key=('A','x'); D=Human('A','x','direction'); R=Human('A','x','evaluation'); A=Opportunity('A','x')
    h=span(0,900,D)|span(2700,3600,R); a=span(900,2700,A)
    closed={key}
    checks=[]
    def check(name,cond):
        assert cond,name
        checks.append(name)
    strict=compute(h,a,closed); alt=compute(h,a,closed,policy='delegated')
    check('manual/strict human 1800s',count(strict)==1800)
    check('balanced allowance 450s',count(alt)==2250)
    check('unclosed task gives no allowance',count(compute(h,a,set(),policy='delegated'))==1800)
    check('attended policy excludes agent-only allowance',count(compute(h,a,closed,policy='attended'))==1800)
    check('parallel identical opportunities deduplicate',compute(h,{s:v*3 for s,v in a.items()},closed,policy='delegated')==alt)
    check('duplicate human observations deduplicate',compute({s:v*3 for s,v in h.items()},a,closed,policy='delegated')==alt)
    check('all concurrent agent work creates no allowance',count(compute(h,{s:[A] for s in h},closed,policy='delegated'))==1800)
    b=span(900,2700,Human('B'))
    check('cross-project human priority',count(compute(h|b,a,closed,policy='delegated'),'A')==1800)
    check('unqualified human still blocks allowance',count(compute(h|span(900,2700,Human('B',qualified=False)),a,closed,policy='delegated'))==1800)
    check('explicit block prevents allowance',count(compute(h,a,closed,blocked=a,policy='delegated'))==1800)
    check('conflicting project human evidence uncredited',count(compute({0:[D,Human('B')]},{},closed))==0)
    check('same project ambiguous task retains human time',count(compute({0:[D,Human('A','y')]},{},closed))==1)
    check('ambiguous opportunities uncredited',count(compute(h,{s:[A,Opportunity('B','y')] for s in a},closed,policy='delegated'))==1800)
    check('no evaluation means no allowance',count(compute(span(0,900,D),a,closed,policy='delegated'))==900)
    check('unrelated human support cannot fund task',count(compute(span(0,900,Human('A','y','direction'))|span(2700,3600,R),a,closed,policy='delegated'))==1800)
    w=span(900,2700,Opportunity('A','x','waiting'))
    check('attended allowance bounded',count(compute(h,w,closed,policy='attended'))==2250)
    check('date slices conserve pinned total',sum(sum(lo<=s<hi for s in alt) for lo,hi in [(0,1800),(1800,3600)])==len(alt))
    check('arrival order independent',compute(dict(reversed(list(h.items()))),dict(reversed(list(a.items()))),closed,policy='delegated')==alt)
    big_h=span(0,3600,D)|span(14400,18000,R); big_a=span(3600,14400,A)
    check('task cap 600s',count(compute(big_h,big_a,closed,policy='delegated'),kind='agent')==600)
    overnight_h=span(0,600,D)|span(29400,29520,R); overnight_a=span(600,29400,A)
    check('overnight allowance only 180s',count(compute(overnight_h,overnight_a,closed,policy='delegated'),kind='agent')==180)
    check('slots outside direction/evaluation excluded',count(compute(h,span(4000,6000,A),closed,policy='delegated'))==1800)
    # Four independent tasks in one UTC day; each could receive 600s.
    hh={}; aa={}; cc=set()
    for i in range(4):
        k=str(i); start=i*10000; cc.add(('A',k))
        hh.update(span(start,start+1200,Human('A',k,'direction')))
        aa.update(span(start+1200,start+3600,Opportunity('A',k)))
        hh.update(span(start+3600,start+4800,Human('A',k,'evaluation')))
    check('daily cap 1800s',count(compute(hh,aa,cc,policy='delegated'),kind='agent')==1800)
    # Synthetic random cases prove accounting invariants, not sensor accuracy.
    rng=random.Random(42)
    for _ in range(1000):
        rh={}; ra={}; rb=set()
        for s in range(100):
            if rng.random()<.4: rh[s]=[Human(rng.choice('AB'),'x',rng.choice(['direction','evaluation','other']),rng.random()<.8)]
            if rng.random()<.6: ra[s]=[Opportunity(rng.choice('AB'),'x',rng.choice(['waiting','agent']))]
            if rng.random()<.1: rb.add(s)
        base=compute(rh,ra,{('A','x'),('B','x')},rb)
        res=compute(rh,ra,{('A','x'),('B','x')},rb,'delegated')
        assert set(base)<=set(res) and len(res)<=100 and not (set(res)&rb)
        assert all(s in ra and s not in rh for s,v in res.items() if v[1]!='human')
        assert len(res)-len(base)<=len(base)//4
    print(f'{len(checks)} named assertions passed; 1000 randomized invariant cases passed (seed 42).')
    for name in checks: print('PASS',name)
if __name__=='__main__': fixtures()
```

Actual execution result:

```text
22 named assertions passed; 1000 randomized invariant cases passed (seed 42).
PASS manual/strict human 1800s
PASS balanced allowance 450s
PASS unclosed task gives no allowance
PASS attended policy excludes agent-only allowance
PASS parallel identical opportunities deduplicate
PASS duplicate human observations deduplicate
PASS all concurrent agent work creates no allowance
PASS cross-project human priority
PASS unqualified human still blocks allowance
PASS explicit block prevents allowance
PASS conflicting project human evidence uncredited
PASS same project ambiguous task retains human time
PASS ambiguous opportunities uncredited
PASS no evaluation means no allowance
PASS unrelated human support cannot fund task
PASS attended allowance bounded
PASS date slices conserve pinned total
PASS arrival order independent
PASS task cap 600s
PASS overnight allowance only 180s
PASS slots outside direction/evaluation excluded
PASS daily cap 1800s
```

This proves that the simplified allocator passed these test fixtures and 1,000 seeded randomized invariant checks; it does not prove real-world productive-struggle measurement, attacker resistance, production correctness or organizer acceptance. Additional property tests must cover interval boundary clipping, day caps, mapping versions, late event corrections, unsupported sources and clock ambiguity at millisecond resolution. Cross-check sweep engine against this slow reference on generated small traces. For task splitting, assert disjoint support and the sum allowance <= floor(global qualifying human support / 4); also test the residual fixed-cap splitting incentive rather than pretending that this bound eliminates all abuse.

## 21. Acceptance test catalog

All entries below are required proposed tests unless marked P1. Only the narrow reference assertions above were run for this document. A real implementation must log pass/fail, commit ID, environment, fixtures and observed values. Tests are not counted as passed merely because specified.

| ID | Test | Required result |
|---|---|---|
| A01 | Fresh Windows non-admin install | Existing editor/harness detected, no elevation for core, config backup |
| A02 | macOS Intel/ARM install | Signed/notarized release path, optional permissions respected |
| A03 | Linux X11/Wayland | Accurate supported activity; unsupported focus explicit |
| A04 | Five-minute ordinary session | Appears automatically, no artificial minimum session |
| A05 | Offline six-hour work | Sync preserves event order semantics, no duplicate credit |
| A06 | Laptop suspend/resume | No invented sleep time, correct boot/monotonic boundary |
| A07 | DST/timezone change | UTC elapsed duration unchanged |
| A08 | Wall clock jumps backward | Quarantine ambiguous timestamps, never negative duration |
| A09 | Five projects interleaved | Correct assignment, no simultaneous credit |
| A10 | Same project on two devices | Union, not addition |
| A11 | Different projects on two devices | Resolve strong evidence or mark conflict |
| A12 | Renamed folder, same repo | Stable project ID, aliases effective-dated |
| A13 | Unrelated repos same name | Not merged automatically |
| A14 | Monorepo subprojects | Explicit mapping and no overlap |
| A15 | WakaTime single/bulk | Actual supported clients accept response; durable ack |
| A16 | Coexistence | Original Hackatime data continues, no synthesized heartbeats forwarded |
| A17 | Uninstall | Removes only Tandem changes, existing config preserved |
| A18 | AI-generated file edits | Not automatically attributed to human |
| A19 | Agent runs, user codes same project | Supported human time fully counted; agent overlap retained |
| A20 | Agent runs, user codes other project | B human time, A runtime; no duplicate allowance |
| A21 | Parallel/subagents | Agent wall union and separate runtime diagnostics |
| A22 | Agent waiting for permission | Not active execution; human decision if observed |
| A23 | Agent disappears/crashes | Close finite liveness, uncertain tail |
| A24 | Known unattended overnight | Strict human credit zero during absence; agent runtime preserved |
| A25 | Agent started, never reviewed | No task allowance |
| A26 | Quiet reading 60 s | Inferred if corroborated; no mandatory input |
| A27 | 40-min silent gap then commit | No blanket retroactive credit |
| A28 | Long silent reasoning | Unknown beyond bound, not fraud; assess recall |
| A29 | Browser AI outside integration | Unknown attribution; no claim of full coverage |
| A30 | Game preview debugging | Recognized with no unit tests or large code diff |
| A31 | Failure without fix | Legitimate evidenced investigation not automatically excluded |
| A32 | Successful first attempt | No requirement to fail |
| A33 | Short decisive prompt | No arbitrary length penalty |
| A34 | Dictation / assistive input | No behavioral biometric fraud flag |
| A35 | Generic repeated prompts | No standalone extra credit; supported actual work remains |
| A36 | Artificial prompt verbosity | No proportional credit from words/tokens |
| A37 | Simulated input / automated writes | No claim that activity alone proves challenge; evaluate false positives |
| A38 | Slower agent, same task | Allowance bounded; strict unchanged; measure residual incentive |
| A39 | Task split/duplicate runs | Unique human support; global cap, no duplicated budget |
| A40 | Task over midnight | Query slicing doesn't reset per-task or day cap |
| A41 | Late evaluation | Shadow allowance becomes eligible only after closed valid task |
| A42 | Late competing human data | Recompute and supersede prior provisional allowance |
| A43 | Idempotent event duplicates | Stable totals, digest mismatches flagged |
| A44 | Out-of-order event arrivals | Same revision inputs produce same output |
| A45 | Backfill beyond retention | Clear limit/coverage, no invented time |
| A46 | Malicious raw prompt field | Rejected/sanitized; absent in server/collector logs |
| A47 | Absolute paths / secrets | Packet inspection verifies minimization; documented legacy exception |
| A48 | Browser permission | Only approved origins, no global URL history |
| A49 | Pause / project exclusion | No subsequent capture/upload, local queued excluded data purged |
| A50 | OAuth scope and PKCE | Exact redirect, no cross-user or cross-project data access |
| A51 | Program integration | Program retrieves one total and policy; no Tandem submission required |
| A52 | Measurement pinning | Stable total under later recompute, supersession visible |
| A53 | Revoked grant / deletion | Access denied immediately, expired evidence distinct from fraud |
| A54 | Unauthorized audit request | Denied and logged; no evidence via guessed ID |
| A55 | Sample selection | Reproducible, includes random representative windows, no claim of exhaustive proof |
| A56 | Webhook duplicate/replay/SSRF | Signature, dedupe, private network denied |
| A57 | Public profile | No exact activity timestamps, email, private repo or device metadata |
| A58 | SSE reconnect / burst | No cross-user data leak, current revision visible |
| A59 | Worker crash | Atomic old/new revision, no partially double-counted ledger |
| A60 | DB restore | Deletion tombstones reapplied, references consistent |
| A61 | 1x/2x/4x load | Measured performance and cost envelope documented |
| A62 | Low-spec resource budget | Real RSS/CPU/latency/battery benchmark |
| A63 | Statistical validation | Held-out metrics and confidence intervals, all baselines compared |
| A64 | Reviewer paired study | Less review time with no unacceptable accuracy loss |
| A65 | License release | AGPL source, notices, build instructions and dependency inventory |
| A66 | Organizer acceptance | All 11 requirements and 1,000 weighted projects externally confirmed |
| A67 | `delegated-v2` worked examples | Section 9.7 table reproduced exactly |
| A68 | Task cap | Delegated credit never above three times the task's human time; unrelated human time funds nothing |
| A69 | Rolling window | At most 150 delegated minutes per rolling 24 h across projects, tasks and prompts; no reset at midnight |
| A70 | Parallel agents | Elapsed time once; human time never also delegated |
| A71 | Abandoned and stale runs | No evaluation, or one more than 24 h after the run: no delegated credit |
| A72 | Progress | A failed experiment qualifies; a run with no development operation does not |
| A73 | Repetition | Repeated operations with no edit between them earn nothing; reruns after edits count |
| A74 | Shadow isolation | `delegated-v2` totals never reach programs, SDKs or public profiles before approval |

## 22. Implementation roadmap — optimize for the race

### Phase 0: Policy and interface agreement (parallel, not a development blocker for basic tracking)

Ask ZRL/Hack Club for: (1) exact definition of productive struggle, routine work, supervised waiting and explicitly unattended allowance; (2) whether a weighted development-time convention is acceptable or literal human time mandatory; (3) evidence threshold/acceptable precision and recall, including unsupported tools; (4) Unified Projects DB weighted-project calculation, API access and who verifies count; (5) approved identity integration and youth public-profile requirements; (6) anonymized historic review labels and independent pilot reviewers; (7) cost accounting scope. Don't wait to implement passive infrastructure, but don't claim bounty compliance before policy and evidence are resolved.

### Phase 1: Ship foundation

P0 deliverables: repo/license, auth, Rust/Postgres service, Rust collector local queue, WakaTime compatibility, cross-platform installers, project mapping, first dashboard and API/OpenAPI. Native strict baseline with conventional metadata and coverage distinction, no fake verified hours. TypeScript SDK and a minimal program integration demo. Recruit 20–30 pilot builders; measure installation, five-minute sessions, resource use. Exit: A01–A17, A43–A49, A50–A51 applicable tests pass on real devices; basic events visible and coexistence works. Don't spend weeks on branding or elaborate review dashboards.

### Phase 2: Agent-aware core

Implement Claude Code/Codex/Cursor adapters by actual usage priority, schema fixtures, lifecycle liveness, human/agent separation, concurrent and unattended analytics, focus/idle, preview/browser coverage as needed. Deterministic interval engine and reference differential tests. Exit: A18–A37 plus offline/clock and low-spec gates pass; known absence not credited under strict rules; agent time preserved. Start public docs and third-party adapter template. If unsupported browser usage dominates, promote browser adapters immediately.

### Phase 3: Improve credit quality

Task linking, local optional text features, mode evidence, strict vs attended/delegation shadow variants, anonymized calibration and paired reviewer experiment. Integrate exact API time policies and compact evidence status, measurements and authorized audit. Exit: accounting property tests and A38–A42, A52–A55 pass; held-out evaluation against pinned competitors; organizer approval before enabling alternative policy. Cut expensive signals that don't improve recall/precision. No need to build a submission interface. Statistical model optional; use deterministic production policy until validated.

### Phase 4: Program and adoption release

Python/Ruby SDK if programs need it, webhooks, compatibility examples, approved Hack Club identity, program pilot, docs, signed release, privacy/security review, ops/load tests and actual cost. Track official project association via approved integration, never self-declare weighted count. Exit: A56–A66 and full acceptance matrix evidence. Keep feedback channels for tracking corrections and privacy complaints. Grow adoption through opt-in coexistence, straightforward integration, voluntary personal analytics and community contributors. Never manufacture projects, duplicate hours or pressure users to work excessive hours.

### 22.1 Kill criteria and prioritization

- If a sensor is intrusive, incompatible or expensive and no measured accuracy lift, remove it or make optional.
- If task grouping is unreliable, use simpler engagement rules and expose coverage, not invented causal narratives.
- If allowance not approved or harms incentives/precision, keep strict canonical; still retain all agent runtime and improve inference for real supervised work.
- If a machine-learning model fails held-out calibration, keep deterministic rules and improve dataset/rubric. Don't block adoption on an unproven model.
- If API compatibility cannot preserve semantics, use native SDK and migration instructions instead of misleading drop-in claims.
- If reviewers find audit view overwhelming, reduce default to one total and top reason; evidence detail should be progressive.
- If load exceeds $500, reduce optional telemetry and retention first; never claim cost compliance from a spreadsheet alone.

## 23. Explicit remaining blockers, risks and decisions

| Item | Status / owner |
|---|---|
| Delegated execution accepted as creditable | **Open policy blocker**; ZRL/Hack Club. Put `delegated-v2` (section 9.7) to ZRL for approval. `strict-v1` stays published until agreed. The rates are design choices, not source-derived requirements. |
| Relative difficulty from metadata | **Unsolved inference problem**; no guarantee. Empirical calibration and agreed rubric necessary. |
| Exact current code/coverage of every competitor | Partial documentary comparison only; pin and benchmark; exact HackAI repository missing. |
| Weighted projects and official link/write access | Organizer confirmation required; public Ships API read access is not proof of acceptance authority. |
| Identity and legal/privacy requirements | Organizer approval and qualified review needed, especially minors and public defaults. |
| Actual resource usage, cost and accuracy | Not yet measured on real deployment; budgets and targets proposed. |
| All integrations and platform permissions | Version-dependent, test matrix required; no assumption of full browser/Wayland or remote coverage. |
| Local client authenticity | Fundamentally limited on owner-controlled device; signatures don't prove human effort. |
| Stack (decided 30 November 2026): Rust critical path, SvelteKit in the current Tandem design. Other product decisions made without explicit user selection | PostgreSQL/SQLite, one canonical strict default, experimental 25%/50% allowance and caps, retention, UI privacy and SDK scopes. Review before implementation. |

## 24. Final implementation contract

Tandem must deliver the simplicity of Hackatime externally while collecting richer, privacy-minimized data internally. The product records observed human and autonomous agent activity independently; counts legitimate concurrent human work; reconstructs bounded reading, research, testing and evaluation; links meaningful development episodes; conserves elapsed time across devices, tasks and projects; and publishes a single canonical policy-defined total through a developer-friendly API. It records unattended AI work even when not creditable under a human-only policy. If the organizer approves delegation recognition, a conservative task-linked allowance can be enabled through a versioned metric definition. Evidence is inspectable on demand without requiring Tandem to own submissions or rewards. The most important deliverable is a verified, understandable estimator with broad adoption, not an elaborate claim of perfect automated difficulty detection.

**Definition of done:** a normal builder installs once and never touches a timer; a program integrates with one OAuth flow and an SDK call; a reviewer normally sees one credible number and can inspect its basis if needed; an operator can afford the measured load; Hack Club confirms the policy and every bounty requirement with 1,000 weighted projects. Until those gates are met, the specification is a proposal, not proof of victory.

---

# Appendix A — Sources and verification boundaries

Primary references checked in this revision where explicitly noted; official tool documentation below provides starting points for version-pinned integration testing, not a guarantee of API support on all releases. The user's supplied bounty text and latest product decisions are the controlling requirements. Earlier local Tangle v2.0 was inspected as the predecessor; incompatible submission/review workflow and naming were removed. This revision is a replacement, not an additive patch. Links are provided for implementation agents and future verification.

| ID | Reference | Use |
|---|---|---|
| S1 | [Hackatime documentation](https://hackatime.hackclub.com/docs) | Editor compatibility, configuration, API reference; checked |
| S2 | [Hackatime quick start](https://hackatime.hackclub.com/docs/getting-started/quick-start) and [WakaTime API](https://wakatime.com/developers) | Heartbeat endpoint and metadata; checked |
| S3 | [Hackatime OAuth](https://hackatime.hackclub.com/docs/oauth/oauth-apps) | Authorization, project/hours/latest heartbeat; checked; no documented full stream inferred |
| S4 | [Kairos repository](https://github.com/hackclub/kairos) and [product site](https://kairos.hackclub.com/) | Focus, privacy, compatible read API, simulator; checked README/site, no complete pinned engine benchmark |
| S5 | [Steer repository](https://github.com/EwoudVV/steer) | Capped gaps, optional calibration check-ins, program/review integration; checked README; source revisions must be pinned for benchmark |
| S6 | [Tally](https://vaultless.dev/p/tally/) | Pre-alpha decision-based proposal; checked, not verified production functionality |
| S7 | [Hackatime-SP](https://github.com/Xrime/Hackatime-SP) | Publicly described passive AI telemetry; checked description, not full algorithm audit |
| S8 | [Claude Code hook docs](https://code.claude.com/docs/en/hooks) | Integration reference; version test required |
| S9 | [Codex app-server docs](https://developers.openai.com/codex/app-server/) | Thread/turn/item events; version test required |
| S10 | [Cursor hooks](https://cursor.com/docs/hooks) | Agent hook integration; version test required |
| S11 | [Gemini CLI hooks](https://geminicli.com/docs/hooks/reference/) | Hook lifecycle reference; version test required |
| S12 | [OpenCode plugins](https://opencode.ai/docs/plugins/) | Plugin event reference; version test required |
| S13 | [OpenTelemetry GenAI conventions](https://opentelemetry.io/docs/specs/semconv/gen-ai/) | Content minimization and telemetry vocabulary; implementation reference |
| S14 | [WakaTime CLI usage: API URLs](https://github.com/wakatime/wakatime-cli/blob/develop/USAGE.md#api-urls-section) | Matching multi-endpoint heartbeat delivery; checked, test exact CLI versions and local sanitization |
| S15 | [OAuth 2.0 Security Best Current Practice, RFC 9700](https://www.rfc-editor.org/rfc/rfc9700.html) | OAuth security reference |
| S16 | [GNU AGPLv3](https://www.gnu.org/licenses/agpl-3.0.html) | License text, review dependency obligations |
| S17 | [RFC 9457](https://www.rfc-editor.org/rfc/rfc9457.html) | Standard HTTP problem details |
| S18 | [ICO Children's Code](https://ico.org.uk/for-organisations/uk-gdpr-guidance-and-resources/childrens-information/childrens-code-guidance-and-resources/age-appropriate-design-a-code-of-practice-for-online-services/) | Youth privacy design reference; jurisdiction-specific advice needed |
| S19 | [OWASP API Security](https://owasp.org/www-project-api-security/) | Authorization and API threat testing |
| S20 | [Ships API docs](https://api.ships.hackclub.com/docs) and [Ships repository](https://github.com/hackclub/ships) | Public project data/YSWS ecosystem; checked; no assumption of write access or weighted-project formula |

**Research limitations:** Public pages can evolve; a current full source-code audit of competing algorithms was not completed. HackAI remains unidentified. No real device data, organizer-private review labels or deployed Tandem code was inspected. Only the synthetic reference allocator in Section 20 was executed. All accuracy, compatibility, resource, retention, cost and adoption targets require real verification. No third-party source is claimed to endorse the proposed delegation allowance.

# Appendix B — Organizer question draft

> We're building Tandem, passive time tracking for building with AI. Our proposed definition of an hour is time spent meaningfully developing a project through direct human work and qualifying human-directed AI execution. Direct work, including research, testing and supervision while an agent runs, counts in full. A delegated run would count only when the builder directed it and later evaluated it: 100% for the first hour of delegated execution in a rolling 24 hours, 50% for the next two hours, 25% for two more, then nothing, and never more than three times the builder's own time on that task. Abandoned runs and repeated no-op loops count for nothing, and parallel agents count once. For example, 1 h of your own work plus 2 h of evaluated agent work would be 2 h 30 m. 5 minutes followed by an abandoned 8 h run would be 5 minutes.
>
> Does delegated execution like this count towards productive-struggle hours? If so, would you change the rates or caps? If not, we'd count human effort only and show agent runtime separately. We'd also like to know what separates routine implementation from productive struggle, whether we can test against anonymised past reviewer decisions, how weighted projects are counted in the Unified Projects DB, and which identity, API and public-profile defaults are acceptable.

This is a draft for the user to send, not a message that has been sent.

**End of Tandem PRD/TRD v3.0.**
