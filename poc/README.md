# Tandem local proof of concept

Run the recorder on a test workspace with Python 3.10 or later. SQLite is included in Python. The recorder listens on loopback, stores filtered observations in a local journal, and prints a local project timeline. Run fixtures before connecting a real workspace.

```sh
python -m unittest discover -s poc -v
```

The tests use disposable files, a local HTTP server, and synthetic Claude Code and Codex hook payloads. The WakaTime integration tests run when the CLI is installed. They use temporary config and send traffic to loopback only.

## Run the recorder

Most people should run [one-command setup](../README.md#set-up-in-one-command). It handles the steps below, including hooks, plugins, the editor extension and sign-in start. The manual steps remain for development.

From the Tandem workspace, use an existing test project and a new private state directory.

```sh
python poc/tandem.py --state /path/to/tandem-state init
python poc/tandem.py --state /path/to/tandem-state serve
```

Use **Add project** in the private dashboard to enter a name and paste the full path to a project folder. The recorder starts matching new events as soon as you add the folder. Existing journals can use the same dashboard control. You can also repeat `--project LABEL ROOT` on `init`. The default port is 8765. Add `--port` after `serve` to choose another. Use `report` to see project totals, source coverage, and the interval timeline. Use `token` to obtain the local-only write credential when configuring a test sender. Use `purge` to remove recorded events. Stop test senders before purging if you want the journal to stay empty.

The recorder prints a private dashboard link. Keep the link private. The dashboard key expires when the recorder exits. Daily totals refresh while the page is visible. To opt in to hosted sync, generate a code in your account's **Devices** settings and paste it into **Account sync** in the local dashboard. Select the folders and optionally include retained time before enabling sync. [Account setup](../docs/self-hosting.md#try-account-sync-and-review)

The recorder compares wall time with an awake clock when it receives a tracked observation. If wall time advances by more than two extra seconds, the recorder keeps a local boundary that prevents it from filling the gap between observations. The clock values and boundary stay on this device.

If a project moves, open **Manage folders**, choose its name, and enter the new path. **Update folder** retains the project's history and account pairing. Capture uses the new path on the next observation. Tandem starts a new interval after the change and discards delayed observations for that project dated before the move. Folder paths stay on the device.

For headless use, generate a device key under **Command-line setup** in the account settings. Run `tandem --state STATE_FOLDER pair SERVER_ORIGIN --map "Local project name" ACCOUNT_PROJECT_ID` and paste the key at the prompt. This command includes retained activity for mapped projects. Run `unpair` to stop local uploads or revoke the key in account settings.

### Pause tracking

Choose **Pause tracking** in the private recorder dashboard to stop new editor and AI observations on that device. The pause survives a restart. Choose **Resume tracking** using the current private link. Time on either side stays separate, and delayed editor heartbeats dated during the pause are discarded. Previously recorded time can still sync. Pause timestamps stay in the local journal.

AI hooks can write to the journal when the HTTP server is stopped. To pause from a terminal, run `tandem --state STATE_FOLDER tracking pause`. Use `tracking status` to check the saved state and `tracking resume` to resume. These commands use the same pause as the dashboard and work without the server. For a source install, replace `tandem` with `python poc/tandem.py`.

### Start at sign-in

Store the bundle or source directory at a stable path. After setup, `tandem --state STATE_FOLDER autostart enable` installs a per-user entry for the next sign-in. `tandem --state STATE_FOLDER dashboard` prints the running recorder's private link. Use `autostart disable` to remove the entry. Stop any running instance separately. For a source install, replace `tandem` with `python poc/tandem.py`.

### Remove Tandem from this device

1. Run `tandem --state STATE_FOLDER tracking pause`, then `tandem --state STATE_FOLDER autostart disable` if you enabled startup. Stop the recorder if it is running.
2. In VS Code, run **Tandem: Disconnect Recorder** and uninstall **Tandem Recorder**. Remove the Tandem command entries you added to Claude Code, Codex, Cursor, or other harness configs. For WakaTime, remove the Tandem URL and its credential while keeping your other tracker settings.
3. If you paired this device, run `tandem --state STATE_FOLDER unpair` and choose **Revoke** next to the device in account settings. Previously uploaded time stays in the account.
4. Remove the extracted bundle. Keep the state directory if you want to retain your local journal. To erase local setup and history, delete the exact directory you passed to `--state`.

## Connect a test sender

### WakaTime-compatible editor input

Use a separate test config and a separate WakaTime home for command-line tests. Substitute the token from the local `token` command.

```ini
[settings]
api_url = http://127.0.0.1:8765/api/v1
api_key = <local-token>
sync_ai_disabled = true
```

An editor must send a file heartbeat with an absolute path under a configured root for this fixture. Tandem uses the path in memory to find its project. Hidden or opaque filenames, URLs, ignored folders, and files outside all configured roots are acknowledged without recording. Keep settings that protect your existing tracker. Test any compatibility changes using a separate config.

WakaTime CLI v2.28.4 sent one heartbeat to each of two isolated loopback backends using `[api_urls]`. This verifies the tested CLI transport with both endpoints online. The default send throttle is 120 seconds, so connection freshness can differ from when a user worked. The tests set the throttle to zero in the temporary invocation. The test configuration also disables upstream AI transcript processing. [WakaTime CLI usage](https://github.com/wakatime/wakatime-cli/blob/v2.28.4/USAGE.md#api-urls-section)

In a separate outage test, stopping the secondary endpoint caused WakaTime to queue heartbeats and temporarily postpone sends to both endpoints. After its initial backoff elapsed, both receivers got all four test heartbeats. Keep dual reporting opt-in during the pilot and test recovery with the editor versions builders actually use.

### Claude Code and Codex

For an opt-in test project, place the relevant example under the harness's project config. Substitute an absolute path to Python, the recorder script, and your state directory. Each harness runs its command on `UserPromptSubmit` and `Stop`, with the same command configuration for both events. For Claude Code, one-command setup also adds the command to `PostToolUse` and `PostToolUseFailure` with `"matcher": "Bash"` and `"async": true`, for [problem loops](../docs/productive-struggle.md). The hook reads the command, keeps only a recognised test, build or lint result, and drops the rest before anything leaves its process. The command consumes JSON on stdin and exits without output. Review and trust the hooks before use.

Claude Code project config is `.claude/settings.json`. Replace or merge only with changes you intend to make.

```json
{
  "hooks": {
    "UserPromptSubmit": [
      { "hooks": [{ "type": "command", "command": "\"/path/to/python\" \"/path/to/poc/tandem.py\" --state \"/path/to/state\" hook claude" }] }
    ],
    "Stop": [
      { "hooks": [{ "type": "command", "command": "\"/path/to/python\" \"/path/to/poc/tandem.py\" --state \"/path/to/state\" hook claude" }] }
    ]
  }
}
```

For Codex, place the same structure in the trusted project's `.codex/hooks.json` and replace `hook claude` with `hook codex`. Open Codex in that project, review the commands in its hook prompt, and approve them. Codex CLI 0.166.0 ran the approved project hooks in both its terminal interface and a later `codex exec` run against a loopback model fixture. Harness coverage in ordinary projects still needs a pilot. [Claude Code hooks](https://code.claude.com/docs/en/hooks) · [Codex hooks](https://learn.chatgpt.com/docs/hooks)

### Cursor and other harnesses

For a test project, add the following to `.cursor/hooks.json`. Replace the paths with the absolute paths to the recorder binary and state folder. Merge these entries if the project already has hooks, then open the trusted project in Cursor. [Cursor hook setup](https://cursor.com/docs/hooks)

```json
{
  "version": 1,
  "hooks": {
    "beforeSubmitPrompt": [{ "command": "\"/path/to/tandem\" --state \"/path/to/state\" hook cursor" }],
    "stop": [{ "command": "\"/path/to/tandem\" --state \"/path/to/state\" hook cursor" }]
  }
}
```

Use one registered workspace, or roots that all belong to the same registered project. Tandem pairs agent starts and stops by project and generation. Hooks with an unknown workspace or missing generation ID create no observations. The journal keeps pseudonymous IDs instead of the identifiers received from Cursor. Fixture tests cover this flow. Cursor CLI 2026.11.19-f005e9d started in an isolated workspace, but required sign-in before running the hooks. An authenticated session still needs verification.

Other adapters can send one bounded v1 JSON message to `tandem --state STATE_FOLDER hook adapter` on stdin. Send one start and one stop only when the harness observes those boundaries. Use a stable local session identifier for the pair. Optional fields are rejected. The project path and raw session ID are discarded after matching and pseudonymization.

```json
{
  "version": 1,
  "source": "my-harness",
  "phase": "start",
  "project_path": "/absolute/path/to/registered/project",
  "session": "same-id-at-start-and-stop"
}
```

### VS Code editor activity

1. Start a packaged recorder, open its private dashboard, and add your project.
2. Open **Connect VS Code** and download **Tandem Recorder**. In the VS Code Command Palette, run **Extensions: Install from VSIX…** and select that file.
3. Copy the editor code from Tandem. Run **Tandem: Connect Recorder**, paste the code, and open a file in your tracked folder. Edit or move the cursor a few times over 10 seconds. **VS Code activity received** confirms that an observation reached the recorder. Two observations within 45 seconds in the same focused editor window can support a recorded interval. Check **Tracked time** to confirm it counted.

VS Code saves the local connection in its secret store. Run **Tandem: Disconnect Recorder** to remove it. Connect again if the recorder changes ports or uses a different state directory. The extension sends a file reference to loopback when VS Code reports keyboard or mouse selection activity in a focused local workspace. It also checks focused presence every 10 seconds. On those checks, the recorder samples local OS input and stores an observation only when input has been idle for no more than 30 seconds. Tandem drops the path after project matching. Selection ranges, typed text, file contents, window titles, and process data are not collected.

Install VS Code extension version 0.5.0 from the current recorder bundle. The extension generates a new random marker when activity resumes after losing window focus or changing workspace folders. Opening another file in the same workspace folder preserves the current marker. The marker stays in the local journal and expires with the observations.

### Optional project signals

In VS Code User Settings, enable **Tandem: Project Signals** (`tandem.projectSignals`). It starts off and is available in trusted workspaces.

- **Reading estimate.** When the visible part of a focused file changes, the extension can send its path and a random focus marker to the local recorder. The recorder uses the path to match an already tracked project, then discards it. It accepts an observation only if the OS reports input within the last two seconds. Two observations at most 20 seconds apart in the same focus period can add inferred time. Focus or project changes break the estimate. During a known agent run on that project, these observations alone earn zero seconds. Visible line ranges stay in the editor.
- **Build and test outcomes.** The extension reports exits from VS Code tasks in the build or test group that are scoped to a local workspace folder. The recorder uses the folder to match an existing project root and increments that day's successful or unsuccessful count. The local dashboard and `report` show totals for the most recent 30 UTC calendar days. An exit is independent of who ran the task and adds zero time.

A build or test task's pass or fail also joins [problem loops](../docs/productive-struggle.md), as `build task` or `test task`. The recorder keeps task counts on this device and drops command text, task names, output, and individual exit codes. Opt-in sync can include the inferred reading interval using the usual start, end, project ID and support flag. Raw viewport observations and task counts stay on the device, including when you prepare a reviewer packet. Turning the setting off stops new collection. The recorder expires retained data under its normal retention policy.

For a source checkout, package the VSIX using the editor extension step in the [build workflow](../.github/workflows/build.yml), then restart the recorder. On Linux, build the Wayland input helper with the workflow's Linux input-helper step. A missing helper or unsupported OS input API disables presence observations without disabling other capture.

To check the focus boundary, use a fresh local journal and a test file. Move the cursor twice at least five seconds apart, spend about twelve seconds in another window, then move the cursor twice again. Run `tandem --state STATE_FOLDER report` and compare the two `human_supported` intervals with your separately timed actions. The gap between the editor visits should carry zero supported time.

## Interpret the report

- `loops` lists problem loops: each failing check, its runs, what changed between them and who ran each one. `struggle_ms` is your counted time inside loops where an attempt was yours. Neither changes tracked time. [Rules](../docs/productive-struggle.md)
- A same-project editor bridge can account for up to 150 seconds between adjacent observations. Its time is tracked with uncertain human attribution.
- Reply time is inferred. Within one harness session and project, the span from an agent stop to your next prompt can count when it is at most 300 seconds. Two prompts can span at most 150 seconds. Pauses, sleep and folder moves break it. A human turn, direct editor action, or focused presence on another project interrupts the estimate. A later observation of your return can support the remaining time up to your reply, within the original cap. Independent editor spans still count on either project. Policy `poc-10` adds the optional reading estimate described above.
- A prompt that starts with a harness's automatic-message marker, or arrives after 60 seconds without local input (where idle time can be read, unless setup used `--remote`), starts an agent run without a human turn. Subagent events are ignored.
- WakaTime heartbeats with the `ai coding` category or AI fields are acknowledged and dropped.
- With automatic projects on, a git checkout registers the first time a tool reports from it. Hidden folders, vendored folders, temporary folders and your home folder are skipped. Linked worktrees count toward their main checkout.
- Focused VS Code presence with input idle for at most 30 seconds can corroborate existing editor heartbeat intervals up to 300 seconds apart. Presence bridges at most 45 seconds in one focus period and never creates time without editor observations. Longer idle input, unavailable input APIs, focus changes, pause, folder moves, and sleep boundaries do not create presence support.
- Two explicit editor interactions can corroborate up to 45 seconds in one focus period. A direct interaction or submitted prompt in another project breaks an inferred heartbeat bridge. A prompt in another project also breaks a direct bridge. A single prompt, test result, or commit adds zero elapsed time.
- Generic editor heartbeats during known same-project agent activity produce an uncertainty annotation. Independently observed editor interactions or focused presence with recent input can still support concurrent human time. Agent time is reported separately. An unmatched start produces up to 150 seconds of uncertainty. If another prompt starts a turn with the same harness, project, and session, the old uncertainty window ends by the new start and the next stop closes the new turn. Observations timestamped ahead of receiver time remain in the journal and are reported as clock uncertainty.
- An opaque ID connects observations to a locally configured root. The journal stores source categories, times, project IDs, and pseudonymous harness session IDs. Exact project roots and labels belong to local setup settings. Entries expire after 30 days, subject to recorder operation.
- The SQLite journal uses OS file permissions. Device-level encryption and Windows ACLs depend on where you place the state directory. Treat reports as private. A modified client can send incorrect observations.
- The local recorder works without an account. The optional service has frozen sampling, scoped reviewer access, and decision recording. Installer UX, live harness calibration, and measured cross-platform performance remain release work. [Tandem execution plan](../Tandem_Plan.md)

[GNU AGPLv3 license](../LICENSE)
