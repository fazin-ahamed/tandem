// SPDX-License-Identifier: AGPL-3.0-only
const http = require("node:http");
const { randomBytes } = require("node:crypto");
const { readFileSync } = require("node:fs");
const { homedir } = require("node:os");
const path = require("node:path");
const vscode = require("vscode");

const secretName = "tandem.editor";
const codePattern = /^([1-9][0-9]{0,4}):([0-9a-f]{64})$/;
// Only commands that could be a test, build or lint run go to the recorder, which drops the text after matching.
const mightBeCheck = /test|lint|build|check|spec|jest|mocha|tsc|ruff|mypy|pyright|rubocop|make|tox|nox|phpunit|clippy|vet|verify|compile|package|analyze|cypress|playwright/;

function localRequest(connection, body, focus, route = "/v1/editor-activity") {
  return new Promise(resolve => {
    const request = http.request({
      host: "127.0.0.1",
      port: connection.port,
      path: route,
      method: body ? "POST" : "GET",
      signal: AbortSignal.timeout(900),
      headers: body ? {
        Authorization: connection.authorization,
        ...(focus ? { "X-Tandem-Focus": focus } : {}),
        "Content-Type": "application/json",
        "Content-Length": Buffer.byteLength(body),
      } : { Authorization: connection.authorization },
    }, response => {
      response.resume();
      response.once("end", () => resolve(response.statusCode));
      response.once("aborted", () => resolve(0));
      response.once("error", () => resolve(0));
    });
    request.once("error", () => resolve(0));
    request.end(body);
  });
}

function parseConnection(code) {
  const match = codePattern.exec(code || "");
  if (!match || Number(match[1]) > 65535) return undefined;
  return { port: Number(match[1]), authorization: `Bearer ${match[2]}` };
}

// The recorder writes its port and editor key to this file, readable only by you, so there is nothing to paste.
function recorderFile() {
  if (process.env.TANDEM_STATE) return path.join(process.env.TANDEM_STATE, "editor.code");
  const absolute = value => value && path.isAbsolute(value) ? value : undefined;
  const home = process.env.TANDEM_HOME || (
    process.platform === "win32" ? path.join(process.env.LOCALAPPDATA || path.join(homedir(), "AppData", "Local"), "Tandem")
    : process.platform === "darwin" ? path.join(homedir(), "Library", "Application Support", "Tandem")
    : path.join(absolute(process.env.XDG_DATA_HOME) || path.join(homedir(), ".local", "share"), "tandem"));
  return path.join(home, "state", "editor.code");
}

function localRecorder() {
  try {
    return parseConnection(readFileSync(recorderFile(), "utf8").trim());
  } catch {
    return undefined;
  }
}

async function activate(context) {
  // "off" means you chose Disconnect. A pasted code wins over the local file.
  let saved = await context.secrets.get(secretName).catch(() => undefined);
  const connected = () => saved === "off" ? undefined : parseConnection(saved) || localRecorder();
  let connection;
  let lastSent = Number.NEGATIVE_INFINITY;
  let pending = false;
  let lastViewport = Number.NEGATIVE_INFINITY;
  let viewportPending = false;
  let presencePending = false;
  let typed;
  let lastEdit = Number.NEGATIVE_INFINITY;
  let changing = false;
  let secretRevision = 0;
  let focus;
  let workspace;

  function resetFocus() {
    focus = undefined;
    lastSent = Number.NEGATIVE_INFINITY;
    lastViewport = Number.NEGATIVE_INFINITY;
  }

  function updateWorkspace(editor) {
    // VS Code can report no active editor while opening a file in the same folder.
    if (!editor) return undefined;
    const uri = editor.document.uri;
    const folder = uri.scheme === "file" ? vscode.workspace.getWorkspaceFolder(uri) : undefined;
    const scope = folder?.uri.toString();
    if (scope !== workspace) {
      workspace = scope;
      resetFocus();
    }
    return folder;
  }

  async function samplePresence() {
    if (presencePending || !vscode.window.state.focused) return;
    const editor = vscode.window.activeTextEditor;
    if (!updateWorkspace(editor) || !(connection = connected())) return;
    presencePending = true;
    focus ??= randomBytes(16).toString("hex");
    try {
      await localRequest(connection, JSON.stringify({ file: editor.document.uri.fsPath }), focus, "/v1/presence");
    } finally {
      presencePending = false;
    }
  }

  const presenceTimer = setInterval(samplePresence, 10_000);
  const projectSignals = () => vscode.workspace.isTrusted &&
    vscode.workspace.getConfiguration("tandem").get("projectSignals") === true;

  context.subscriptions.push(
    vscode.workspace.onDidChangeConfiguration(event => {
      if (event.affectsConfiguration("tandem.projectSignals")) resetFocus();
    }),
    vscode.window.onDidChangeTextEditorVisibleRanges(({ textEditor }) => {
      if (!projectSignals() || !vscode.window.state.focused || textEditor !== vscode.window.activeTextEditor ||
          !updateWorkspace(textEditor) || viewportPending) return;
      const now = performance.now();
      if (now - lastViewport < 5_000 || !(connection = connected())) return;
      lastViewport = now;
      viewportPending = true;
      focus ??= randomBytes(16).toString("hex");
      void localRequest(connection, JSON.stringify({ file: textEditor.document.uri.fsPath }), focus, "/v1/viewport")
        .finally(() => { viewportPending = false; });
    }),
    vscode.tasks.onDidEndTaskProcess(({ execution, exitCode }) => {
      if (!projectSignals() || !Number.isInteger(exitCode)) return;
      const task = execution.task;
      const folder = task.scope?.uri;
      const group = task.group?.id;
      if (folder?.scheme !== "file" || (group !== "build" && group !== "test") || !(connection = connected())) return;
      void localRequest(connection, JSON.stringify({
        folder: folder.fsPath, group, success: exitCode === 0,
      }), undefined, "/v1/task-outcome");
    }),
    vscode.window.onDidEndTerminalShellExecution?.(({ execution, exitCode }) => {
      if (vscode.workspace.getConfiguration("tandem").get("checkResults") === false) return;
      const command = execution.commandLine.value;
      if (!Number.isInteger(exitCode) || execution.cwd?.scheme !== "file" || command.length > 8192 ||
          !mightBeCheck.test(command) || !(connection = connected())) return;
      void localRequest(connection, JSON.stringify({ folder: execution.cwd.fsPath, command, exit: exitCode }),
        undefined, "/v1/check");
    }) ?? { dispose() {} },
    vscode.workspace.onDidChangeTextDocument(({ document }) => {
      typed = { document, at: performance.now() };
    }),
    vscode.window.onDidChangeActiveTextEditor(updateWorkspace),
    vscode.window.onDidChangeWindowState(({ focused }) => {
      if (!focused) resetFocus();
    }),
    context.secrets.onDidChange(async event => {
      if (event.key !== secretName) return;
      const revision = ++secretRevision;
      saved = "off";
      const updated = await context.secrets.get(secretName).catch(() => "off");
      if (revision === secretRevision && !changing) {
        saved = updated;
        resetFocus();
      }
    }),
    vscode.commands.registerCommand("tandem.connect", async () => {
      if (changing) return;
      changing = true;
      try {
        const code = await vscode.window.showInputBox({
          title: "Connect Tandem Recorder",
          prompt: "Paste the editor code from your private Tandem dashboard.",
          password: true,
          validateInput: value => parseConnection(value.trim()) ? undefined : "Paste the full editor code.",
        });
        if (!code) return;
        const next = parseConnection(code.trim());
        if (!next || await localRequest(next) !== 200) {
          void vscode.window.showErrorMessage("Tandem could not connect. Start the recorder and copy its current editor code.");
          return;
        }
        await context.secrets.store(secretName, code.trim());
        saved = code.trim();
        resetFocus();
        void vscode.window.showInformationMessage("Tandem connected. Work in a git project to record activity.");
      } catch {
        void vscode.window.showErrorMessage("Tandem could not save the connection in this editor.");
      } finally {
        changing = false;
      }
    }),
    vscode.commands.registerCommand("tandem.disconnect", async () => {
      if (changing) return;
      changing = true;
      secretRevision++;
      const previous = saved;
      saved = "off";
      try {
        await context.secrets.store(secretName, "off");
        void vscode.window.showInformationMessage("Tandem recorder disconnected.");
      } catch {
        saved = previous;
        void vscode.window.showErrorMessage("Tandem could not remove the saved connection. Try again.");
      } finally {
        changing = false;
      }
    }),
    vscode.window.onDidChangeTextEditorSelection(event => {
      const { Keyboard, Mouse } = vscode.TextEditorSelectionChangeKind;
      if (!vscode.window.state.focused || event.textEditor !== vscode.window.activeTextEditor ||
          (event.kind !== Keyboard && event.kind !== Mouse)) return;
      if (!updateWorkspace(event.textEditor)) return;

      const now = performance.now();
      // A keystroke that changed this file just now is your own edit. An agent's edit moves no cursor by keyboard.
      if (event.kind === Keyboard && typed?.document === event.textEditor.document && now - typed.at < 500) {
        typed = undefined;
        if (now - lastEdit >= 10_000 && (connection = connected())) {
          lastEdit = now;
          void localRequest(connection, JSON.stringify({ file: event.textEditor.document.uri.fsPath }),
            undefined, "/v1/hand-edit");
        }
      }
      if (pending || now - lastSent < 5_000 || !(connection = connected())) return;
      lastSent = now;
      pending = true;
      focus ??= randomBytes(16).toString("hex");
      const file = event.textEditor.document.uri.fsPath;
      void localRequest(connection, JSON.stringify({ file }), focus).finally(() => { pending = false; });
    }),
    { dispose: () => clearInterval(presenceTimer) },
  );
}

module.exports = { activate };
