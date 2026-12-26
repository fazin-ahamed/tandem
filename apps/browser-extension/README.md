# Tandem browser extension

A small companion for the Tandem recorder on this computer. While you test a localhost preview or read development
documentation in the focused tab, it tells the recorder that the work is happening, so that time counts. It sends
nothing to any server. The only destination is the recorder, through Chrome or Firefox native messaging.

This extension is not published to any store. Load it from a local build or unzip the matching companion from the recorder release.

## What is sent

The standard probe sends slices of focused time of up to 15 seconds to the native host `surf.fazin.tandem`.

| Page | Message fields | Example |
| --- | --- | --- |
| localhost, 127.0.0.1, [::1] (http or https) | `kind: "preview"`, `port`, `ms`, `interaction_age_ms` | port 5173 |
| A documentation site you turned on | `kind: "research"`, `category: "docs"`, `ms`, `interaction_age_ms` | category only |
| An AI chat site you turned on | `kind: "research"`, `category: "ai_chat"`, `ms`, `interaction_age_ms` | category only |
| Status check (popup only) | `type: "status"` | no page data |

`ms` is how long the tab was focused and visible in the slice (1000 to 15000). `interaction_age_ms` is the time since
your last click, key press, wheel, touch or scroll in that tab. Only the time is kept, never which input.

Never sent: the address, the host name of a documentation or AI site, page titles, page content, key codes,
coordinates, cookies or history. A documentation site is reported only as the category `docs`.

## Optional T3 web trial

See [private recovery](../../docs/recovery.md) for the two opt-in steps. On supported localhost tabs, the additional probe checks interface markers for the active composer, reply or diff. It sends the recorder a surface category and a start time, then a short-lived binding, elapsed milliseconds and estimated activity milliseconds. The recorder checks independent desktop input and keeps private estimates separate from uploaded activity. The trial does not read text, send identifiers from the page or change the standard preview rules.

## When a slice is sent

- The tab is the active tab of the focused window, and the page is visible and has focus.
- You used the page recently: a trusted input within the last 60 seconds of the slice end.
- The window is not private. Private windows are never counted, and Chromium builds declare `incognito: not_allowed`.
- Tracking is not paused, in this browser (popup switch) or in the recorder.

A tab left open in the background sends nothing. If the recorder is not installed or not reachable, the slice is dropped
and retried later with a backoff (5 s, doubling, up to 5 minutes). Nothing is queued.

## Permissions

- `nativeMessaging`: talk to the recorder on this computer.
- `storage`: keep the pause switch and short-lived per-tab counters (session storage, cleared when the browser closes).
- `scripting`: attach the page probe to a documentation or AI site after you turn that site on.
- `permissions`: show and change the per-site switches.
- Host access: localhost, 127.0.0.1 and [::1] by default. Each documentation and AI site is an optional permission you
  turn on individually in the popup. All are off at first. No `<all_urls>`, no `tabs`, no `history`, no `webRequest`.

The extension makes no network requests. The extension page CSP is `script-src 'self'; object-src 'none';`.

## Build

Requires Node 22 and pnpm 11.7.0. Versions are pinned exactly in `package.json`.

```sh
pnpm install
pnpm typecheck
pnpm test
pnpm build:chrome    # .output/chrome-mv3
pnpm build:firefox   # .output/firefox-mv3
```

## Load it (unpacked)

Chrome or Edge:

1. Run `pnpm build:chrome`.
2. Open `chrome://extensions` (or `edge://extensions`) and turn on Developer mode.
3. Choose "Load unpacked" and select `.output/chrome-mv3`.
4. The extension ID is `mckigbklgahfapgccbfcojpppngappjd`. The recorder's native host manifest must allow that ID.

Firefox:

1. Run `pnpm build:firefox`.
2. Open `about:debugging#/runtime/this-firefox`, choose "Load Temporary Add-on", and select
   `.output/firefox-mv3/manifest.json`.
3. The add-on ID is `tandem@fazin.surf`. The recorder's native host manifest must allow that ID.

The recorder installs its native host manifest for `surf.fazin.tandem`. Without it, the popup shows "Not connected" and
nothing is sent.

## Popup

Shows the connection to the recorder, whether this tab is counted and why not (taken from the recorder's reply or from
the extension's own check), the pause switch, and one switch per documentation or AI site.

## Known limits

- Focus is what the browser reports. Some Linux setups without a window manager report window focus late.
- A localhost page on the recorder's own port range (8765 to 8784) is not counted. The dashboard's dev server port
  cannot be told apart from a preview by its URL, so it is counted as a preview.
- Pointer movement alone does not count as interaction. Clicks, presses, wheel, touch and scrolling do.
- Not verified in a real browser session: granting a documentation or AI site from the popup (the browser's permission
  prompt needs a person), and Firefox at runtime (the Firefox build is produced and typechecked only).
