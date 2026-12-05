# Launch plan: easy install, then Hack Club sign-in

[Back to the v3 build record](v3-build.md)

Written 5 December 2026. Goal: a Hack Clubber installs Tandem in a few minutes without Rust, signs in with Hack Club and sees their own hours. Hack Club setup is on hold until there's something easy to install.

## Where it stands

| Piece | State |
| --- | --- |
| Server | v3 runs at `https://app.tandem.fazin.surf` since 5 December 2026, on a new Neon project `tandem-v3`. Rollback to the old service: `cutover.sh ... rollback` |
| Hack Club sign-in | Switched on with a real app. A first sign-in creates the account, so no invite is needed. No full sign-in has been checked yet |
| Dashboard | Labelled beta. Has an **Add this computer** page and a day timeline |
| Recorder | `v3.0.0-beta.2` pre-release: five targets plus unsigned macOS `.dmg` files, pairing with `app.tandem.fazin.surf` by default. Only the Linux installer has run |
| Landing page | New design in `site/`, not deployed. `tandem.fazin.surf` still shows the old product |
| Signing | None. macOS and Windows warn on first run |
| VS Code extension | `poc/vscode`, not published |
| Browser extension | `apps/browser-extension`, not in any store |

## Order of work

Each step depends on the ones above it.

### 1. A staging server (done)

First deployed on its `run.app` address, which stopped answering once the domain moved.

- Cloud Run answers `/healthz` itself on `run.app` addresses, so the scripts check `/health`.
- Still to run: the rest of the checks in the Cloud Run guide, signed in.

### 2. Install without Rust or flags (built)

The recorder's default server (`TANDEM_DEFAULT_SERVER` at build time), setup on a double click, the **Add this computer** page, `--version` printing the tag, the macOS `.dmg` and the `v3.0.0-beta.2` pre-release. GitHub doesn't count a pre-release as "latest", so the page pins `TANDEM_VERSION`.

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

### 6. Hack Club sign-in (switched on)

Left to check: sign in for real, sign in again, disconnect, and delete a test account. The client secret is in Secret Manager as `tandem-v3-hackclub-client-secret`.

### 7. Domain (moved)

Moved ahead of steps 3 and 4 by the owner's choice. The old Python recorder no longer syncs, and old accounts and hours didn't come across, so tell current users and give them the install page.

Next: deploy the new landing page and update the README, which still says hosted Tandem uses invite codes.

## Can start now

Step 3, and the sign-in checks in step 6. Goals with reminders (from the competitor comparison) need no new data and can run alongside.
