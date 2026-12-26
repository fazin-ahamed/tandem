# Private recovery trial

Run `tandem recovery` to compare strict-v5 with a V6 estimate for this computer. The default is the last seven 24-hour periods. For a repeatable cutoff, use `tandem recovery --days 7 --until 2026-12-26T00:00:00+04:00`. The command reads one local snapshot. It excludes other devices and older estimates preserved by the server, so it can differ from the dashboard. Never add reports from different devices or overlapping date ranges.

## Try it on a local T3 web tab

1. Use recorder beta.20 or newer. Enable the browser integration in `tandem setup`. Run `tandem recovery --enable` to opt in on this computer. This also starts daily counts of prompt hook outcomes across the connected tools.
2. Verify and unzip the matching browser companion from the recorder release. In Chrome or Edge, enable developer mode in Extensions and choose **Load unpacked**. In Firefox, select the extracted manifest using **Load Temporary Add-on** in `about:debugging`. Reload open T3 web tabs.
3. On a localhost T3 web tab with one active chat column, open the Tandem extension and select **Start on this tab**. The popup shows whether an interaction has reached the recorder. The trial ends on reload, browser pause or **Stop on this tab**.
4. Use `tandem recovery` to check the result. Run `tandem recovery --disable` to revoke local permission and delete trial data. The normal recorder and browser preview controls are separate.

T3 desktop exposes underlying tool hooks here. They cannot identify a selected reply or draft. Desktop reading, unrecognized web layouts, private windows and unavailable input signals remain unsupported. No hook or project is inferred from a timestamp match.

## What changes in the estimate

- Changed lines can contribute to inferred review after a return to the same task on the same device and project. An unrelated editor observation cannot suppress the estimate. Direct activity takes precedence at the actual overlap.
- The browser trial observes repeated trusted edits, wheel interactions or pointer releases on one target. It excludes synthetic dispatch, key repeats, paste and passive scrolling. It requires at least three separated interactions spanning two seconds. A single click, an open tab or an agent completion supplies no duration. A reply can be reviewed without asking another question.
- A gap above five seconds starts over. Each intervening gap contributes at most 1.5 seconds for composing or 2.5 seconds for review. Each observation spans at most 15 seconds. The recorder checks desktop input at both ends and rejects active holds. A previous hold in another draft cannot veto a fresh sequence. Blur, task navigation, clock jumps, pause, detected lock or sleep, daemon restart and project remapping break continuity.
- A verified browser connection cannot prove attention or bind a worktree. All new browser estimates stay unassigned. The calculation takes the smallest additional duration consistent with all the overlapping estimates after accounting for time already credited. This is a conditional estimate. It creates no new official intervals, project assignments or evidence for reviewers.
- Daily hook counts cover whole UTC dates that intersect the requested window. Unresolved means the hook lacked an eligible project. Filtered includes idle and automated prompts. Unknown means uncertain authorship. Timed includes zero. These are diagnostics and carry no penalty.

The browser and recorder still trust programs running as you. A macro producing plausible inputs can mislead this estimate. The trial cannot prove thinking, exclude every automation or recover activity that was never observed. Keep the official policy unchanged until independent labels show more correctly assigned work without extra away credit, errors across projects or duplicate time.
