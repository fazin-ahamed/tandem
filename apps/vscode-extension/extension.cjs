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
      response.once("end", () => {
        const binding = response.headers?.["x-tandem-binding"];
        resolve(route === "/v1/review-binding" && response.statusCode === 200 && /^[0-9a-f]{32}$/.test(binding)
          ? binding : response.statusCode);
      });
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

// In-memory diagnostics only. Do not infer time from focus, scroll, keyboard or an isolated click.
// Positions are compared in the editor and never leave it. Only paths go to the loopback verifier.
function reviewProbe(connected, disconnected) {
  let gesture, generation = 0, nextProbe = 0;
  const intervals = [];
  const enabled = () => vscode.workspace.getConfiguration("tandem").get("reviewCapture") === true;
  function clear() {
    generation++;
    nextProbe = 0;
    gesture = undefined;
    intervals.length = 0;
  }
  async function bind(editor) {
    if (!enabled() || disconnected()) return "disabled";
    const file = editor?.document.uri;
    const folder = file?.scheme === "file" && vscode.workspace.getWorkspaceFolder(file)?.uri;
    if (!vscode.workspace.isTrusted || folder?.scheme !== "file" || !vscode.window.state.focused ||
        editor !== vscode.window.activeTextEditor) return "unsupported";
    const connection = connected();
    if (!connection) return "offline";
    const result = await localRequest(connection, JSON.stringify({ file: file.fsPath, folder: folder.fsPath }),
      undefined, "/v1/review-binding");
    if (typeof result === "string") return { id: result };
    if (result === 409) return "disabled (paused or locked)";
    if (result === 422) return "unsupported (no exact tracked folder)";
    return !result || result === 401 || result >= 500 ? "offline" : "unsupported";
  }
  function select({ textEditor, selections, kind }) {
    const point = selections?.length === 1 && selections[0];
    if (!enabled() || disconnected() || !vscode.workspace.isTrusted || !vscode.window.state.focused ||
        textEditor !== vscode.window.activeTextEditor || kind !== vscode.TextEditorSelectionChangeKind.Mouse ||
        !point || point.isEmpty) {
      gesture = undefined;
      return;
    }
    const now = performance.now(), wall = Date.now();
    // A long drag can fire dozens of updates per second. Bound verification traffic.
    if (now < nextProbe) return;
    const last = gesture;
    const gap = now - (last?.now ?? now);
    if (!last || textEditor !== last.editor || !point.anchor.isEqual(last.anchor) || point.active.isEqual(last.active) ||
        gap <= 0 || gap > 500 || Math.abs(wall - last.wall - gap) > 100) {
      gesture = { editor: textEditor, anchor: point.anchor, active: point.active, now, wall, start: now, count: 1, binding: bind(textEditor) };
      return;
    }
    last.now = now;
    last.wall = wall;
    last.active = point.active;
    if (++last.count < 3) return;
    gesture = undefined;
    nextProbe = now + 500;
    const epoch = generation;
    void Promise.all([last.binding, bind(textEditor)]).then(([start, end]) => {
      if (epoch !== generation || !enabled() || !vscode.window.state.focused ||
          textEditor !== vscode.window.activeTextEditor || !start.id || start.id !== end.id) return;
      intervals.push({ project: start.id, start: last.start, end: now });
      if (intervals.length > 128) intervals.shift();
    });
  }
  async function health() {
    const epoch = generation;
    const status = await bind(vscode.window.activeTextEditor);
    if (epoch !== generation) return;
    const count = intervals.filter(row => row.project === status.id).length;
    const message = typeof status === "string" ? status :
      count ? `recorded (${count} local selection intervals in this editor)` : "enabled, no selection interval observed yet";
    void vscode.window.showInformationMessage(`Review capture is ${message}. This check adds no hours. Run tandem doctor for prompt timing.`);
  }
  return { clear, select, health };
}

async function activate(context) {
  // "off" means you chose Disconnect. A pasted code wins over the local file.
  let saved = await context.secrets.get(secretName).catch(() => undefined);
  const connected = () => saved === "off" ? undefined : parseConnection(saved) || localRecorder();
  const review = reviewProbe(connected, () => saved === "off");
  let connection;
  let lastSent = Number.NEGATIVE_INFINITY;
  let pending = false;
  let lastViewport = Number.NEGATIVE_INFINITY;
  let viewportPending = false;
  let presencePending = false;
  let changing = false;
  let secretRevision = 0;
  let focus;
  let workspace;

  function resetFocus() {
    review.clear();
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
    vscode.commands.registerCommand("tandem.captureHealth", review.health),
    vscode.workspace.onDidChangeWorkspaceFolders?.(review.clear) ?? { dispose() {} },
    vscode.workspace.onDidChangeTextDocument(({ document }) => {
      if (document === vscode.window.activeTextEditor?.document) review.clear();
    }),
    vscode.workspace.onDidChangeConfiguration(event => {
      if (event.affectsConfiguration("tandem.reviewCapture")) review.clear();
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
    vscode.window.onDidChangeActiveTextEditor(editor => { review.clear(); updateWorkspace(editor); }),
    vscode.window.onDidChangeWindowState(({ focused }) => {
      if (focused) return;
      const file = vscode.window.activeTextEditor?.document.uri;
      if (focus && workspace && file?.scheme === "file" && (connection = connected())) {
        void localRequest(connection, JSON.stringify({ file: file.fsPath, focused: false }), focus, "/v1/presence");
      }
      resetFocus();
    }),
    context.secrets.onDidChange(async event => {
      if (event.key !== secretName) return;
      const revision = ++secretRevision;
      review.clear();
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
      review.clear();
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
      review.select(event);
      const { Keyboard, Mouse } = vscode.TextEditorSelectionChangeKind;
      if (!vscode.window.state.focused || event.textEditor !== vscode.window.activeTextEditor ||
          (event.kind !== Keyboard && event.kind !== Mouse)) return;
      if (!updateWorkspace(event.textEditor)) return;

      const now = performance.now();
      // A keyboard or mouse selection supports interaction only. VS Code document
      // changes carry no actor: an external write plus navigation is indistinguishable
      // from typing, even in the same file, position, and instant. Do not emit hand edits.
      if (pending || now - lastSent < 5_000 || !(connection = connected())) return;
      lastSent = now;
      pending = true;
      focus ??= randomBytes(16).toString("hex");
      const file = event.textEditor.document.uri.fsPath;
      const body = event.kind === Mouse ? { file, mouse: true } : { file };
      void localRequest(connection, JSON.stringify(body), focus).finally(() => { pending = false; });
    }),
    { dispose: () => { review.clear(); clearInterval(presenceTimer); } },
  );
}

module.exports = { activate };
