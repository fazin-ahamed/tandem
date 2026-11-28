# Tandem

Tandem was formerly called Tangle. Code identifiers (the `tangle` executable, `tangle.py`, `TANGLE_*` settings) keep the old name so existing installs keep working. `python poc/tandem.py` is the new entry point. The landing page is in [site/](site/index.html).

Tandem tracks project time while you work. The desktop recorder keeps sparse observations on your device. You can pair it with a private account and share a frozen interval ledger with a named reviewer when you submit a project. [AGPLv3 license](LICENSE)

## Set up in one command

Use Python 3.10 or later. From this folder:

```sh
./setup.sh        # macOS and Linux
.\setup.ps1       # Windows PowerShell
```

Setup lists every change and asks before making it. It copies the recorder to your user data folder, starts it now and at each sign-in, and connects every supported tool it finds. After that, git projects appear on your dashboard the first time a connected tool reports from them, and linked worktrees count toward their main project. `tandem doctor` shows each connection and when it last reported.

| Tool | How setup connects it | Verified with |
|---|---|---|
| Claude Code (and T3 Code) | hooks in `~/.claude/settings.json` | Claude Code 2.1.332, live run |
| Codex (and T3 Code) | hooks in `~/.codex/hooks.json`; **approve them once in Codex under `/hooks`** | Codex 0.172.0, `exec` and `app-server` |
| GitHub Copilot CLI | `~/.copilot/hooks/tandem.json` | Copilot CLI 1.0.117, live run |
| oh-my-pi | extension in `~/.omp/agent/extensions/` | omp 19.2.1, headless and RPC |
| pi | extension in `~/.pi/agent/extensions/` | pi 1.7.0, live run |
| opencode | plugin in `~/.config/opencode/plugins/` | opencode 1.19.0, live run |
| Hermes Agent | marked block in `config.yaml` (asks your consent on first use) | Hermes, live run |
| Cursor agent, Gemini CLI | their hook files | formats from source and docs, no live run |
| Factory Droid, Qwen Code, Kilo, Amp | their hook or plugin files | untested |
| VS Code, Insiders, VSCodium, Cursor, Windsurf and other VS Code editors | Tandem extension, which connects by itself | extension tests; VSIX install in VS Code Insiders |
| JetBrains, Vim, Neovim, Sublime, Zed and other WakaTime plugins | `~/.wakatime.cfg` | WakaTime CLI 2.28.4 |

Live runs used a local stand-in model, so no account or model call was needed. Coverage in everyday projects still needs a pilot.

**Existing WakaTime or Hackatime setups are left as they are.** Add `--also-wakatime` to send editor activity to both. While the Tandem recorder is stopped, WakaTime then delays your other uploads, because it sends to one destination at a time. Tandem ignores the AI-coding heartbeats that WakaTime creates from agent transcripts.

Setup never rewrites a settings file it cannot parse. It backs up a file before changing it, keeps symlinked dotfiles as symlinks, and never approves its own hooks in a tool that asks you to trust them.

Useful options: `--dry-run`, `--yes`, `--only claude,codex`, `--skip hermes`, `--no-auto-projects`, and `--remote` for prompting from another device over SSH or a phone. Run `tandem ignore FOLDER` to stop tracking a project. Run `tandem uninstall` to remove every connection. It keeps your journal unless you add `--purge-data`, and it deletes only files Tandem made. Without the `tandem` command on your `PATH`, use `python poc/tandem.py` instead.

## How agent time counts

- **Productive struggle** is the time you personally spend trying to make something work, or finding out what to do next on your project. Deciding what the AI should build, checking its answer against a requirement, and ruling out a failed approach can all qualify. A test can still be red when you stop.
- While an agent runs, a minute counts when your own activity shows you were there. Agent-only runs are shown and never counted.
- The time from the agent finishing to your next prompt in the same session counts, up to 5 minutes. Two prompts within 150 seconds while you steer a running agent count too. This reply time is **inferred**, never editor-supported.
- If you work on another project between those turns, the reply estimate can resume at the first observed return to the original project. Your next prompt alone gives zero seconds after the switch. The reviewer decides which submitted intervals qualify.
- A session you start fresh has no earlier turn, so one-shot scripts earn no reply time.
- Messages a harness injects, such as task notifications, are not your prompts. On Linux, macOS and Windows, a prompt that arrives after a minute without local keyboard or mouse input isn't counted as yours, where idle time can be read.
- Prompt and reply text never leave the hook process. Only the event, session ID and folder reach the local recorder.

Enable **Tandem: Project Signals** in VS Code User Settings for a bounded reading estimate from focused scrolls and local counts of build and test outcomes. [What gets recorded](poc/README.md#optional-project-signals)

## Try account sync and review

1. Run a disposable PostgreSQL 17 instance with a private password. Set `DATABASE_URL` in your terminal. For example, a test instance on Linux or macOS can be started with Docker.

   ```sh
   export POSTGRES_PASSWORD="$(python -c 'import secrets; print(secrets.token_hex(24))')"
   docker run --rm --name tangle-dev-db -p 127.0.0.1:5432:5432 -e POSTGRES_PASSWORD postgres:17-alpine
   ```

   Set `DATABASE_URL` in the terminal used for the app. Use the same password as the fixture and keep the database bound to loopback.

2. Build the server with Go 1.26 and issue two one-time login codes. Use a private directory outside the database for account deletion markers. Run the commands below from the project root. Each code expires after 15 minutes.

   ```sh
   export DATABASE_URL='postgres://postgres:YOUR_FIXTURE_PASSWORD@127.0.0.1:5432/postgres?sslmode=disable'
   mkdir -m 700 tangle-deletion-journal
   export TANGLE_DELETION_DIR="$PWD/tangle-deletion-journal"
   (cd server && go build -o ../tangle-server .)
   ./tangle-server invite demo-builder
   ./tangle-server invite demo-reviewer
   ./tangle-server reviewer demo-reviewer
   ./tangle-server
   ```

3. Open `http://127.0.0.1:8080`, sign in as the builder, and add a project under **Settings**. In **Devices**, enter a device name and create a pairing code. Open **Account sync** in your private recorder dashboard, paste the code, and load your projects. Choose which folders to map and enable sync. Check **Include up to 30 days of retained time** if you want to sync past activity.

   The server receives project IDs, whole-second intervals, and an editor support flag. It merges matching records from multiple devices and excludes conflicting overlaps. **Account sync** shows queued days and the last successful upload. The recorder retries interrupted uploads automatically. If the device clock moves behind saved activity, uploads wait until it catches up. Use **Sync now** to retry after reconnecting. If the server rejects the device key, disconnect and pair again. Choose whether to include retained time when you pair again.

   Stop uploads with **Disconnect recorder** locally or **Revoke** in account settings. Previously synced data follows account retention and deletion. To change the selected projects, disconnect, revoke the old device in account settings, and create a new code.

4. Open **Submissions**, choose a project and UTC date range, and freeze the claim. The frozen ledger shows how much time had editor support and how much was sampled. Open **How samples were picked** to check the recorded draws for a new claim, or **Other ranges** to inspect the rest of the ledger. If you supplied an exact commit link, use **Check public commit** to have Tandem look up its SHA and committer date on GitHub. The check sends the linked repository and SHA to GitHub. Tandem stores the date recorded in Git and the time of the check. The reviewer uses the actual change and the rest of the evidence to assess eligibility.

   In **Work context**, you can disclose AI use, including browser or cloud tools Tandem may have missed. Use **Add context for review** to explain quiet work or an unsupported workflow. The server saves your note in the private draft. The named reviewer can read it after you share. Neither field changes the hours in the ledger.

   Download the optional evidence request and open **Submission evidence** in your private recorder dashboard. Preview the observation counts and seconds for each sampled window, then copy the packet into the account submission. You can also prepare it with `tangle --state STATE_FOLDER evidence REQUEST.json`. The seconds show editor support, inferred time, and overlap with an observed agent run on this recorder. The packet includes only window totals. The named reviewer sees it after you share the current preview, can select eligible ranges, and records a reason. You can withdraw access at any time. For older recorders, download the version 1 request from the submission.

5. After a decision, use **Request an appeal** to save a private note. The pilot lets the builder enter the handle of a different reviewer already approved by the operator. Use **Share appeal** to grant access to the frozen ledger, attached evidence, first decision, and appeal note for up to seven days. The independent reviewer can uphold or change the approved ranges. The builder can withdraw appeal access and read both decisions. The original submission retention limit still applies.

## Build and verify

- Local checks use `python -m unittest discover -s poc -v`. Install the WakaTime CLI to include the dual-receiver transport test.
- Service checks use `cd server && go test -race -v ./...`. Set `TANGLE_TEST_DATABASE_URL` to a disposable PostgreSQL database to exercise auth, sync, grants and concurrent awards. Set `TANGLE_RUN_SCALE=1` to include the reference workload. The suite creates and drops an isolated schema.
- Build the hosted service with `docker build -f server/Dockerfile -t tangle .`. Set `DATABASE_URL`, set `TANGLE_ORIGIN` to your reverse proxy's HTTPS origin, and mount a private persistent journal directory at `TANGLE_DELETION_DIR`. The container runs as UID and GID 65532. It needs read and write access to that directory. Preserve the public `Host` header and expose only the proxy. The image serves its source archive at `/source`.
- Run `python3 server/benchmark/run.py` on a Linux Docker host with OpenSSL to reproduce the reference HTTPS capacity check. It creates and removes disposable containers with synthetic data. [Benchmark runner](server/benchmark/run.py)
- Run `python3 poc/pilot_replay.py` to compare the recorder and a capped-heartbeat baseline against fixed synthetic work intervals. The replay prints matched, missed, idle, and wrong-project seconds. [Replay runner](poc/pilot_replay.py)
- The build workflow packages a console recorder for Linux, Windows, and macOS. Use the entire bundle from the same OS and architecture. The recorder offers opt-in sign-in startup. Signing and physical low-spec validation remain release gates. [Build workflow](.github/workflows/build.yml)

Use synthetic accounts and activity until the pilot's data policy, age and privacy safeguards, service capacity, and reviewer procedures are approved. Hosted deployments need a private database, monitored retention, and verified backups before accepting real submissions. [Delivery roadmap](ROADMAP.md) · [Open work](TODO.md)

## Deploy the HTTPS ingress

Use [the bundled Nginx configuration](server/ingress.conf) with the private app container on the same Docker network. Give the app the network alias `app`. Mount the config at `/etc/nginx/nginx.conf` and mount certificate files `tls.crt` and `tls.key` from your certificate manager at `/etc/nginx/tangle`, both read-only. Mount `/var/cache/nginx` as a 64 MiB tmpfs for temporary request buffers. Publish host port 443 to proxy port 8443. Reload Nginx after certificate renewal or app container replacement. Keep health and aggregate error monitoring at the edge and check the Go service logs for retention or recovery errors.

The tested starting limits are 1,000 requests per second across one proxy and 20 per second per source IP across sign-in and pairing, with short bursts allowed. Excess requests get HTTP 429. Check sign-in and pairing from a shared school network during staging. Client IP limits use the immediate network peer. If a load balancer sits in front, configure trusted client IP forwarding and repeat the limits test. Request-level logging is disabled in the proxy. Apply the same data policy to any upstream load balancer.

## Restore the hosted database

Keep the deletion journal on persistent storage distinct from PostgreSQL. Back it up independently and preserve every marker. Each marker is an empty file named for a random account UUID. Take your first recoverable PostgreSQL backup after the service binds the journal. Keep database backups encrypted and expire them under your retention policy.

1. Keep the service and proxy offline. Restore PostgreSQL into a private database. Mount the latest deletion journal from the same deployment. The journal must include deletions made after the database backup.
2. Point `DATABASE_URL` at the restored database and `TANGLE_DELETION_DIR` at the journal. Run `./tangle-server prepare-restore` or run the service image with `prepare-restore` as its argument. Fix any error before proceeding. The command replays account deletions, clears browser sessions and login and pairing codes, revokes device keys and reviewer grants, and makes restored profiles private.
3. Start the service and verify access before reopening the proxy. Issue new login codes and device keys. Builders can republish their profiles. Reconcile program awards issued after the backup before resuming approvals.
