# Tandem desktop and widget

Open Tandem for today’s hourly breakdown, the current session, sync controls and a connection report. Use the widget for a quick glance, timed pauses and reviewing work held during a pause.

Overview, Sessions, Leaderboard and Settings open in a separate dashboard window. Sign in there once. Local HTTP dashboards open in the browser. On Hyprland, install GTK3 layer shell for a top-right popup below the bar. Without it, the normal widget window opens.

It reads `tandem widget` every 5 seconds and pauses and resumes through `tandem pause` and `tandem resume`, so the
recorder stays the only program that touches its journal. It finds `tandem` through `TANDEM_BIN`, beside its own
executable, in `~/.local/bin`, or on the `PATH`.

## Work done while paused

While paused, the recorder holds what it sees on this computer and sends none of it. Once at least 2 minutes are
held, the panel opens and asks: add it and resume (the pause is ended where that work began), resume without it (it
is deleted), or keep paused (it asks again after 10 more minutes). No text is read for features while paused.

## Installing

Releases put `tandem-tray` in the same archive as `tandem`, and the installers copy it beside `tandem`.
`tandem setup` then copies it next to the installed recorder, starts it, and adds a sign-in entry
(`tandem-tray --hidden`): a desktop file in `~/.config/autostart` on Linux, a LaunchAgent on macOS, a `Run` value
on Windows. `--remote`, or no desktop, skips it; `tandem uninstall` removes it.

## Build and run

```sh
pnpm install
pnpm tauri dev                      # with the Vite dev server
pnpm tauri build --debug --no-bundle  # a debug binary with the page built in
pnpm tauri build                    # installers
```

Linux needs WebKitGTK 4.1 and libayatana-appindicator. Interactive setup opens the app after pairing. On Linux it also installs a Tandem launcher with a Show widget action. The tray menu offers Open Tandem, Show widget, Open dashboard and Quit.

Run `tandem-tray` for the app, `tandem-tray --widget` for the compact panel or `tandem-tray --hidden` at login. Both windows share one running instance. Target only the window titled `Tandem widget` when setting floating window rules.
