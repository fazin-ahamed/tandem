# Launch plan: easy install, then Hack Club sign-in

[Back to the v3 build record](v3-build.md)

Written 5 December 2026. Goal: a Hack Clubber installs Tandem in a few minutes without Rust, signs in with Hack Club and sees their own hours. Hack Club setup is on hold until there's something easy to install.

## Where it stands

| Piece | State |
| --- | --- |
| Hack Club sign-in | Built and tested against a mock provider. No Hack Club app is registered. A first sign-in creates the account, so no invite is needed |
| Dashboard | Labelled beta. Asks for a code only when Hack Club sign-in is off, or at `/login?with=code` |
| Server | Not deployed. Scripts in [deploy/cloudrun-v3](../deploy/cloudrun-v3/README.md) |
| Recorder | Release workflow builds five targets and drafts a release. No v3 release exists. Only the Linux installer has run |
| Signing | None. macOS and Windows warn on first run |
| VS Code extension | `poc/vscode`, not published |
| Browser extension | `apps/browser-extension`, not in any store |

## Order of work

Each step depends on the ones above it.

### 1. A staging server

Deploy `tandem-v3` on its `run.app` address. The old service and `app.tandem.fazin.surf` stay as they are.

- **Needs from the owner:** the Google Cloud project ID and a new Neon database.
- **Done when:** the checks in the Cloud Run guide pass.

### 2. Install without Rust or flags

Code work, none of it needing accounts:

1. Give the recorder a default server, so `tandem setup` pairs without `--server`. Keep the flag for self-hosters, and a way to set up without pairing.
2. Add an "Add this computer" page to the dashboard: pick the system, show the download, read and run steps from [packaging](../packaging/README.md), and show when the first activity arrives. Show it on My week while no device is paired.
3. Make `--version` print the release tag.
4. Publish `v3.0.0-beta.1`. GitHub doesn't count a pre-release as "latest", so the page must pin `TANDEM_VERSION`.

- **Done when:** a clean Linux user account goes from the page to counted time without a terminal command beyond the ones shown.

### 3. Real machines

- Windows x86_64, macOS on both CPUs and one more Linux desktop: install, setup, pairing, sleep, lock, offline replay, uninstall.
- A live Claude Code session, to confirm line and token counts. Their input shapes come from fixtures so far.
- Known gaps to close or state on the install page: Windows and macOS screen lock, and the Windows browser host.

- **Needs from the owner:** those machines, or testers who have them.

### 4. Remove the warnings

| What | Needs |
| --- | --- |
| macOS signing and notarization | An Apple Developer Program membership (USD 99 a year) |
| Windows signing | A code signing certificate or signing service. Not priced yet |
| Native packages (`.pkg`, `.msi`, `.deb`) that run setup | Follows signing |
| VS Code extension on the Marketplace and Open VSX | A publisher account on each |
| Browser extension in the Chrome and Firefox stores | A developer account on each. Store IDs must match the ones the native host allows |

### 5. A desktop app, if testers need it

The recorder already starts itself and has no window. Build a small tray app only if testing shows people can't tell whether it's recording or can't pause it: status, today's time, pause, open dashboard, and "Add this computer". It drives the existing `tandem` binary and adds no second recorder.

### 6. Turn on Hack Club sign-in

1. Create an app in Hack Club Auth developer mode.
2. Register the redirect URI: the staging address first, then `https://app.tandem.fazin.surf/api/v1/auth/hackclub/callback`.
3. Set the client ID and secret on the server. The secret goes into Secret Manager through hidden input, never into a file or a chat.
4. Sign in for real, sign in again, disconnect, and delete a test account.

The sign-in can be tried earlier on one computer with a `http://127.0.0.1:8080/api/v1/auth/hackclub/callback` redirect URI, if Hack Club accepts a local one.

### 7. Move the domain

Only after steps 2, 3 and 6. Moving stops the old Python recorder from syncing, and old accounts and hours don't come across, so tell current users first and give them the install page. `cutover.sh rollback` undoes the domain change.

Then update the landing page and README, which still say hosted Tandem uses invite codes.

## Can start now

Step 2, items 1 to 3. Goals with reminders (from the competitor comparison) need no new data and can run alongside.
