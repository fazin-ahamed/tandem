# Tandem tray widget

A small desktop app that sits in the system tray: today's counted time on this computer, the sitting going on now,
pause and resume, and a question when you work while paused.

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

Linux needs webkit2gtk 4.1 to build and libayatana-appindicator to show the tray icon. Started from an app menu the
panel opens; `tandem-tray --hidden` starts in the tray only, for login. Opening it again shows the running one.

On Linux the tray icon opens a menu (Show Tandem, Open dashboard, Quit), because desktops there don't report clicks.
On Hyprland, a window rule places the panel:

```
windowrule = float, class:^(tandem-tray)$
windowrule = size 348 560, class:^(tandem-tray)$
windowrule = move 100%-360 44, class:^(tandem-tray)$
windowrule = pin, class:^(tandem-tray)$
```
