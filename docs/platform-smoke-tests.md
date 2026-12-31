# Platform smoke tests: install to first tracked session

One path per platform, each timed. The goal is the same everywhere: from a clean machine to Tandem showing one
tracked project, using only what a new member has (the public release and the install page).

Linux is automated. Windows and macOS are by hand, because they need those machines.

## Check the release references

Run `python3 packaging/release_references.py --check` from the repository root with OpenSSL 3.
After updating the signed release feed, run the same command with `--write` to refresh this guide
and the Linux smoke test. The check reports stale public download links or installer checksums.
It leaves the site, hosted scripts and project README untouched.

## Linux (automated, clean container)

```sh
docker run --rm -i -e TANDEM_VERSION=v3.0.0-beta.27 ubuntu:24.04 \
  sh -c 'cat > /smoke.sh && sh /smoke.sh' < packaging/smoke-linux.sh
```

It installs `curl`, `ca-certificates` and `git` (the installer asks for the first, a project needs the last), makes a
user without sudo, then runs the member steps with a stopwatch: install the release, first run, `tandem setup --yes
--offline`, a first agent session through `tandem hook claude`, `tandem status`, `tandem doctor`. It exits 0 only if the
project is tracked, events are waiting, and Claude Code shows as connected. A plain user can also run it in a disposable Linux environment.
The script uses an isolated HOME and checks that the installed version matches the requested tag.

Measured on v3.0.0-beta.5 (ubuntu:24.04, public release, offline setup): prerequisites 78.5 s (a bare image has no
`curl` or `git`; the installer says "needs curl"), install 2.3 s, first run 6 ms, setup 159 ms, first agent session
8 ms. Install to first tracked session 2.5 s excluding prerequisites. Pairing with a server is not in this number.

## Windows (by hand, PowerShell 5.1 or 7, no administrator)

Start from a fresh user or a clean VM. Write down the time at each numbered step.

1. Open the install page and copy the Windows command, or run:
   ```powershell
   $env:TANDEM_VERSION = 'v3.0.0-beta.27'
   irm https://github.com/fazin-ahamed/tandem/releases/download/v3.0.0-beta.27/install.ps1 -OutFile install.ps1
   powershell -ExecutionPolicy Bypass -File install.ps1
   ```
   Expect: a checksum line, `tandem` in `%LOCALAPPDATA%\Programs\Tandem\bin`, and a PATH hint if that folder is not on
   PATH. SmartScreen may warn: the binary is not signed.
2. In a new terminal: `tandem --version` (expect `tandem v3.0.0-beta.27`).
3. `tandem setup --dry-run`, then `tandem setup --offline --yes`. Expect Claude Code, Cursor, or whatever is
   installed to be listed, and nothing connected that you did not name.
4. Make a folder with a `.git` and one file, open your agent in it, send one prompt that edits the file.
5. `tandem status`: expect `projects 1 tracked` and some waiting events. `tandem doctor`: expect the agent connected.
6. Optional, with the server: `tandem setup` (not offline), approve in the browser, `tandem sync`, then open the
   dashboard and find the project.
7. `tandem uninstall --yes`, then confirm the folder and the agent settings are back as they were.

Report: the time of each step, anything that asked a question you did not expect, any antivirus or SmartScreen prompt.

## macOS (by hand, Apple Silicon or Intel)

1. Terminal route:
   ```sh
   curl -fsSL https://github.com/fazin-ahamed/tandem/releases/download/v3.0.0-beta.27/install.sh | TANDEM_VERSION=v3.0.0-beta.27 sh
   ```
   or the disk image: open `tandem-recorder-<target>.dmg`, start `Tandem.app`, choose System Settings, Privacy &
   Security, Open Anyway when macOS refuses it (the image is not notarized), then answer the dialog before it connects
   any agent.
2. Steps 2 to 7 of Windows, with `~/.local/bin` in place of the Windows folder.
3. Also check: the first start from the disk image copies the program to a stable folder, and a second start prints
   how it is going instead of setting up again.

## What a pass looks like

| Check | Pass |
| --- | --- |
| Install | Checksum verified, no sudo or administrator, nothing edited outside the install folder |
| First run | `tandem --version` prints the release |
| Setup | Lists what it found, changes only what you said yes to |
| First session | `tandem status` shows one tracked project and waiting events within a minute |
| Offline | With no network, nothing is lost: `tandem sync` says it could not connect, events wait, and they arrive when the network is back |
| Uninstall | `tandem uninstall --yes` leaves the machine as it was |
