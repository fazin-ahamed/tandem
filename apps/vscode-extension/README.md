# Tandem Recorder

`tandem setup` installs this extension into VS Code, VSCodium, Cursor, Windsurf and other VS Code editors it finds. It connects to the recorder on this computer by itself. Work in any git project and the time appears on your dashboard.

When Roo Code is already active in a trusted local window with one folder, the extension reports root task boundaries, a random task key and the workspace path to your local recorder. It does not open Roo messages. An agent task alone earns no human time. Run `tandem disconnect roo` to disable those records while keeping the editor connection.

To connect by hand, for example to a recorder with a custom data folder, copy the editor code from **Connect VS Code** in your dashboard. Then run **Tandem: Connect Recorder** from the Command Palette.

The extension reports spaced keyboard or mouse cursor movements in focused local project files to the recorder on this device, and says which of the two it was. While a focused local editor remains open, it also asks the recorder every 10 seconds for a local input sample. The recorder stores a presence observation only when the operating system reports input idle for no more than 30 seconds. Presence can support an existing editor heartbeat interval; it adds no time by itself. Missing or unavailable input APIs produce no presence. When the window loses focus, it says so once. Switching workspace folders starts a new tracking period, even in the same window. The extension sends the file path for local project matching. File contents, selection ranges, keystrokes, window titles, and process data stay in the editor or operating system. The recorder drops the file path after matching.

The extension reads the recorder's `editor.code` file, which only your user account can read. A pasted code is saved in the editor's local secret storage. **Tandem: Disconnect Recorder** stops reporting until you connect again.

Install the extension from the matching recorder bundle. When you return to the editor, the next activity carries a new random marker so the recorder can keep the two periods separate. The marker remains on your device.

**Problem loops.** Keyboard and mouse navigation can show that you interacted with the editor, not who wrote a change. The extension does not infer hand edits from nearby file changes or collect their contents. This means a real typed edit still supplies normal supported editor activity when the cursor moves, but no separate proof of authorship. Older extensions could misattribute an external write followed by a keyboard movement. This change does not rewrite previously recorded observations.

**Tandem: Check Results** is on by default: when a terminal command that looks like a test, build or lint run ends, the extension sends the command and its exit status to the recorder on this computer. The recorder keeps the tool's name, such as `npm test`, a hash that tells targets apart, and pass, fail or ran. It drops the command text. Turn the setting off to send none. Terminal results need an editor with VS Code's shell integration.

**Tandem: Capture Health** checks the separate **Review Capture** user setting, which is off by default. Open an existing file in a trusted, tracked workspace and drag to extend a selection. The recorder verifies the file and workspace paths locally. Only repeated mouse selections in the same focused editor can produce a diagnostic interval. The extension retains at most 128 intervals in memory, cleared on focus loss, editing, changing editors, disconnection or disabling. This check never uploads selections or adds time. Run `tandem doctor` for prompt timing.

**Tandem: Private Checks** is a separate user setting, off by default. Once enabled, run a folder-scoped VS Code test or build task with a local file open in that same tracked folder. Use **Tandem: Review a Recent Check Privately** to choose the attempt by number, time and exit result. The scratchpad discards text on leaving the pane. A choice records only a next step and whether a draft edit was observed. Reopen the command in the same project to see it. It never runs a command or changes code. A check result cannot establish which revision was tested.

The editor keeps at most 128 recent attempts for up to 15 minutes in this window. Nothing is uploaded or counted. Paths are verified by the recorder on this computer. Changing the document closes the draft. A fresh binding is required after pause, lock, restart or remapping. The scratchpad does not monitor agent chat, terminals, keys or clipboard contents. An edit indication is a point observation and cannot establish duration or rule out automation.

**Tandem: Project Signals** in VS Code User Settings is off by default. Enable it to estimate reading between nearby changes in the visible part of a focused editor, and count success or failure for folder-scoped build and test tasks. Paths go only to the recorder on this device for project matching. Commands, output, task names and visible line ranges stay in the editor. Inferred time can sync for paired projects. Task counts stay on this device and add zero elapsed time.

The Tandem recorder distribution includes corresponding source and the GNU AGPLv3 license. The source is `apps/vscode-extension/` in the repository.
