# Tandem interface plan

**Design direction** Warm ivory, deep pine, and a single view of project time  
**Audience** Builders, designers, implementation contributors, and program reviewers  
**Primary prototype task** Check the week's activity, then select a day to see the projects worked on.

The default dashboard shows one tracked-time total, seven daily bars, and a short project list. Use project history for source coverage and interval explanations. Use the submission flow for sampled evidence, consent, and review.

**Credit policy design.** The week view reports elapsed human work. Program submissions show approved human time, eligible unattended runtime, and program credit. The linked prototype displays elapsed time. [Credit rules and worked example](Tandem_Plan.md#91-work-types-and-proposed-weights)

[Dashboard prototype](Tandem_Dashboard.html) · [Tandem execution plan](Tandem_Plan.md)

## 1. Navigation and content ownership

| Place | Member sees | Reviewer sees | Public visitor sees |
|---|---|---|---|
| My week | Tracked time, daily activity, and private project totals | — | — |
| Projects | Project history, Git links, aliases, corrections, notes | — | Shared project fields individually opted in |
| Submissions | Tracked duration, policy rates, shared evidence, approved human time, program credit, appeals and access | Assigned submissions through Program review | — |
| Privacy & sync | Device status, actual data categories and examples, exclusions, sharing grants and access history | Their granted program access and expiration in context | — |
| Program review | Read-only member copy of their decision and shared scope | Only assigned, granted projects, ranges and selected links | — |
| Public profile | Logged-out preview and controls | Same public fields as other visitors, unless separately granted program access | Pseudonymous identity and optional published fields |

Desktop navigation uses Tandem, My week, Projects, Submissions, Privacy & sync, and account controls. The connection state appears in the header. Program review has a distinct authorized shell, with program switcher, review queue and assigned case. Production derives roles from authenticated grants.

Use profile visibility and review permissions as separate operations. A share preview shows its program recipients and time scope. The privacy section exposes existing grants without requiring the user to find original submissions.

## 2. Member screens

### Connect a device

1. Sign in on the web and pair the helper using a short-lived, single-use code.
2. Choose an editor and see which settings will be installed or detected. Existing Hackatime configuration triggers a coexistence check and a choice before edits.
3. Show three small lists headed **On this device**, **Synced to your account**, and **Shared when you submit**. Offer **View exact data** and **Add an exclusion** in place.
4. Connect an optional harness. Show the detected version/capability and an explicit skip. Browser-only AI appears as a coverage limitation with managed manual disclosure later.
5. Run a named synthetic sync check in a test scope. Mark **Connected** when the service receives it. The example stays outside ordinary project totals.

Critical states are helper missing, wrong installation or adapter version, existing configuration, stopped collector, offline pairing, rejected credentials, test sync timeout, and low queue space. Give one next action per failure. Resume the wizard from the failed check. Successful setup lands in My week. The collector starts only after the relevant capture/sync disclosure.

### My week

Use a compact top navigation and a centered content column about 1,000px wide. Put the week range beside **My week**. One activity panel pairs the total with a seven-day bar chart, using a shared zero baseline and showing durations in accessible labels. On narrow screens, stack the total above the chart.

Selecting a day updates the figure and project list. **Show all week** clears the selection. Chart controls work with Enter and Space, visibly indicate selection, and leave focus predictable. Beneath the chart, use plain project rows with the duration aligned right. For production, add week navigation and link project names to their history.

Explain provisional tracking or a connection problem beside the affected total. Keep source confidence, agent timelines, private notes, and sharing permissions reachable in their relevant views. When the account is new or the week is empty, show an explanation and one useful action. The preview uses one fixed synthetic week.

Label the main number **Tracked time**. Use the chart and project rows for elapsed time. Show **Program credit** in a submission after review. Keep work-type breakdowns in the project detail or submission so the week stays scannable.

In the local current week, use an inset panel above the project rows to show the next setup step. Saving a folder confirms the path was added. The panel then waits for a connected editor, confirms the first VS Code observation, and clears once tracked time appears. Show the resume action when capture is paused.

### Project history and Git

Lead with project name, a short builder-supplied description, and linked repo state. Then show weekly trend, a chronological list of intervals and chosen milestones. An interval detail opens in place with tracked, supported and uncertain time, agent overlap and the exact reason labels.

Show **Human-led work**, **AI-directed work**, **Agent running**, and **Needs context** when evidence or a decision supports those labels. Item details distinguish **Research**, **Implementation**, **Debugging**, and **Verification** under human-led work. Mark a device estimate as a suggestion and explain its evidence. Quiet reading and unsupported tools get a **Needs context** label when attribution is unclear.

Provide **Link repository**, **Manage workspace mapping**, and **Review sync details**. Unlinked projects still work. Moving a workspace or resolving a duplicate shows affected time and whether a change is private, provisional, finalized, or tied to a submitted period. Keep the active workspace and project aliases discoverable by the member.

Offer one voluntary private prompt such as **What will you try next?** Milestones are member-created or derived from an explicitly linked release. A weekly private recap can show which project moved forward based on chosen milestones. Skip any judgment about a sufficient amount of time.

### Privacy & sync

| Panel | Included controls |
|---|---|
| Status | Device and adapter health, current project scope, queue age, last sync, pause and resume |
| Data | Exact representative outgoing packet, local timing retention, per-project visibility, exclude and local-only controls |
| Project signals | Per-project switches for **Research activity**, **Editor activity and edit origin**, **AI interaction**, and **Build and test outcomes**. Temporary browser access starts from a builder-selected tab. Show the active project, stop control, and delete control |
| Public profile | Logged-out preview, pseudonymous handle, optional description and selected project links, visibility toggle |
| Reviews | Active and expired grants, program recipient, field categories, date scope, access entries, revoke control |
| Account | Export, device revocation, account deletion with immediate access effect and published purge timing |

Use explicit copy. **On this device** means the activity detail stays in local storage. **Synced** means the shown project totals and bounded timing metadata are available to the member's account. **Shared with reviewers** names a program grant. Put queue and expiry states next to the affected scope. When another tracker is separately installed, show that its settings live in its own application.

In each optional signal control, name the fields, scope, and retention beside the switch. For research, use **Connect this tab to a project** and show the tab connection in the extension while active. Use **Stop tracking this tab** to end access. Keep URL, tab title, page content, and query out of preview and storage. Provide a sample packet with synthetic values so the builder can see what a later reviewer might receive. [Capture contract](Tandem_Plan.md#45-extra-on-device-observations)

## 3. Submit and review

### Submission flow

1. **Select time.** Pick a program, project, and date range. Show tracked human time, unresolved ranges, and evidence expiry. Offer **Include unattended runs**. Preview only the selected project’s candidate run intervals before saving them in the draft. Display the program rates in one compact line, with a link to the policy.
2. **Add context.** Show AI coverage and voluntary disclosure. Ask what the builder researched, debugged or checked when a range needs context. The builder can choose an existing Git, CI, or journal link or add a short note.
3. **Preview what you’ll share.** Freeze time scope and the policy version. Label sampled windows **Random check** or **Coverage gap**. Show the exact totals, evidence fields, links, recipient and expiry. Show **Credit pending review** until a decision. If the scope changes, create a linked draft. Provide the program’s alternate evidence path for missing or declined signals.
4. **Share with reviewers.** Grant access only to the shown evidence. Confirmation identifies recipients and links to sharing controls. Retrying preserves the selection.
5. **Respond.** For clarification, name the interval and question. Let the builder share specific additional evidence or leave the existing scope in place. An appeal identifies the decision and affected time.

Show a short status for drafts, frozen submissions awaiting consent, decisions, appeals, and expired or revoked grants. Keep consent distinct from the automatic selection of windows.

### Review timeline

Show the project, submitted elapsed time, policy version, and selected windows. An expanded row shows editor-supported time, inferred time, known agent overlap, and gaps. Tag evidence with **Device observation**, **Provider observation**, or **Builder context**. Show observed timing and reviewer work classification as distinct fields.

- Start with selected windows. Show how much of the submitted scope they cover and offer **Show all shared intervals**. A wider grant requires a new consent preview.
- Use **Split range** for mixed work. Assign **Human-led**, **AI-directed**, **Unattended execution**, **Idle or blocked**, or **Needs context**. For an unattended run, show observed bounds and allow the reviewer to record the project outcome used to confirm eligibility.
- On a decision, show **Approved human time** and **Program credit** together. The breakdown shows **Approved unattended runtime** and how much credit it earned. The builder can appeal a specific interval or work-type decision.
- If a grant expires mid-session, clear scoped content after the service reports expiry and show permitted follow-up.

### Synthetic review fixture

| Value | Display |
|---|---|
| Project | Bento Engine |
| Member week, Nov 9–15 | 11h 44m tracked in total. Bento Engine 8h 42m, Tiny Radio 1h 46m, Garden Map 1h 16m |
| Selected session | 1h elapsed |
| Tracked and approved human time | 50m |
| Human-led work | 20m project research + 10m independent debugging and verification at 100% = 30m credit |
| AI-directed work | 20m steering at the example rate of 50% = 10m credit |
| Agent execution | 10m eligible unattended runtime at the example rate of 10% = 1m credit |
| Program credit | 41m after review |
| Selected five-minute window | 3m verification and 2m steering. The program credits 4m after review |
| Selected artifact labels | Failed integration check and Fix retry after timeout |
| Selection and provenance | Random check. CI observation timestamp shown alongside device observations |
| Review state | Approved with work-type breakdown |

Synthetic data keeps screenshots, demos, design drafts and usability documents free of real member information.

## 4. Design tokens and behavior

Use the week view as the visual reference. Warm ivory frames a deep pine activity panel. Lichen marks tracked time and day selection.

| Purpose | Token and use |
|---|---|
| Page and activity | Ivory `#f7f5ed` and pine `#1e352c` |
| Ink and secondary text | `#1b2b23` and `#526157` |
| Chart selection | Lichen `#ddeb9c` plus a pressed state and visible outline |
| Typography | Local Georgia for headings and totals. System sans for controls and labels |
| Surfaces | Inset weekly chart, rounded navigation controls, and plain project rows |
| Motion | Short bar transitions and press feedback. Respect reduced motion and keep focus on the active control |

Use labels alongside color states. The chart shows daily durations relative to that week's busiest day. Keep day controls and project names readable at narrow widths and with text expansion. The browser builds the chart from daily totals.

## 5. Prototype acceptance and frontend handoff

### Usability tasks

| Who | Task | Success criterion |
|---|---|---|
| New builder | Connect a test project and use it for five minutes | Finds the resulting time without using a timer and understands provisional status |
| Privacy-conscious builder | Explain default timing and profile visibility | Correctly identifies what stays local, what syncs privately, and what the public page shows |
| Builder with browser AI | Submit a project with editor time and manual AI disclosure | Can proceed through the allowed workflow and explain the coverage label |
| Builder submitting | Share one date range and two evidence links, then inspect or revoke the grant | Correctly names recipients and fields. Shares no unintended period |
| Reviewer | Verify and decide a partly uncertain claim | Finds origin and coverage, checks scope and elapsed ceiling, writes a clear decision |
| Builder reviewing a decision | Explain how 50m of human work and 10m of unattended execution earned 41m of credit | Identifies both rates, the associated intervals, and where to ask for a correction |
| Keyboard-only builder/reviewer | Complete the two primary flows | Logical focus order, usable dialog focus return, accessible date and time labels |
| Returning builder | Find the place to resume a project | Opens a private next step or project directly from the week view |

Ask participants to read what they think will be disclosed before they confirm. Compare their answers to the actual grant. Also test long project names, a zero-project account, no linked Git repo, expired local evidence, partial support, and a large time range. Use synthetic or separately consented data.

### Implementation acceptance

- Stable deep links to projects, submissions and authorized review windows. The account chooses a week from local dates, while the API uses UTC ranges and an explicit timezone.
- Reuse visual styles across the member and reviewer shells. Authorize each view independently. Keep interval and evidence controls where the builder or reviewer acts on them.
- Keep chart labels and standard HTML controls readable when JavaScript has recovered from a reconnect. Prefer normal layout and semantic tables before interactive chart complexity.
- Test all permitted fixture totals, live update handling and caches, role/session expiry, privacy controls, browser widths, focus, screen reader output, reduced motion and web performance on reference Windows hardware.
- Keep fixture-only member-to-review switches outside production. Use server-enforced scoping for real review routes.
- Check that work-type edits update the program credit separately from elapsed time, reject overlapping splits, and preserve the original policy version through appeal.

The week view reads the local journal or a paired account, with sample data when the HTML file is opened directly. The account also has settings and a submission and review flow. Detailed project history and user calibration remain open. [Setup](README.md)
