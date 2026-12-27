# Private recovery trial

Run `tandem recovery` to compare strict-v5 with a V6 estimate for this computer. The default is the last seven 24-hour periods. For a repeatable cutoff, use `tandem recovery --days 7 --until 2026-12-26T00:00:00+04:00`. The command reads one local snapshot. It excludes other devices and older estimates preserved by the server, so it can differ from the dashboard. Never add reports from different devices or overlapping date ranges.

See the [matched replay and adoption criteria](tracking-evidence.md) for the limits of the current evidence.

## Try it on a local T3 web tab

1. The web trial is available from beta.20. Use a matching recorder and browser build for the behavior described here. Enable the browser integration in `tandem setup`. Run `tandem recovery --enable` to opt in on this computer. This also starts private daily counts of prompt outcomes and Playwright summaries across the connected tools.
2. Verify and unzip the matching browser companion from the recorder release. In Chrome or Edge, enable developer mode in Extensions and choose **Load unpacked**. In Firefox, select the extracted manifest using **Load Temporary Add-on** in `about:debugging`. Reload open T3 web tabs.
3. On a localhost T3 web tab with one active chat column, open the Tandem extension and select **Start on this tab**. The popup shows whether an interaction has reached the recorder. The trial ends on reload, browser pause or **Stop on this tab**.
4. Use `tandem recovery` to check the result. Run `tandem recovery --disable` to revoke local permission and delete trial data. The normal recorder and browser preview controls are separate.

## Try T3 Desktop on Linux

Use beta.21 or newer and run `tandem recovery --desktop`. Beta.20 supports the web trial only. The desktop flag opts into the private trial, including the daily counts, and enables a separate Wayland foreground check. It leaves the ordinary window and prompt timing settings alone. The compositor must report both verified recent input and the focused application. Check `tandem doctor` after using the keyboard or mouse.

**With the bundled app**, the recorder looks for one focused `com.t3tools.T3Code` window. Switching away, even briefly, discards the pending group. Within 15 seconds it requires three separated bursts with different spacing, four or more input samples and a release. A continuous hold, a single burst, regularly spaced nudges and an idle window add nothing. Each occupied sample contributes an experimental half second. Mouse movement or activity in the sidebar can qualify, so this gives only an unassigned foreground estimate. It cannot distinguish reading, drafting, project or thread.

**For draft, reply and diff estimates**, use the optional [custom frontend](https://github.com/pingdotgg/t3code/blob/main/docs/user/custom-frontends.md). This is a separate local copy of your installed frontend. A custom frontend has the permissions of the desktop app, including access to conversations and commands. Only trust a build you control. Save any unsent draft before switching.

1. From this repository, install the locked dependencies in `apps/browser-extension`. Run `node apps/browser-extension/desktop.mjs /path/to/resources/app.asar /path/to/tandem/state /absolute/new/private/folder` with the archive from your installed T3 build. The output contains a device-specific trial key. Keep the folder private and outside source control.
2. In T3 Desktop, tap **Alt** and open **View → Use Custom Frontend…**. Choose the generated folder and select **Trust and Use** if you trust the build. This applies to all conversations in that frontend. It uses no extension or debugging port.
3. Use one visible chat column. Run `tandem doctor` after interacting to check the connection and `tandem recovery` to see counts. Pane, foreground and web estimates are combined on one device timeline with existing time accounted for once. Quiet reading is unobserved.
4. **View → Restore Bundled Frontend** removes the pane integration. Run `tandem recovery --disable` to revoke the key, stop private collection and erase the trial rows. Rebuild into a new folder after a T3 update or a new grant. A later recorder release can replace a local trial build.

## Optional task matching

Run `tandem recovery --desktop --scope` to allow the custom desktop frontend to send the local T3 environment and thread IDs, a random selection ID and an observed form submit time to the local recorder. The recorder looks up only active thread and project metadata in the local T3 database. The workspace and worktree must both resolve to the same tracked project. Only keyed identifiers and times survive in the private journal. A submit time describes the form interaction. It cannot identify a later queued run. Remote-only threads, missing metadata and ambiguous views do not qualify. Disable the trial to erase its history and withdraw this permission.

Rebuild the custom frontend from the same version as the recorder to get the latest pane handling. A trusted Send or Enter action and submission on the same form can link a completed draft once after a pause. The pause adds no typing time. A script-only submission, changed selection, loss of focus or expired draft cannot create that link. Draft content and individual keys stay out of the request.

The recorder reports when review leads back to a draft and when you return to the same pane after a separate foreground input burst. Each pair needs two complete segments, at least two seconds of activity each, no more than 180 seconds apart, in the same task, checkout and continuous focus session. Overlapping observations, an unbound pane, a run boundary or a presence change can interrupt a pair. A form submission counts only inside the requested window. These are observations of a sequence. They do not establish a decision or add time between interactions.

For a quick check, `tandem doctor` shows the last input result and counts of completed draft, reply and diff observations over the past 15 minutes. A successful connection can coexist with zero observations. Only matches since the last permission or project reset can confirm current task matching.

## What changes in the estimate

- Changed lines can contribute to inferred review after a return to the same task on the same device and project. An unrelated editor observation cannot suppress the estimate. Direct activity takes precedence at the actual overlap.
- A reply or inline diff needs repeated pointer releases or deliberate navigation. A wheel or navigation key must be followed by movement of its own scroll area within 250 ms. Keyboard navigation in the timeline requires one unambiguous visible reply. Automatic scrolling alone, an unowned floating diff and a single click contribute nothing. A completed sequence survives a quick switch to another pane in the same chat. The new pane starts its own sequence.
- Draft timing requires repeated trusted edits. Paste, synthetic edits and key repeats do not qualify. Each surface needs at least three separated interactions spanning two seconds.
- A gap above five seconds starts over. Each intervening gap contributes at most 1.5 seconds for composing or 2.5 seconds for review. Each observation spans at most 15 seconds. The recorder checks desktop input at both ends and rejects active holds. A previous hold in another draft cannot veto a fresh sequence. Blur, task navigation, clock jumps, pause, detected lock or sleep, daemon restart and project remapping break continuity.
- A connection alone cannot prove attention or bind a worktree. Without task matching, T3 estimates stay unassigned. The calculation takes the smallest additional duration consistent with all the overlapping estimates after accounting for time already credited. This is a conditional estimate. It creates no new official intervals, project assignments or evidence for reviewers.
- Check results cover the exact window. A check without an outcome says only that it ran. Daily hook counts cover all intersecting UTC dates. Prompt counts distinguish missing or unmatched folders, ambiguous workspaces, delayed delivery, missing input history, idle input and automation. Older entries retain their broader categories. A timed prompt can still have zero measured typing.
- Playwright summary counts cover checks without a conclusive exit status. They are a separate local diagnostic. A summary counted there can also appear as a check without a result. Never add the two counts. No command line, output, test name or file path is kept for this diagnostic.

The browser and recorder still trust programs running as you. A macro producing plausible inputs can mislead this estimate. The trial cannot prove thinking, exclude every automation or recover activity that was never observed. Keep the official policy unchanged until independent labels show more correctly assigned work without extra away credit, errors across projects or duplicate time.

## Check a recorded revision

In a tracked checkout, `tandem handoff --task TASK --check-json FILE` validates a recorded JSON file up to 8 MiB. The recorder hashes and parses the same bytes, then keeps a local attempt linked to the matching task and recorded change. A successful result means only that this input parsed as JSON with the stated configuration. It says nothing about another file, a full build or a later edit. Ordinary tool reports remain unverified. No check awards time.

Run `tandem handoff` in the checkout to see the available task and producer when several are active. Use the values it prints. Linked worktrees retain their own checkout identity.

For a manual check, use an interactive terminal in the checkout. For example, run `tandem handoff --source pi --task TASK --manual-file src/page.ts --condition layout` with the producer, task and file from the recorded change. Conditions are `launch`, `layout`, `interaction`, `accessibility` and `regression`.

Test the file yourself and enter `pass`, `fail` or `inconclusive` within ten minutes. A blank answer cancels. A change of input, expired record, pause or detected lock invalidates the attempt. The result stays on this computer as a self-report tied to the file revision. Tandem cannot verify which build ran on another device. The result earns no time.

## Private machine diagnostics

The development recorder adds `tandem recovery --enable --machine`. This enables the local recovery trial and separately allows daily Pi and OpenCode counts. An older trial grant alone does not authorize them. Run `tandem recovery --disable` to erase the trial, including machine counts. To continue without these diagnostics, enable the desired trial again without the machine flag.

The plugin summarizes a matching execution in memory. Only normal start and end pairs within one active grant can contribute counts. An intervening pause, lock, changed mapping or withdrawn grant can discard diagnostics. The recorder stores sums by UTC day, source, tool category and outcome, plus host-reported input and output token totals when available. Missing usage stays unknown. A failed tool does not establish a failed test. An interrupted execution does not establish a human intervention. These local counters confer no credit and are pruned with the journal. Run `tandem doctor --sources-json` for configuration, retained project activity and delivery diagnostics without project names or paths.
