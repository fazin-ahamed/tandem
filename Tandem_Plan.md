# Tandem

## Product, engineering, and bounty execution plan

> **Superseded for scope and accounting (30 November 2026).** [PRD/TRD v3.1](Tandem_PRD_TRD.md) replaces this plan where they differ: Tandem has no submissions, reviewers or credit approval of its own, and the credit rates in section 9.1 (100% human, 50% AI-directed, 10% unattended) are replaced by `strict-v1` today and the proposed `delegated-v2` model (PRD section 9.7). Progress: [v3 build record](docs/v3-build.md).

**Decision draft · 20 November 2026**  
**Audience** Builders, maintainers, Hack Club program owners, reviewers, and privacy leads  
**First action** Run the first two weeks in §12 and use the evidence to decide which parts of the design earn a production build.

Tandem is a free, open-source project tracker for people building with AI. Install it once, work in the tools you already use, and see where your time went. Keep detailed activity on your computer. When you submit a project, choose exactly which periods and supporting artifacts reviewers can inspect.

Tandem passively records sparse project observations and constructs a time ledger with at most one human project per instant. On submission, the server freezes the claimed periods and selects random and low-coverage windows. The builder sees the selected evidence fields before granting access. Reviewers evaluate the time alongside project progress and device, provider, or builder context.

**Implementation order** Use Part V of the v2 PRD/TRD where earlier decisions conflict. Start with the local recorder and reconciler, then verify the capture signals and whether sampling improves reviewer decisions. The proof of concept uses Python and SQLite to test the wire formats and timing policy on one machine. The current build packages the recorder for desktop and runs a Go and PostgreSQL service. Use measured performance on older Windows devices to decide whether the recorder needs a Rust port. [Current release evidence](ROADMAP.md) V2 PRD/TRD (not included in this repository) · [Run the local proof of concept](poc/README.md)

**Credit policy revision** Daily tracking measures human time in elapsed seconds. The proposed program policy gives full credit to human-led work and lower rates to AI-directed work and eligible unattended execution. The review proof of concept currently approves elapsed ranges. Weighted program credit and the extra signal types below are design work.

### Decision summary

| Decision | Proposal |
|---|---|
| Core experience | A private, live project dashboard with a week view, a project history, and one optional place to record a lesson or next step |
| Initial platforms | Windows, macOS, and Linux desktops and laptops, with VS Code and a local WakaTime-compatible bridge for broader editor coverage |
| Initial AI support | Claude Code and Cursor first. Validate Codex CLI in the same spike, then Gemini CLI and OpenCode. Give browser and unsupported harness users the same personal tracker and a reviewed disclosure path |
| Data boundary | Minimized activity on the device, private coarse summaries online, separate consent for submitted timing and artifacts |
| Program workflow | Human decisions at launch, a versioned work-type credit policy, evidence-scoped review, written reasons, and appeal |
| Bounty goal | Organizer-confirmed qualification on all eleven requirements and an authoritative total of 1,000 weighted projects |
| Early decision gate | Compare sampled review with inspection of the full minimized timeline. Continue only when it saves reviewer time at acceptable accuracy |

### Find a section

[Current to-do](TODO.md) · [Delivery roadmap](ROADMAP.md)

[Requirements](#1-what-counts-as-working) · [Tracking mechanism](#2-passive-tracking-and-audit) · [Architecture](#3-system-and-data-flow) · [Time math](#4-passive-tracking-and-time-math) · [Audit and disclosure](#5-sampling-and-selective-disclosure) · [Compatibility](#6-integrations-installation-and-compatibility) · [Privacy](#7-privacy-youth-safety-and-operational-trust) · [Interface](#8-product-and-design-direction) · [Review policy](#9-reviewer-policy-fairness-and-decisions) · [Pilot](#10-research-and-release-gates) · [Costs](#11-capacity-and-cost) · [First sprint](#12-delivery-roadmap-and-first-sprint) · [Qualification](#13-organizer-agreement-and-1000-weighted-projects)

## 1. What counts as working

### 1.1 The user promise

- **Five minutes before school.** A builder opens an already connected project, edits or tests for five minutes, and can see the session without touching a timer. The dashboard indicates when recent seconds are provisional.
- **A long AI-assisted session.** One agent runs for forty minutes while a builder debugs for twenty and reads for ten. Tandem shows the builder's supported or uncertain time according to its evidence and shows observed agent work separately.
- **Five projects in an afternoon.** A normal workspace switch moves attribution with the next observations. Across machines, ambiguous same-block allocations stay visible as unresolved and the central total stays conservative.
- **A project worth coming back to.** A builder can see their week, mark what they shipped, revisit a private note, and know where to resume. The experience works without a prize, streak, or public activity feed.
- **A fair submission.** A builder can see the exact recipients, time scope, field categories, expiration, and links before sharing. Reviewers can disagree with eligibility, leave reasons, and ask a targeted question without gaining access to the rest of the account.

### 1.2 Accounting and evidence vocabulary

| Term | Meaning |
|---|---|
| Tracked time | Estimated human-associated project seconds, including some uncertain estimates. Agent-only time and unallocated collisions are separate |
| Supported time | Subset of tracked seconds with enough observations to support human involvement under the timing policy. A reviewer decides program eligibility |
| Needs context | Tracked seconds with sparse, ambiguous, or conflicting evidence within a project. A separate unallocated bucket holds unresolved project or device conflicts |
| Agent only observed | Known agent activity with no concurrent supported estimate for the person. Concurrent agent work can be shown as an overlay |
| Submitted time | Selected, frozen claim seconds with consent and a policy version |
| Approved human time | Actual submitted seconds a reviewer accepts as eligible human work. Approved ranges are exclusive across projects |
| Approved unattended execution | Verified project-run seconds the program accepts for delegated execution credit |
| Program credit | The sum of approved human work and eligible unattended execution, each weighted by work type under the frozen program policy |
| Coverage | What connected sources can report, their health, and what may be missing |
| Review window | A clipped period within a frozen submission that the server selects for inspection |
| Artifact | User-selected external evidence, such as a public CI run, release, issue, design revision, or existing journal |
| Weighted project | Organizer-defined unit counted by the Unified Projects DB. The counting rule and source of truth require confirmation |

Keep elapsed time, evidence coverage, work type and program disposition distinct. Work type describes what the builder did and which parts were delegated. Coverage describes what the connected sources could observe. A private tracker’s totals are useful on projects the builder keeps private.

The bounty reports 27,600 approvals out of 123,400 submitted Stardance hours, about 22.4%. The organizer identifies several causes, including challenge and inadequate AI disclosure. These numbers describe the prior review outcome across a program. Use representative, separately consented cases to evaluate the new workflow.

### 1.3 Requirement-to-evidence map

| # | Bounty requirement | Proposed delivery | Evidence required to claim it |
|---:|---|---|---|
| 1 | AGPLv3 | GNU AGPLv3-only for Tandem-owned client, adapters, web, API, and associated deployment source, subject to dependency review | Public corresponding source for released systems, network source link, build/self-host reproduction, dependency and notice review |
| 2 | Accurate productive-struggle time | Bounded project-time reconstruction, reviewer judgment of the builder’s contribution, and versioned credit weights | Consented reference sessions, adjudicated submissions, timing and credit error by work type and cohort |
| 3 | Value without rewards | Private week, project history, milestones, and optional next step | Four-week cohort with no incentive tied to tracking or repeated use |
| 4 | Passive | Local integrations, automatic project attribution, offline queue, quiet recovery | Five-minute, flow, switch, sleep, and outage scripts on each launch OS |
| 5 | Central accounts, public-default profiles, projects, Git, live stats | Central private workspace with a public pseudonymous profile shell where approved, GitHub linking, SSE updates | End-to-end flows, logged-out profile field checks, authenticated freshness test |
| 6 | Privacy friendly | On-device field filtering, scoped grants, exact outbound preview, export and deletion | Wire and disk inspection, teen usability tests, public field audit, deletion and backup drill |
| 7 | Broad AI support and extensibility | Versioned adapter SDK, popular integrations, honest unknown/manual path | Published OS/version/mode matrix, third-party adapter conformance example, usage coverage in pilot |
| 8 | Windows, macOS, Linux, low spec | One unprivileged local helper with native release packaging and editor integrations | Signed/verified installs as applicable, real old Windows hardware, Intel and Apple Silicon, X11 and Wayland |
| 9 | Trustworthy submitted hours | Exclusive accounting, published rubric, random audit, scoped integrity signals, appeals | Representative review study, approved versus rejected minutes, disparity and correction rates, documented uncertainty |
| 10 | External audit | Scoped review timeline, reproducible timing checks, qualified external reviewers | Reviewer completes a timed audit under a scoped account, with access, revocation, and recorded reasons |
| 11 | At or below $500/month | Go modular monolith, PostgreSQL, summary batches, bounded evidence, no model inference in the service | Production-shaped replay, measured storage and traffic, provider-region quote and steady-state bill evidence |
| Win | First qualifying system at 1,000 weighted projects | Organizer-verified import or integration, deduped progress, signed-off qualification packet | Organizer-confirmed weighted total and official acceptance date |

## 2. Passive tracking and audit

Editor heartbeats and supported AI hooks provide the base observations. Optional project-scoped input or test events help distinguish human activity from an unattended agent and recover time that an editor heartbeat misses. A private timeline shows what each source observed. A human intervention or an external event can add context. Producing more events cannot increase the wall-time ceiling.

| Input | What it tells Tandem |
|---|---|
| Editor heartbeat | A project was observed at a point in time. Two compatible points can bound a tracked estimate |
| AI hook | The harness reported a turn start, an explicit interaction, or a stop. Origin and missing events remain visible |
| Optional project input | A supported editor reported an explicit interaction. Two compatible points can corroborate a bounded span |
| Project state | A test or build was observed. It can explain progress without adding time |
| Provider evidence | Git, CI, or a deployment service observed a specific event. Distinguish service timestamps from member-authored dates |
| Builder evidence | A scoped note or published project log explains work people and tools may not have seen |

RECAP already captures and replays AI-assisted development sessions. Its evaluation involved 41 students. Tandem's testable contribution is whether reviewers can judge comparable claims faster using a bounded ledger, frozen random selection, and independent project evidence, while collecting less sensitive data. [RECAP](https://aclanthology.org/2026.acl-demo.68/) · [ActivityWatch](https://docs.activitywatch.net/en/latest/faq.html)

An example starts with five minutes of editing. The agent then runs for nine minutes. The builder independently investigates a failing test for four of those minutes. The ledger can show nine tracked minutes and five minutes of agent activity without human support if the relevant observations support those ranges. A later test result can corroborate the investigation. It creates no elapsed time.

Proof of timing consistency, automation, and a paper's findings have different scopes. A modified local client can send misleading observations. External evidence and reviewer calibration help evaluate selected periods. Challenge and the builder's reasoning remain program judgments.

## 3. System and data flow

```mermaid
flowchart LR
    subgraph Device["Builder device"]
        Sources["Editor, harness and developer-tool integrations"]
        Local["Local allowlist, queue and time reconciliation"]
        Store["Private observations and evidence references"]
        Sources --> Local
        Local --> Store
    end
    subgraph Server["Tandem service"]
        Sync["Authenticated summary sync and interval reconciliation"]
        Stats["Private stats, SSE and project mapping"]
        Review["Frozen submissions, sampled evidence and review decisions"]
        Public["Public profile allowlist"]
        Sync --> Stats
        Stats --> Public
    end
    Local -->|Private interval summaries and source coverage| Sync
    Store -->|Member consents to evidence from sampled windows| Review
    Git["Git, CI or other program-approved provider evidence"] --> Review
    Review --> Reviewer["Authorized program reviewer"]
```

### 3.1 Desktop helper and integrations

- Run as the current user. Bundle one Rust helper and local SQLite. Retain the PRD's Go API and PostgreSQL. Test both startup and memory budgets before widening installation. A scheduled flush and optional tray affordance can use the same helper.
- Implement an editor integration that reports documented focus and activity categories. Consume origin signals only where documented. Editor change notifications, including changes caused by an agent, stay origin-unknown when the source cannot distinguish them.
- Support WakaTime-compatible clients through a local bridge with loopback binding and a scoped per-install token, subject to a fixture spike. Treat paths, filenames, branch names, and AI detail fields as volatile input to project mapping and filters. Translate to the permitted schema before any network transfer. Test each supported client's offline behavior, companion caches and upstream connections. The privacy contract applies to Tandem and supported configurations. Show existing tracker data paths independently.
- Store canonical local facts as bounded, typed events. Include source family, adapter/schema version, ephemeral event or run ID, local monotonic ordering, coarse result category, and a locally resolved opaque project key. Optional capabilities declare presence or absence. Keep the original raw integration payload in memory only as needed to parse.
- Pause immediately at the collector, discard paused events at the boundary, and make the current state visible. Scope exclusions locally by workspace and folders. A disconnected collector buffers permitted observations, reports quota/retry state, and uses atomic queue acknowledgement.
- Map worktrees and workspace roots to a user-owned project identity. Identical repo names are distinct unless explicitly linked to the same stable provider ID or user mapping. An alias change has an effective time. A merge retains provenance and recalculates private, unfinalized history.

### 3.2 Server and deployment

- One Go service serves authenticated JSON APIs, same-origin dashboard and SSE, a small background job runner, and public profile endpoints. Serve static React/TypeScript assets. Use PostgreSQL for accounts, device and provider links, interval summaries, frozen manifests, selected windows, submission grants, decisions, and job/outbox data.
- Device onboarding uses a one-time browser pairing flow and a scoped write-only device credential stored in the OS credential store. Give each device a revocable ID. Use secure session cookies and CSRF protection for browser writes. Put admin and reviewer privileges behind separate scopes, explicit membership, and MFA.
- Public GitHub repo linking starts with stable provider IDs and point-in-time metadata from the GitHub API. Use a narrowly permissioned GitHub App for optional private repo access only when the program and member expressly authorize it. Treat author dates, push/CI observation time, and server receipt time as separate fields. Scope installation to selected repositories and permissions. A review consumes selected links or metadata, never a standing account-wide Git grant. [GitHub App permissions](https://docs.github.com/en/apps/creating-github-apps/registering-a-github-app/choosing-permissions-for-a-github-app)
- Serve private daily and weekly totals from reconciled intervals and recent provisional summaries. SSE sends scoped version events. Refetch after reconnect or a missed cursor. Persist interval revisions and essential workflow changes.
- Use bounded in-process jobs and PostgreSQL for retries and durability. Start with one deployment region, tested backup/restores, service metrics and structured redacted logs. Scale only after the load model identifies a bottleneck.

### 3.3 Minimal protocol surfaces

| Surface | Purpose and guardrails |
|---|---|
| Device pairing/revocation | Single-use pairing, encrypted transport, scoped credentials, no device token on read APIs |
| `POST /v1/sync` | Bounded typed summaries, interval boundaries, source coverage, idempotency key, and clock response. Retries preserve the first accepted revision |
| `GET /v1/stats` and `GET /v1/updates` | Authenticated aggregates and SSE. SSE messages carry a version so clients can fetch current state |
| Projects and Git links | Member-scoped project create/edit/archive/alias operations and scoped provider intents |
| Prepare/freeze and sample | Persist the candidate manifest. Select once on the server. Give the member an exact preview before granting reviewer access |
| Disclose/request clarification | Scoped evidence upload with strict schema, soft/hard size limits and expiring authorization, selected artifact links, no automatic broadening |
| Reviewer decisions and appeals | Optimistic version check, append-only decisions during retention, reason codes, scoped review and independent appeal assignment |
| Account export/delete and public profile | Member export, purge workflow, system backup expiry, public response with separately defined non-sensitive allowlist |

Reject unknown schema versions and fields at the outbound boundary. Product events and diagnostics use independent allowlists. Authenticate and authorize on every object access, including a deep link, export, or verification request. Idempotency and subsequent decision transitions are durable database transactions. Freeze a claim against a specific timing and program policy. A changed policy is an explicit new review or appeal event under organizer rules.

## 4. Passive tracking and time math

### 4.1 Inputs ranked by what they describe

| Input | Use | Limitation |
|---|---|---|
| Editor focus, genuine action where available, project-local test invocation, explicit recorded harness interaction | Positive anchors for bounded intervals and project attribution | Focus alone gives no continuous human activity. A prompt or test action represents an event |
| WakaTime heartbeats | Passive cross-editor estimates and project inference | Point observations, possible agent-origin file writes, per-editor schema differences |
| Harness lifecycle | Start/stop, agent activity context, explicit interaction coverage | Tool calls and transcripts are unnecessary. Autonomous execution cannot bridge human time |
| Explicit project pause, OS suspend/resume, project switch | Strong bounds | Use narrow documented interfaces. Treat an unavailable idle or focus capability as unknown |
| Git/CI/deploy/design artifacts | Corroborate outcomes and timing in review | Give no additional elapsed seconds |
| Manual note or correction | Provides context and fixes project mappings with provenance | Reviewed separately. No silent retroactive generation of tracked seconds |

### 4.2 Proposed v1 reconciliation

1. Normalize stable project keys on device. Deduplicate repeated observations by source identity and event ID. Correlate equivalent editor observations when two adapters observe the same workspace. Use device monotonic time within a boot or capture epoch and record a bounded UTC mapping using sync clock observations. A reboot, backward jump, or unresolved skew opens a new epoch and gets its own reason code.
2. Form half-open spans, `[start,end)`, from two corroborating same-project activity anchors within **150 seconds**. Bound at known pauses, suspend, focus loss, and reliable project switches. For a genuinely observed final human action, allow at most **30 seconds** of explicitly uncertain tail. These are pilot parameters. When a reliable active-duration API supplies a shorter bound, use the shorter one.
3. Partition at observation, focus/idle, switch, run, and UTC-block boundaries. Classify each span as supported, needs context, unclassified, known inactive, or agent only observed. Agent activity overlapping human time is an annotation. With only background agent activity, keep human elapsed time at zero. With editor-only ambiguous activity during an agent run, show uncertainty and let the review rubric resolve eligible seconds.
4. Allocate each instant to at most one project locally. Prefer reliable active workspace attribution over a background harness working directory. If competing human candidates tie, keep the overlap unallocated. Small tail estimates can never overwrite a better observation. Merge adjacent same-state output for storage/UI.
5. Sync bounded interval summaries with opaque project and device IDs, integer-millisecond boundaries, source coverage, and reason codes. The service needs precise private interval boundaries for account-level overlap reconciliation. It does not need raw editor or harness payloads. The local-only mode produces local reports and no hosted review evidence.
6. Reconcile overlapping device candidates at the account level before aggregating. Choose a project only when the evidence resolves the attribution. Keep unresolved overlaps unallocated and preserve the reason. If an integration sends only aggregate durations, use a conservative lower bound and show the lost attribution.
7. Preserve the input receipt time and the effective revision. Batch retries are idempotent. Delayed events can update a private provisional ledger under the published grace window. A frozen claim changes only through an explicit new revision.

The local proof of concept currently uses one device, a 150-second editor bridge, a 45-second bridge between explicit editor interactions, and no unbounded tail. Generic heartbeats during a reported agent run receive no human credit unless a separate explicit interaction span supports them. Since `poc-8`, explicit harness prompts are anchors too: a reply within 300 seconds of the agent stopping, or a second prompt within 150 seconds, in one session counts as inferred time. Under `poc-9`, an observed switch of human attention to another project interrupts that reply estimate. Measure lost legitimate minutes alongside unattended-agent inflation. [Proof-of-concept policy](poc/README.md)

### 4.3 Invariants and reason codes

- At most one recognized project second per user at any instant, and at most 3,600 seconds in one elapsed hour. Run this at every layer that accepts awards. At launch, use a transactional exclusive range constraint for approved time, with one global credited ledger and explicit program reuse rules if the organizer allows referencing prior awards.
- Program credit is bounded by the union of approved human and unattended execution ranges. Approved ranges must fit the submitted elapsed scope. Counts, artifacts, and concurrent activity add zero elapsed seconds.
- Active project attribution and coverage both have a reason. Carry the reason alongside the timing policy and source versions. Use plain labels for `agent_only_observed`, `source_unavailable`, `project_conflict`, `device_conflict`, `long_gap`, `delayed_sync`, `late_correction`, and `clock_uncertain`.
- Final claim math is deterministic for identical inputs and policy. Project merge or retry cannot duplicate final seconds. Program challenge is a recorded disposition, separate from timings.
- Server validation rejects invalid ranges and duplicate or overlapping credit. A change to claim scope creates a linked version. Earlier decisions keep their scope until purge under the retention policy.

### 4.4 Low-observation work

Use a graduated path for browser research, design, discussion, accessibility tools and bench work. In a supported editor, project-scoped reading or navigation can provide observable anchors if the integration reports them without content. If a user works in an unsupported tool, a review can account for uncertain tracked spans with consented notes, public artifacts or a program's documented alternate process. A time claim for a session with no tracking evidence has a separate manual provenance and needs explicit organizer authorization. Report it separately from passively tracked time in pilots and qualification.

For the pilot, **Work context** accepts an optional builder note on an existing claim. The builder can use it to describe what they were trying to solve, what they did during a quiet period, or how they used an unsupported tool. The note is self-reported context. It is saved to the private draft, included in the consent preview, and visible to assigned reviewers under the same grant as the ledger. Editing or clearing it requires a fresh consent preview. It adds zero tracked seconds. Study whether the explanation helps reviewers assess existing ranges, and count valid minutes outside the ledger separately.

If this proves to be a major coverage gap, prototype one low-permission integration for a popular design or research workflow. Attach it to a project only after the user chooses the workspace or document surface. Inspect its permission request and its outbound schema with privacy-conscious builders. Compare it to the no-adapter baseline for legitimate-minute recovery and willingness to install.

### 4.5 Extra on-device observations

Capture only from a connected integration in a tracked project. Offer each richer signal separately per project, off by default. Retain minimized events on-device for at most 30 days. Where possible, reduce repeated events to coarse time buckets on-device. The base timing mode works with every optional signal off.

| Signal | Minimum data retained on-device | What it can support |
|---|---|---|
| Research | Project ID, focus/activity intervals, and a coarse navigation or interaction marker from a browser tab the builder explicitly connects | Project research timing for the selected tab. A pilot adapter can use temporary tab access and stop on loss of permission or navigation outside that access. It needs no browsing history, URL, page title, text, or query in its stored records or wire format |
| Editor interaction and origin | Project ID, bounded interaction/edit bucket, and typed/manual, completion, agent edit, or unknown origin when the integration can attest to it | Timing and separation of builder actions from tool activity. Record explicit origin only where exposed and preserve unknown. Use assistive input under the same rules as keyboard or mouse input |
| AI participation | Project ID, time, pseudonymous local session marker, and prompt submitted, approval, interrupt, agent start or stop where available | The boundaries of steering and execution. A single decision marker contributes zero seconds by itself |
| Build and test outcomes | Project ID, coarse bucket, build or test, and success, failure, or unknown from an integrated runner | Corroboration for a debug or verification attempt. Capture no command, argument, test name, output, or file diff. An outcome earns zero time and can come from automation |

Private account sync sends project IDs, interval boundaries and the support flag. After local preview, the builder can attach allowlisted counts and aggregate seconds for up to four server-selected windows of up to five minutes each. Attachment saves a private draft. Only an explicit grant allows the assigned reviewer to see it. Show unknown coverage for missing or ambiguous evidence. Keep tab identifiers and per-event paths transient. Configured project folders stay in the local settings. Collect no prompts, code, terminal contents, screenshots, or raw input stream. Keep extra signals out of public profiles and product analytics. Opt-out stops collection and offers deletion of retained optional data. Existing grants remain visible under **Privacy & sync**, where the builder can revoke them.

## 5. Sampling and selective disclosure

### 5.1 Design contract

1. **Prepare.** The member picks a project and dates, checks tracked versus requested time, and adds voluntary AI context or links. Offer **Include unattended runs** as an explicit submission option. Before freezing, preview the candidate run intervals and project ID that would be saved in the private draft. Ordinary account sync still carries human timing. Coverage gaps and excluded periods appear before submission.
2. **Freeze.** In a transaction, fix the claimant, project, program, policy version, eligible intervals, coverage, and evidence availability. Record total seconds and excluded ranges. Edits create a new auditable version. Retries preserve the existing version.
3. **Select.** Split candidates into disjoint windows of at most five minutes, clipped to claimed time. After freeze, draw a uniform second from the remaining submitted time and select the window containing it. Remove that window before drawing a second time if another window remains. Select up to two additional lower-coverage windows for targeted review. Persist each sample, its reason, and the sampling policy with the claim. Keep random and targeted samples separate in analysis. Older claims retain their original range-based selection and sample IDs.
4. **Consent.** Show selected windows, exact fields, provenance, reviewers, expiry, and links. The member authorizes a specific grant. Retained local observations outside the grant remain local. When evidence is unavailable or withheld, show that status and the organizer's alternate review path.
5. **Review.** Start the timeline at the selected windows. Check the timing bounds against the frozen ledger and inspect the project evidence. Expand within the grant where necessary. Additional private fields or intervals require new consent. Record decision, affected seconds, scope, reviewer, policy, and elapsed review time.
6. **Clarify or appeal.** Ask a specific question and allow a scoped response. An independent appeal reviewer records a new decision version.

### 5.2 What a sample can establish

Clean sample windows help a reviewer decide where to spend time. A few samples cannot establish eligibility for every unsampled minute. Compare sampled review with the same evidence and interface without sampling. Report representative and risk-targeted results separately. Adjust population estimates for sampling probabilities, varying window length, and correlation within builders. Maintain human decisions at launch.

For the two elapsed-time draws, a window of length `w_i` has first-draw probability `w_i / W`, where `W` is total frozen seconds. Its inclusion probability also includes each possible first draw `j ≠ i`, with probability `(w_j / W) × (w_i / (W − w_j))`. The frozen ledger preserves the lengths needed to calculate this. A single available window is included with probability 1. Targeted samples have a separate selection rule.

New claims store the zero-based offsets in draw order in the same transaction as the frozen ranges. Builders and reviewers with an active grant can replay each recorded draw by counting across the remaining ranges in start-time order. Then select up to two of the longest remaining inferred ranges, with the earliest start breaking ties. The page shows the seconds in random and lower-coverage samples separately. Older claims retain their original method and selected windows. The recorded offsets let a reviewer check arithmetic and selection against the saved ledger. The randomness still depends on the application.

Provider receipts establish when an independent service observed an event. Member and device observations remain attributed to their sources. Hashes may help detect an accidental change to a frozen manifest. The audit workflow requires a durable version and scope, with no cryptographic work-attestation dependency.

An optional GitHub lookup checks whether the named repository serves an exact public commit. Tandem stores the time of that check and the committer date embedded in the Git object. The embedded date is locally settable. A reviewer can inspect the change through the link. A lookup failure leaves the builder-supplied link available for manual review. Updates to GitHub evidence or recorder counts invalidate the previous consent form.

### 5.3 Verification checklist

- A retry never draws new windows for an unchanged manifest. A scope edit records a new version, and existing decisions retain their version.
- The service checks eligibility arithmetic and exclusivity across the entire claim. An authorized reviewer can see what the sample did and did not cover.
- Unavailable and refused evidence can route to alternate review. The member sees the reason in plain language.
- A reviewer can open only assigned fields and ranges under a valid grant. Expiry and revocation are checked for each access.
- Git, CI, and public journal references preserve source timestamps and provenance. Private archives, prompts, and code stay out of the default evidence schema. [Hack Club journaling guidance](https://rework.hackclub.com/submitting/journaling)

## 6. Integrations, installation, and compatibility

### 6.1 Launch coverage

| Priority | Integration | Mode and acceptance |
|---|---|---|
| P0 | VS Code | Project attribution plus permitted focus/action categories. Test local and agent-origin edits, two windows, pause, quick switch, shutdown and restore |
| P0 | WakaTime CLI compatible editors | Validate loopback compatibility, auth, single/bulk request and retry, and restoration for installed VS Code and at least one JetBrains build plus one other editor. Publish exact evidence for every supported version |
| P0 | Claude Code | Start/turn/run boundary and relevant human interruption where documented. Confirm installed hook payload, duplicate/restart behavior and rapid exit |
| P0 | Cursor | Prompt/submit, agent/session and relevant edit/stop events from the documented version. Test editor and agent signals together |
| P0 spike, launch where validated | Codex CLI | Prefer the documented hook surface where available. Probe installed version and mode. App-server integration is a separate mode with its own test matrix |
| P1 before wide rollout if pilot demand warrants | Gemini CLI and OpenCode | Map lifecycle start/end and confirmed user/tool events through the same contract. Require Windows/Unix shell and version tests |
| P0 fallback | Browser AI, unsupported and cloud harnesses | Ordinary project time remains usable where the editor is observed. Show partial/unknown coverage and a voluntary AI disclosure field at submission |
| P2 | Other development, design, or hardware tools | Publish a reference adapter and request the same coarse observation schema through local IPC. Prefer user-selected workspace scope and official tool APIs |

Current vendor documentation lists relevant hook mechanisms. Installable availability and semantics still require tests on pinned versions. Model identity is optional context. A new model in a supported harness should preserve lifecycle coverage if the tested contract is stable. [VS Code API](https://code.visualstudio.com/api/references/vscode-api) · [WakaTime CLI](https://github.com/wakatime/wakatime-cli) · [Claude Code hooks](https://code.claude.com/docs/en/hooks) · [Cursor hooks](https://cursor.com/docs/hooks) · [Codex hooks](https://learn.chatgpt.com/docs/hooks) · [Gemini CLI hooks](https://geminicli.com/docs/hooks/reference/) · [OpenCode plugins](https://opencode.ai/docs/plugins/)

### 6.2 Integration contract and installation

- Publish a manifest with adapter ID, supported version/mode, protocol version, recognized event types, scope and opt-out behavior. Use capability flags for human-origin observations, explicit agent boundaries, interruption and offline behavior. A healthy source with limited capability remains limited.
- Use stdin, an official plugin callback, or a scoped loopback request. Fail open for developer work if telemetry fails. Hooks enqueue permitted events locally with a deadline. Fields such as prompts, commands, remote URL credentials, file paths, tool results and token counts stay outside the persisted schema.
- Test configuration ownership and a safe restore. The wizard shows what it installs and keeps a local backup only of files it edits. If existing Hackatime settings are detected, offer a version-tested opt-in `[api_urls]` route to the local collector and preserve the original endpoint. Require explicit setup and a rollback path. Test privacy filters and queue recovery for each supported version. WakaTime CLI v2.28.4 delivered to two loopback endpoints. In the outage test, an unreachable secondary endpoint delayed delivery to both. Both received all queued records after backoff. Keep dual reporting opt-in and verify endpoints and recovery on supported editor versions. Test configuration disables default AI transcript parsing and the send throttle. [Hackatime tracked data](https://hackatime.hackclub.com/docs/configuration/privacy) · [Hackatime OAuth scopes](https://hackatime.hackclub.com/docs/oauth/oauth-apps)
- Target verified installers for supported x64 Windows and arm64/x64 macOS and Linux builds where demand warrants. Use Windows code signing and macOS signing/notarization where applicable, and publish signed checksums, provenance and a verified update channel. Validate the pilot on a dual-core or similarly constrained 4 GB Windows laptop with or without an SSD. Include Windows 10 in the exploratory legacy matrix when the chosen runtime permits, with supported OS versions explicitly published.
- Provide self-service status, test event, pause, flush, export, restore and uninstall in the helper and account. Never include diagnostic paths or content in bug reports by default. An install or schema failure should show a specific remediation while developer tools continue to run.
- Test real native setups on Windows 11, a viable Windows 10 legacy machine, Apple Silicon and Intel macOS, and a current Linux LTS with both X11 and Wayland. Initial coverage relies on editor/harness APIs. A system permission failure on Wayland leaves those sources usable.

**Engineering targets for the pilot** Helper p95 RSS at most **35 MB**, p95 local hook overhead at most **50 ms**, and average active helper CPU at most **1%** on the old Windows reference laptop. Measure editor extension delta separately. Benchmark an idle four-hour window, sixty-minute active work, sleep/resume, backlog drain, antivirus cold start, and degraded disk space. Declare test tool versions and machines before comparing results.

## 7. Privacy, youth safety, and operational trust

### 7.1 Data inventory

| Data or surface | Default location and visibility | Initial retention proposal |
|---|---|---|
| Raw input fields seen transiently by an official integration | Device memory for mapping or filtering, excluded from persistent logs, queues, crash reports and service payloads | Parsing lifetime |
| Minimized detailed activity | User-only local storage, protected by OS permissions and OS credentials where applicable | 30 days by default. Explain export, extension and loss of local evidence after expiry |
| Optional research, origin, and outcome signals | Local project-scoped buckets. User previews any sampled aggregates before sharing | At most 30 days on the device, with per-source deletion |
| Unsent queue | Local disk with size/age limits and explicit device status | Seven days of retry eligibility initially, recoverable local view where possible |
| Online interval summaries | Authenticated service. Opaque project and device IDs, bounded interval metadata and private rollups | Propose 90 days for detailed summaries. Daily private totals up to a year or earlier member deletion |
| Profile fields | Pseudonymous public shell where approved. Optional bio/projects explicitly shared | Until hidden or deleted |
| Git provider identifiers | Member-linked project with scope and visibility shown in Settings | Until unlink/delete and related review obligations expire |
| Consent and review pack | Assigned program personnel only, per grant. Minimal sampled evidence and selected links | Proposed 30-day initial review grant. Chosen program retention, initially up to 90 days after final decision/appeal |
| Security and access metadata | Authenticated operators and designated member-facing access view. No request bodies in edge or app logs | Propose seven days for raw IP/security events and 90 days for scoped audit events, subject to policy |
| Backups | Encrypted restricted storage, purge markers applied at restore | 30-day rolling expiry proposal, verified by drill |

Final durations require organizer and youth privacy review. Before expiry the submission flow can show which evidence the device still holds. Local-only projects stay out of synced stats and server-supported review by default. Transmitted metadata can still reveal schedules to the service. Show exactly what leaves the device under each mode, with a plain-language explanation.

### 7.2 Defaults and sharing

- Make the public-default requirement concrete with a pseudonymous handle and a short optional builder-selected description. Default activity, real name, location, Git identity, precise timestamps, counts, projects, and links to private. Public indexing off by default, opaque profile identifiers for anonymous visitors, and a one-control visibility setting. A public page's fields remain publicly readable by someone with its link. Confirm the fit with youth privacy counsel and the organizer before launch.
- Separate **private syncing**, **public profile visibility**, and **program evidence grants**. Sharing any one updates only that surface. New private repositories, workspace aliases and project names remain private unless the member opens a scoped public or program flow. Public pages resolve from a separately tested field allowlist.
- Start with a short notice in plain language, followed by exact field-level details and wire examples. Let members choose exclusions before first sync, open their outbound preview anytime, pause immediately, and delete/export local and central data.
- Exclude screens, camera, microphone, global keystrokes, browser history, prompts/replies, clipboard, command bodies, environment variables, code, diffs and other workspace contents from the collection contract. Keep product analytics optional, coarse and independent of review. A diagnostic command can render a representative sanitized packet for a known test workspace without transmitting it.
- Define minimum age, supported jurisdictions, consent requirements, data-controller responsibilities and contact, access policy and retention with qualified program/privacy owners. Resolve age assurance using the least identity data appropriate to applicable rules. A required high-privacy default can change the launch region or profile configuration through written organizer agreement. [ICO Children's Code guidance](https://ico.org.uk/for-organisations/childrens-code-hub/)

### 7.3 Review access, deletion, and incident handling

- Bind grants to review program, submission version, named roles, evidence fields, and expiration. Implement read access logs for disclosed evidence, program assignment with actor metadata, rebinding prevention, token expiration and explicit revocation acknowledgement. Keep visible who accessed evidence and when at an appropriate level of detail.
- Use public artifact links directly and surface their hostname. Apply standard safe URL and webhook validation. If private artifacts are separately approved, default to a scoped reference and a short-lived access grant. Do not embed provider tokens in reviews, exports, logs, or static URLs.
- Add an account-deletion state that revokes active access immediately, purges user-linked payloads on a published schedule, and re-applies purge markers after backup restore. Limit retained program records to exact obligations explained before consent. Hashes of identifiable records can still be personal data. Delete keys/links and evidence under the retained policy even where an audit decision row survives in minimized form.
- Maintain key rotation, dependency update/security reporting, on-call ownership, and a practiced app/reviewer-access incident response. Revoke affected grants following an access incident. Record corrections and policy changes during retained history, then purge according to the agreed schedule.

## 8. Product and design direction

Use a dark, restrained dashboard with one tracked-time total, seven daily bars, and a plain project list. Selecting a day filters the list. Put source coverage and interval explanations in project history. Put sampled evidence and sharing controls in the submission and reviewer flows.

| Surface | Primary job | Acceptance |
|---|---|---|
| Connect | Choose local editor/harness and see the outbound preview | New user pairs and sees their first verified test sync in under five minutes in usability study |
| My week | Orient to recent projects and resume work | Weekly tracked time, daily chart, and project totals with a day filter |
| Project | Understand a run of work and manage attribution | Project time trend, timeline, sources, Git link, private next step, correction status |
| Privacy & sync | Know what is on-device, synced, shared or paused | Fields preview, exclusions, pause, connection state, sharing history, revoke, export/delete |
| Submission | Ask a program to review selected periods | Exact disclosure preview and explicit program grant only after scope/policy confirmation |
| Review timeline | Assess pace, agency, challenge and evidence quickly | Keyboard-usable timeline and reasons, source origins, expand scope within grant, seconds checked before decision |
| Public profile | Share the builder's public identity safely | Small deliberate profile, safe when logged out, optional project links controlled individually |

Build a responsive dashboard immediately for phone viewing, including accessible tabular equivalents for charts. Native mobile capture is a later investigation. Use noncompetitive personal milestones. An optional private note or user-authored next step creates a reason to return without forcing reflection after each session. The design specification covers layout, copy, tokens, states, and the interactive dashboard prototype. [Tandem design specification](Tandem_Design.md)

## 9. Reviewer policy, fairness, and decisions

**Proposed Hack Club definition.** Productive struggle is the elapsed time a builder personally spends making progress on a project problem by implementing, investigating, deciding, or checking. Progress includes learning what to try, ruling out an approach, and confirming that a change meets a requirement. A beginner debugging a first button and an expert ruling out a race condition use the same rule. A valid attempt can end without a working result.

### 9.1 Work types and proposed weights

The credit rate follows who did the substantive work within each range. A project can contain several work types, even while an agent is running.

| Work type | Proposed pilot rate | How to apply it |
|---|---:|---|
| Human-led research, design, or implementation | 100% | The builder researches relevant sources, reasons about tradeoffs, designs, implements, or investigates. Navigation aids, autocomplete and assistive input preserve the rate when the builder leads the work |
| Human-led debugging or verification | 100% | The builder forms a hypothesis, reproduces an issue, independently runs checks and interprets results, or diagnoses a regression. This can include checking code written by an agent |
| AI-directed work | 50% | The builder spends time prompting, steering, or inspecting substantive work delegated to AI. This includes asking AI to supply the analysis and following its suggested steps without independently working through the problem |
| Eligible unattended execution | 10% | A builder delegates a specific project task, the recorder observes a bounded run, and the builder later checks or uses a project-relevant result. A failed attempt can qualify if its result helps the builder rule out an approach |
| Idle or blocked time | 0% | Time outside active work or execution, including known pauses, queued work, and waits for permission |
| Needs context | Pending | Timing or the builder’s contribution is unclear. Show the unresolved seconds and offer an explanation or existing artifact. Treat missing integration coverage as unknown |

50% for AI direction and 10% for eligible unattended execution are proposed starting rates for the pilot. Hack Club would set the production rates, eligibility rules, and any cap. A reviewer verifies duration using start and stop observations or comparable project-scoped records. Missing boundaries or an unclear outcome go to **Needs context**. The builder can link an existing result or provide a short explanation. The recorder needs no prompt, output text, or screen capture.

**Worked example.** A one-hour session has 20 minutes of project research, 10 minutes of independent debugging and testing, 20 minutes steering AI, and 10 minutes of eligible unattended execution. The claim shows **50 minutes of approved human work**, **10 minutes of approved unattended execution**, and **41 minutes of program credit**. Human-led work earns 30 minutes, steering earns 10, and the unattended run earns one.

**Accounting.** Freeze the program policy version and rates alongside the claim. Reviewers can split a mixed range into exact subranges within the frozen ledger. Store the approved start, end, work type, reason and policy version. Give each instant at most one award across all devices and projects. Eligible human work takes priority over concurrent agent runs. Concurrent runs on the same project share one elapsed clock. Competing agent runs on different projects remain unallocated until attribution is resolved. Compute credit using weighted seconds with integer rates in basis points and round down once for export. On appeal, replace the current award atomically under the original policy and preserve the prior decision.

For each sampled interval ask **what needed figuring out, what part the builder took, and what supports this duration**. An existing test result, before-and-after behavior, design revision, or optional short explanation can anchor the first two answers. The time ledger bounds the third. One decisive sentence can redirect a broken implementation. Ten pages generated unattended add zero human seconds. Routine implementation can qualify when the builder is applying judgment to meet a requirement. Repeated clicking, prompt length, tokens, commits, and a successful build carry no difficulty multiplier.

A useful reviewer question is **“What did the builder make, find out, decide, or check?”** Examples include defining how the feature should behave, choosing a hypothesis, rejecting a plausible patch, checking an edge case, and deciding to ship after a check. Include the reading and experiments that made the choice possible. A short “continue” after checking the result can reflect judgment. Repeated approvals with only an agent log behind them leave human involvement unresolved. Use existing project evidence first. Builders can add context once at submission.

| Situation | Treatment in the proposed rubric |
|---|---|
| Builder spots a wrong assumption, gives a short correction, and tests the revised behavior | Give diagnosis and independent testing the human-led rate. Apply the AI-directed rate to steering and the unattended rate to the eligible run between them. |
| Builder tries two fixes, both fail, and reverts the patch | Count supported investigation. A shipped diff is unnecessary for that interval. |
| Builder reads documentation, compares designs, or uses voice input | Credit human-led investigation or implementation at full rate. Use context and an optional artifact when capture is sparse. |
| Agent completes, then the builder replies after a silent gap | A reply establishes the return. Label the gap inferred. Identical timestamps fit reading and walking away. Seek context for program credit and record unresolved duration separately from known idle time. |
| Agent builds A while the builder tests B | Allocate the overlap to the builder’s eligible work on B. Any remaining qualifying runtime on A can earn the unattended rate. |

### 9.2 Review and appeals

Reviewers answer four questions independently.

1. **Attribution** Are these plausible elapsed human seconds on this project, given the connected observations and uncertainty?
2. **Contribution** What did the builder do themselves, and what did an agent do? Distinguish independent verification from reading or accepting the agent’s own report. If the boundary is unclear, ask about the interval before applying a rate.
3. **Purpose** What project problem or requirement was the builder working on? Include legitimate attempts, accessibility-related work patterns, and a builder learning a familiar task for the first time.
4. **Integrity** Do source timing, coverage and artifacts contain material contradictions? Check causes such as offline gaps, unsupported tools or misattribution before escalating.

Give reviewers anchor cases: unattended agent run, AI-assisted debugging with a failed approach, quiet reading, UI iteration without tests, double attribution, a missing browser AI adapter, assistive editing and an ordinary low-commit session. Include representative time brackets and sample decisions with reasons. Use evidence, policy and reasonable context as inputs. Do not score by output volume, commit frequency, prompt style, activity cadence, typing rate, or an inferred disability.

States are **draft → frozen/awaiting consent → submitted → assigned → clarification or decision → appeal → final**. Decisions are approve, partially approve, or decline with an explanation visible to the builder. Show approved human time, approved unattended execution, program credit, and unresolved time. A separate escalation can route a material integrity concern to a qualified program investigator.

Operate with human decisions at launch. Keep reminders, ordering and deterministic integrity checks automatic. Any later selective auto-approval requires published organizer agreement, held-out validation, independent review of engagement and challenge, subgroup analysis, a rollback switch, and ongoing random audits. “Unsupported” and “unable to establish eligibility” are distinct findings. The appeal is accessible even after a member withdraws future evidence access, subject to the disclosed retention and organizer rules.

## 10. Research and release gates

### 10.1 Pilot design

Recruit 24–36 voluntary builders across desktop OSes, skill levels and methods, plus 4–6 program reviewers. Include old Windows hardware, offline and browser-AI workflows, quiet research, and assistive input where participants choose to disclose it. Use consented observer worksheets or explicit reference time markers in lab tasks. Keep the product itself passive. Use two independent eligibility reviewers and a third for disagreement. Balance conditions by builder, reviewer, workflow, and source coverage.

| Arm | Recorded sources and review experience |
|---|---|
| A | WakaTime heartbeats and standard project review |
| B | A plus AI lifecycle metadata and partial-coverage disclosure |
| C | B plus optional project-scoped interaction, test, and preview signals |
| D | C plus external artifacts and the minimized review timeline |
| E | The same evidence and interface as D, with frozen random and targeted review windows |

Compare B versus A for unattended-agent inflation, C versus B for quiet work recovery, and E versus D for review efficiency at equivalent eligibility quality. Use representative held-out claims for estimates. Report risk-targeted cases and engineered edge cases separately. Confidence intervals account for correlation within builders and projects.

Run Tandem, the pinned Kairos and Hackatime rules, and a pinned Steer analyzer against the same consented sessions using each tool’s supported inputs. Record versions and missing integrations. Observers independently label elapsed activity and project. Reviewers blinded to tracker totals classify the builder’s contribution, mark unresolved windows, and adjudicate disagreements. Include paired cases for manual research, AI-provided research, independent testing of generated code, AI-directed revisions, and unattended execution.

Measure elapsed-time errors separately from credit-policy errors. Report missed human minutes, idle minutes counted, and wrong-project minutes. Then apply the same proposed work-type rates to reference ranges and measure how much program credit each workflow misses or overawards. For the AI-directed rate, compare at least one-third, one-half and two-thirds using identical reference intervals, report subgroup effects, and let the organizer choose. Compare optional signals on and off for valid minutes recovered, extra false credit, reviewer time, bytes stored, and participant comfort. If a source has disproportionate privacy cost or little review value, leave it out of the release.

#### Tracking replay dry run

Run `python3 poc/pilot_replay.py`. Twelve fixed scenarios label reference work intervals and project switches independently of the recorder observations. Each replays normalized WakaTime, VS Code, focused presence, and Claude hook inputs through the recorder and a fresh SQLite journal. The runner checks that the full ledger and weekly summary agree and that scored intervals never overlap. The baseline applies the public Hackatime daily activity rule to the same heartbeat points. It assigns up to 120 seconds to the earlier heartbeat before the next point in the same UTC day. [Replay runner](poc/pilot_replay.py) · [Pinned Hackatime daily activity rule](https://github.com/hackclub/hackatime/blob/4a68dfe643a4699340ffde915a330d068a34616b/app/models/concerns/heartbeatable.rb#L192-L226)

Each cell shows seconds in this order, **correct / missed / idle credited / wrong project**.

| Scenario | Reference work (s) | Capped heartbeats | Tandem |
|---|---:|---|---|
| Five minutes of active editing | 300 | 300 / 0 / 0 / 0 | 300 / 0 / 0 / 0 |
| Twenty-minute edit, read, and agent session | 1,080 | 1080 / 0 / 120 / 0 | 1080 / 0 / 0 / 0 |
| Quiet reading with a 180-second heartbeat gap | 300 | 240 / 60 / 0 / 0 | 300 / 0 / 0 / 0 |
| Unattended observed agent | 0 | 0 / 0 / 300 / 0 | 0 / 0 / 0 / 0 |
| Unattended agent with no connected hook | 0 | 0 / 0 / 300 / 0 | 0 / 0 / 300 / 0 |
| Brief project switch between heartbeats | 120 | 110 / 0 / 0 / 10 | 89 / 31 / 0 / 0 |
| Second prompt after interrupted agent | 120 | 120 / 0 / 150 / 0 | 120 / 0 / 0 / 0 |
| Edit B between AI replies on A | 40 | 0 / 40 / 0 / 0 | 40 / 0 / 0 / 0 |
| Return to A and review before replying | 65 | 0 / 65 / 0 / 0 | 65 / 0 / 0 / 0 |
| Read the response silently | 100 | 0 / 100 / 0 / 0 | 100 / 0 / 0 / 0 |
| Step away and return to reply | 0 | 0 / 0 / 0 / 0 | 0 / 0 / 100 / 0 |
| Read with focused scrolls and no editor heartbeat | 18 | 0 / 18 / 0 / 0 | 18 / 0 / 0 / 0 |

The silent-reading and step-away cases deliberately supply identical observations and different reference labels. All 100 recorded seconds are inferred in each. Sample counts alone cannot resolve the difference. In the project-switch case the previous recorder filled 60 idle seconds around 40 seconds of observed B work. Policy `poc-9` removes those 60. If the builder also worked silently on A before switching, this conservative rule can miss that work. With optional viewport observations in `poc-10`, the focused-scroll fixture recovers 18 inferred seconds without an editor heartbeat. A pilot must also measure credit when the visible part of an editor changes programmatically or for reasons unrelated to reading.

The same replay runner also checks three controlled 30-minute sessions. It tracks 24 elapsed minutes in manual work, 24 with ongoing human checking during AI use, and six when the builder leaves the agent running. A hypothetical one-third cut on the full elapsed AI session returns 10 minutes both times. Those results verify elapsed-time accounting. Evaluate the proposed work-type weights in a separate consented review trial.

The interrupted-turn case previously credited only 30 of 120 seconds. A later stop closed the earlier turn over 90 seconds of independently timed work. The revised policy starts a fresh turn on the next prompt and keeps the earlier run bounded and uncertain. Hooks carrying only a conversation-level ID leave ambiguity if stops arrive out of order. The quiet-reading case includes same-focus presence every 30 seconds with recent local input; presence alone creates no time. [Regression test](poc/test_tandem.py)

Use these engineering cases to anchor the pilot. Quiet research and unsupported AI workflows remain essential participant sessions, and every pilot estimate needs independent timing and adjudication. The fixture does not estimate real-world precision, missed valid time, or review time.

### 10.2 Proposed engineering and product gates

| Outcome | Starting threshold or gate |
|---|---|
| Time estimate | Five-minute scripted sessions record 240–360 tracked seconds for at least 90% of supported cases. Median absolute elapsed relative error at most 5% and p95 at most 15% on controlled sessions at least 20 minutes long. Report undercount and overcount separately |
| Split correctness | Zero duplicate recognized seconds in fixture, property, replay and concurrent award tests. Measure attributed overlap and handoff loss in real sessions |
| Program credit | Verify mixed-range splits, frozen rates, rounding, bounds, legacy decisions and appeals. In the unattended trial, include verified useful runs, idle or blocked jobs, missing stops, and concurrent work. Measure inflated credit from unnecessarily long or repeated runs |
| Offline durability | Restore permitted queued observations after reconnect within supported limits. Pass interrupted writes, 24-hour offline, cap warnings, duplicates, crash recovery, and expiry tests |
| Sampling value | Compare E and D on reviewer-seconds per approved hour, approval accuracy, and valid-minute exclusions, using the same evidence and reviewer rubric. Agree on tolerances before calibration. Treat the small pilot as directional |
| Approved-hour fidelity | On representative adjudication, report adjudicated valid seconds / approved seconds with clustered confidence bounds. Use an initial goal of at least 95% observed and an organizer-agreed lower confidence bound for claims about high confidence. Start with human review |
| Legitimate hours lost | Initial target below 5% of reviewer-valid minutes excluded. Break out deliberate user exclusions, insufficient evidence, clock gaps, and collision undercount |
| Review economics | Target 3× fewer reviewer-seconds per approved hour versus Arm A, counting appeals, clarification and retriage. Also report per submitted claim so reject-all behavior cannot improve the story |
| Coverage equity | Compare source health, delay, missed time, access/appeal outcomes and reviewer agreement across main cohorts. Investigate differences above five percentage points where sample supports it before wider privileges |
| Dashboard | p95 at most 15 seconds from server receipt to authenticated dashboard refresh. Target p95 at most 45 seconds from activity for low-latency integrations. Report upstream batching separately. WakaTime CLI defaults to a 120-second send throttle |
| Independent value | Target at least 40% of the opt-in no-incentive cohort using the tracker in week four, and interview members about decisions they made from the week view. Cohort counts and uncertainty travel with the metric |
| Privacy and access | Zero prohibited fields in inspected request/log/crash fixtures, safe public allowlist, verified role/grant boundaries, and successful export/deletion and backup-restore drills |
| Cost and scale | Meet §11 under reference usage and peak replay, including published capacity headroom and backup cost |

For the later auto-approval gate, prespecify a representative validation set and criteria with the organizer, then require the lower bound on minute-weighted precision to clear the agreed threshold. Sample across policy and adapter versions and suspend the feature when coverage shifts. Be willing to launch with review-only eligibility if that gives demonstrably reliable outcomes and the program accepts it.

### 10.3 Release verification matrix

- **Accounting, sampling, and grants** Reorder and repeat packets, test partial range boundaries and concurrent awards, freeze before selection, retry without a redraw, reject out-of-scope disclosure, verify grant expiry and revoke. Exercise crashes during queue acknowledgement and data retention.
- **Device** First install, existing Hackatime setup, editor/hook version changes, spaces and Unicode paths, no admin rights, limited disk, abrupt shutdown, DST, skew, sleep, 24-hour offline, 150-second edge boundaries, rapid worktree switches, X11/Wayland, old hardware and constraints on CPU/RSS.
- **Privacy** Trace a synthetic token through permitted and forbidden adapters. Inspect disk, proxy, DB, app logs, metrics, crash output, support exports, and public/profile HTML. Confirm no stale grants after revocation, unlink and account deletion. Exercise retained/minimized copies, cache expiry and backups.
- **Web and review** Walk onboarding, 15-second update after receipt, accessibility with keyboard and screen readers, mobile layout, settings, project attribution correction, exact scope preview, reviewer role boundaries, independent appeal, expired links, queue and coverage messaging.
- **Operations** Restore backup plus deletion markers, key rotation drill, plan-level incident and on-call walkthrough, resource-constrained load, rate-limited backlog drain, provider outage, no duplicate webhook or Unified DB imports.

## 11. Capacity and cost

### 11.1 Reference model

| Quantity | Planning calculation |
|---|---:|
| Monthly active users | 15,488 |
| Monthly tracked hours | 109,759 |
| Source heartbeats at one every 30 seconds of tracked work | 13,171,080/month |
| Additional minimized recorder records at no more than 60 per active hour | 6,585,540/month |
| Combined planning workload | 19,756,620 input records/month, about 7.62/sec averaged across 30 days |
| 20× sustained and 100× burst planning targets | About 152/sec and 762/sec before reads and reconnect traffic |
| Input footprint at 400 bytes per row | About 7.9 GB/month if every record were retained before aggregation, excluding additional bloat and backups |
| Review storage hypothesis | About 0.77 GB/month at 3,000 packs and 256 KB each |

The 30-second rate is a stress-planning assumption. Real CLI and editor send rates vary. Measure the source count, buffer demand, retry storms, actual storage overhead, review loads, dashboard connections, and backup size. The collector aggregates optional detail locally before transmission.

### 11.2 Budget envelope

| Monthly category | Allowance |
|---|---:|
| Go service, ingress, dashboard and worker compute | $75 |
| PostgreSQL compute, disk and maintenance headroom | $105 |
| Encrypted backups and retained evidence capacity | $35 |
| Transfer, DNS, email, object and CDN overhead | $40 |
| Error reporting and monitoring | $30 |
| Region/tax/traffic contingency | $75 |
| **Planned envelope** | **$360** |
| **Headroom to bounty cap** | **$140** |

These are design allowances. Quote the actual hosting region and terms in Stage 0. The comparison should cover sustained connection counts, cloud backup/transfer, any paid authentication/email dependency, and applicable taxes or reserve. Ask the organizer about labor and nonrecurring release/signing costs in the acceptance accounting. Estimate reviewer capacity, retention costs, and support labor separately, then incorporate any categories the organizer counts. For example, **2,000 packs × 8 end-to-end review minutes = 267 reviewer-hours**, before shift coverage. Measure the real mix in the pilot. [Hetzner Cloud pricing](https://www.hetzner.com/cloud/) · [DigitalOcean pricing](https://www.digitalocean.com/pricing)

Run a 30-day representative trace replay at accelerated speed plus a sustained peak test. Add conservative fragmentation, reconnect storms, billed backup growth, program batch exports, grant revocations, and test cases with 1,500 and 5,000 concurrent dashboard connections to find capacity. Measure p50/p95/p99 request latency, write time, WAL, CPU, RAM, bytes across the edge, queue lag, and full database size. Capture steady-state telemetry and real billing after the controlled pilot. Gate on a defensible month at reference load and acceptable recovery headroom.

### 11.3 HTTPS reference check

Run `python3 server/benchmark/run.py` on a Linux Docker host with OpenSSL. It builds the hosted image and creates a private Docker network with the deployment Nginx configuration, the Go service, PostgreSQL 17, and k6. The fixture uses a temporary TLS certificate trusted by the load generator. It has no exposed ports and uses synthetic accounts only. [Benchmark runner](server/benchmark/run.py) · [Ingress configuration](server/ingress.conf)

The November 22, 2026 check seeded **15,488 accounts, 109,759 tracked hours, 1,486,848 intervals, 2,000 submissions, and 8,000 sample evidence rows**. Each account had one device and one project. The database was capped at two vCPUs and 1 GiB, the service at two vCPUs and 512 MiB, and Nginx at one vCPU and 128 MiB. The test uses 75% dashboard reads, 20% daily sync replacements, and 5% submission reads. The reconnect phase sends seven queued days per device in individual requests. The runner checks exact weekly duration, response codes, saved revision counts, and restored ledger totals.

| 60-second load | Requests | Overall p95 / p99 | Sync p95 | Dashboard p95 | WAL generated |
|---|---:|---:|---:|---:|---:|
| 200 requests/s | 12,000 | 3.80 / 4.75 ms | 4.60 ms | 2.13 ms | 4.79 MiB |
| 800 requests/s with reconnects | 48,000 | 12.89 / 24.44 ms | 24.44 ms | 2.42 ms | 13.30 MiB |

Both phases completed with zero HTTP failures and zero dropped requests. At peak sampled CPU in the reconnect phase, PostgreSQL used 0.71 CPU cores and 337.3 MiB of memory, Go used 0.38 cores and 13.4 MiB, and Nginx used 0.14 cores and 7.6 MiB. The database ended at 264.4 MiB. A 40.2 MiB compressed logical dump restored in 4.9 seconds into a second database on the same PostgreSQL instance. This timing covers the database import. Run `prepare-restore` with the current deletion journal during deployment recovery. [Recovery procedure](docs/self-hosting.md#restore-the-hosted-database)

The ingress preflight verified HTTP 429 on sign-in, pairing, and shared bursts, recovery after the burst, and HTTP 413 on an upload over 512 KiB. A marker in query parameters, a form body, and an authorization header was absent from the captured proxy logs. The recorder's retry regression kept the original daily revision queued after a 429 and cleared it on acknowledgment. Repeat on the intended staging topology, including sign-in and pairing from shared school networks. [Ingress checks](server/benchmark/ingress.js) · [Recorder test](poc/test_tandem.py)

The load generator received 36 MB across 48,000 responses in the reconnect phase. At a rounded allowance of 1 KiB per response, an average of 100 requests per second for 30 days would transfer about 247 GiB. Treat this as a planning calculation for the measured endpoints. Static asset traffic, WAN latency, database TLS, production logs, and multi-device accounts require staging measurements. The local test reused connections on one Intel i5-12400F host.

### 11.4 Deployment estimate

DigitalOcean's published USD list prices on November 21, 2026 support a **$413/month planning envelope** for one region. The reserve lines are assumptions. Confirm regional availability and billing at provisioning.

| Monthly item | USD |
|---|---:|
| Basic Droplet, four shared vCPUs, 8 GiB RAM, 160 GiB disk, 5,000 GiB outbound allowance | $48 |
| Managed PostgreSQL Advanced Edition, two vCPUs and 8 GiB per node, primary and matching standby | $260 |
| Spaces Standard for separately stored encrypted backups and deletion-journal copies | $5 |
| DNS, email, monitoring, and transfer reserve | $50 |
| Tax and usage reserve | $50 |
| **Estimated total** | **$413** |
| **Headroom to bounty cap** | **$87** |

The estimate uses Advanced Edition for a standby because new accounts face Standard Edition standby restrictions. The provider documents seven days of PostgreSQL point-in-time recovery. Keep the deletion journal on persistent storage distinct from PostgreSQL and verify recovery from a separately stored copy. The app tier has one instance. [Droplet pricing](https://www.digitalocean.com/pricing/droplets) · [PostgreSQL pricing](https://docs.digitalocean.com/products/databases/postgresql/details/pricing/) · [PostgreSQL backup features](https://docs.digitalocean.com/products/databases/postgresql/details/features/) · [Spaces pricing](https://docs.digitalocean.com/products/spaces/details/pricing/)

Production qualification still requires a regional staging run with database TLS and actual network latency, an accelerated 30-day workload including high dashboard concurrency and retries, and measured recurring billing. Measure recovery time including fresh infrastructure, restore preparation, and DNS or traffic cutover. Reviewer staffing costs require organizer agreement.

## 12. Delivery roadmap and first sprint

This schedule assumes two to three engineering contributors, a product/design owner, and access to Hack Club reviewers, privacy and program owners. Several roles can be held by one person. These are relative weeks and decision gates.

| Window | Owners | Build/work | Exit evidence |
|---|---|---|---|
| Weeks 0–2 | Product, organizer, desktop and security leads | Confirm rules, map data, native capture spike, old Windows smoke test, recorder fixtures, consent/review walkthrough | Organizer status recorded, first OS fixtures, review task and deterministic timing demo, no prohibited wire fields |
| Weeks 2–5 | Desktop and platform | Pilot editor/bridge, helper and auth, native queue, local reconciliation, summary sync, project mapping, SSE and private week | Five-minute and multi-project flow on three OSes, offline sync, known-gap explanation, baseline resource report |
| Weeks 4–7 | Desktop and design | Claude/Cursor adapters, Codex compatibility where verified, coverage UI, install/uninstall, accessible project and settings views | Published adapter matrix, agency fixtures, usability and all three OS installs |
| Weeks 5–9 | Platform, design and review leads | Submission freeze/grants, verification, Review timeline, appeals, deletion and public shell once approved | External reviewer can reproduce submitted timing and give a scoped reason, privacy controls tested |
| Weeks 8–11 | Research and operations | Pilot and review experiments, refine thresholds, sampled-review pilot against full-timeline baseline, load/cost runs | Calibration and privacy results, reviewer agreement and verified cost projection, written go/no-go |
| Week 12 onward | Program liaison, product, operations | Trusted distribution, authorized Unified DB workflow, rollout, progress reconciliation, support and evidence packet | Eligible project records confirmed externally, full 11-item sign-off, authoritative total reaches 1,000 weighted |

### 12.1 First ten working days

| Days | Owner | Deliverable and check |
|---|---|---|
| 1–2 | Product/program liaison | Get the official owner and send the §13 decision sheet through the team's authorized channel. Record counting authority, current terms and blockers |
| 1–3 | Desktop | Record sanitized golden fixtures from one editor and three harnesses across available pilot OSes. Enumerate fields seen, kept and discarded. Establish an older Windows baseline |
| 2–4 | Platform | Run the proof-of-concept fixtures for a five-minute session, concurrent agent and human work, and overlapping project candidates. Verify SQLite contains only permitted event fields |
| 3–6 | Desktop/platform | Splice together focus, activity, close and local queue for a five-minute project in a test workspace. Record private aggregates and examine the outbound packet for forbidden fields |
| 4–7 | Design/review | Walk the submission consent and reviewer flows using synthetic data. Have participants identify selected windows and exact shared fields |
| 6–8 | Product/research | Write the initial rubric, eligibility anchor cases, validation metrics and recruitment plan. Hold a short reviewer calibration using identical packs |
| 8–9 | Desktop/platform | Compare online and offline timestamps, collisions and agent-only fixtures. Test inherited Hackatime setup, rollback, and quiet hook failure |
| 10 | All owners | Choose pilot adapters and proceed only with capture modes that improve coverage at acceptable privacy and resource cost |

Create the public repository, project issue tracker, ADRs and implementation branches when implementation begins. Suggested work packages are Desktop and adapters, Time accounting, Accounts/Git and live rollups, Member experience, Review and grants, Privacy and security, Research and calibration, and Qualification/operations. Assign a named owner for each before the pilot. Each production work package includes behavior, user-facing failure states, a scope/field inventory where relevant, and a verification artifact.

### 12.2 Launch cut line

The qualification path includes reliable cross-platform collection, useful stats, public-safe identity, Git, consented P0 review, explicit adapter limits, measured privacy/cost, and organizer recognition. Learning checks, a native mobile tracker, machine-learned fraud models, leaderboards, additional Git providers, zero-knowledge proof systems, and heavy artifact hosting are post-pilot decisions. Add experimental functionality only when it closes a measured user or reviewer gap.

## 13. Organizer agreement and 1,000 weighted projects

### 13.1 Decision sheet

| Ask | Needed by | Owner |
|---|---|---|
| Confirm active bounty terms, eligibility, entrant path and official acceptance contact | Before speaking publicly for Hack Club or spending against the bounty | Program liaison |
| Define project weight, status rules, cutoff/deduplication, collaborator attribution, official tally and permitted API/export | Before counted rollout | Unified DB owner |
| Confirm standalone integration and allowed coexistence with Hackatime | Before enabling beta integrations broadly | Program and Hackatime maintainers |
| Confirm eligible human work and project-related delegated execution. Set both discounted rates, any run cap, evidence standards and the unknown-work path | Before awarding weighted credit | Program and review leads |
| Confirm alternate evidence path for browser/offline/design/hardware and excluded sources | Before recruitment into counted programs | Program and review leads |
| Resolve onboarding and public profile defaults for minors, jurisdictions, age policy and data-controller roles | Before public account onboarding | Privacy/program owners |
| Approve audit roles, retention, appeal process, sampling and appropriate data grants | Before real submissions | Review/privacy owners |
| Confirm AGPL posture, eligible operating costs, acceptable independent evidence and incentive eligibility for the team | Before qualification and any payout planning | Organizer and maintainers |

Account for the supplied rules on current Hack Clubbers, alumni, teen contractors, and staff. A group names one submitting leader and documents the payout split. Contractors plan any qualifying work outside their contract unless authorized by the organizer. Staff eligibility and payout amount depend on the workday rule. Confirm current terms with the organizer. There is no prize or tracked-hour promise to pilot participants.

### 13.2 Pipeline to authoritative counts

1. Choose a first program where organizers and reviewers can support the pilot with explicit approval. Recruit from diverse build workflows and publish the compatibility/privacy guarantees. Provide an install help channel and community-maintained adapter contribution guide.
2. Link Tandem's program/project identifier to the organizer's authoritative Unified DB identifier. Start with organizer-owned CSV or a verified read-only import when an API is unavailable. Store source, stable ID, observed timestamp, owner-approved status, weight, and last reconciliation timestamp. Verify any identifier changes from the authority.
3. Track **connected members → first tracked project → reviewed eligible project → verified Unified DB linkage → weighted credit** as distinct funnel stages. Show both eligible project count and authoritative sum of weights, including pending, rejected and deduplicated entries. Reconcile imports idempotently and route exceptions to a program owner. Local totals alone never certify a milestone.
4. Use checkpoints at 25 pilot projects, 100 externally confirmed projects, then 300 and 700 as progress points, with units aligned to organizer rules. Inspect capture activation, verified linkage, cohort fairness, and review queue capacity at each gate. Only count activity from authorized programs and eligible time windows.
5. Forecast backwards from measured throughput. For illustration, 2,400 consenting activated projects × 70% that ship × 80% confirmed eligible linkage = **1,344 projects** before weights. At average official weight 0.75 that is **1,008 weighted equivalents**. These are illustrative assumptions. Replace every step with observed ratios and the actual aggregation rule. Add support and outreach through approved channels where measured attrition warrants it.
6. At 1,000 by the authority's rules, submit a qualification packet with the current source/release, 11 evidence links, independent audit demo, scope and retention evidence, real OS+adapter matrix, load/cost ledger, and organizer-verified tally dated to the required cutoff. Let the organizer determine qualification and timing.

## 14. Risk decisions

| Risk | Signal | Owner and response |
|---|---|---|
| Organizer expects a different evidence level or definition of weighted projects | Unresolved §13 decision after first outreach | Product liaison keeps unconfirmed rows visible and runs the private product/pilot track while seeking written agreement |
| Sampled review misses legitimate work or increases false approvals | E underperforms D or consent completion falls | Keep sampling for triage and review context. Require organizer agreement before granting it any broader role |
| Older Windows installs are slow or rejected by signing/AV | Install funnel drop, hook latency or RSS exceeds target | Desktop lead prioritizes official distribution and the simpler editor path, tests constrained hardware and rolls back offending adapter |
| Source semantics overreport agency or drift with harness releases | Fixture breaks or cohort inference shifts | Desktop disables eligibility reliance for that source version and communicates coverage limits |
| Quiet or unsupported work undercount is material | Cohort gaps, appeals or collision prevalence rise | Review/product offers alternate evidence, tunes only against held-out tests, and pauses broader rollout if unresolved |
| User mistakes private totals for public sharing or approval | Usability test or support incident | Design uses explicit surface labels and consent previews and retests with teens |
| Review team bottleneck | High review minutes/unit, clarification backlog, long appeal wait | Program meters rollout, improves sampling/navigation, increases confirmed reviewer coverage and measures quality |
| Review evidence or access leaks | Access event anomaly, packet inspection, key issue | Security revokes affected grants/keys, follows notification and purge process, posts scope-specific status through approved channels |
| Cost and throughput diverge | WAL, egress, validation, backup or connection counts exceed model | Operations prices measured use and adjusts retention/batching under published policies before accepting next cohort |
| Scope expands before a useful release | Platform work displaces early cohort shipment | Product uses the Stage 0–2 gates and the launch cut line in §12 |

## 15. Sources and current evidence

Verified the stated public documentation surfaces where reachable. The AGPL text is available through SPDX. The ICO page returned an automated-request access error during this pass. Consult the primary guidance with the program's privacy lead. The user's supplied announcement provides bounty figures and acceptance terms. Part V of the v2 PRD/TRD supplies the current implementation decisions. Installed adapter behavior, organizer acceptance, rollout performance, cost, and reviewer accuracy remain validation work. [AGPLv3 SPDX text](https://spdx.org/licenses/AGPL-3.0-only.html) · [WakaTime developer API](https://wakatime.com/developers) · [Hackatime docs](https://hackatime.hackclub.com/docs/getting-started/quick-start) · Tandem v2 PRD/TRD (not included in this repository)
