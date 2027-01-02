// SPDX-License-Identifier: AGPL-3.0-only
const assert = require("node:assert/strict");
const { EventEmitter } = require("node:events");
const { readFileSync } = require("node:fs");
const { test } = require("node:test");
const { runInNewContext } = require("node:vm");

const extension = readFileSync(require.resolve("./extension.cjs"), "utf8");

test("workspace switches break capture and focused polls report presence", async t => {
  const delayed = [];
  let delayResponses = false;
  let activeChanged, selectionChanged, windowChanged, viewportChanged, settingsChanged, taskEnded, presencePoll, now = 0;
  let enabled = false, review = false, status = 200, binding = "c".repeat(32);
  const messages = [], commands = {};
  const disposable = { dispose() {} };
  const posts = [], left = [];
  const window = {
    state: { focused: true },
    showInformationMessage: message => messages.push(message),
    onDidChangeWindowState: callback => { windowChanged = callback; return disposable; },
    onDidChangeActiveTextEditor: callback => { activeChanged = callback; return disposable; },
    onDidChangeTextEditorSelection: callback => { selectionChanged = callback; return disposable; },
    onDidChangeTextEditorVisibleRanges: callback => { viewportChanged = callback; return disposable; },
  };
  const mocked = {
    vscode: {
      window,
      commands: { registerCommand: (name, run) => { commands[name] = run; return disposable; } },
      workspace: {
        isTrusted: true, getConfiguration: () => ({ get: key => key === "reviewCapture" ? review : key === "projectSignals" && enabled }),
        onDidChangeConfiguration: callback => { settingsChanged = callback; return disposable; },
        onDidChangeTextDocument: () => disposable,
        getWorkspaceFolder: uri => ({ uri: { scheme: "file", fsPath: "/" + uri.fsPath.split("/")[1], toString() { return this.fsPath; } } }),
      },
      tasks: { onDidEndTaskProcess: callback => { taskEnded = callback; return disposable; } },
      TextEditorSelectionChangeKind: { Keyboard: 1, Mouse: 2, Command: 3 },
    },
    "node:http": {
      request(options, receive) {
        const request = new EventEmitter();
        request.end = body => {
          const post = { body: JSON.parse(body), focus: options.headers["X-Tandem-Focus"], path: options.path };
          (post.body.focused === false ? left : posts).push(post);
          const response = new EventEmitter();
          response.statusCode = options.path === "/v1/review-binding" ? status : 201;
          response.headers = { "x-tandem-binding": binding };
          response.resume = () => {};
          receive(response);
          if (delayResponses) delayed.push(response);
          else response.emit("end");
        };
        return request;
      },
    },
  };
  const module = {};
  runInNewContext(extension, { module, require: name => mocked[name] ?? require(name),
    AbortSignal, Buffer, performance: { now: () => now }, Date: { now: () => now },
    setInterval: (callback, milliseconds) => { assert.equal(milliseconds, 10_000); presencePoll = callback; return 1; },
    clearInterval: () => {} });
  await module.exports.activate({ subscriptions: [], secrets: {
    get: async () => `8765:${"a".repeat(64)}`, onDidChange: () => disposable,
  } });

  const editor = fsPath => ({ document: { uri: { scheme: "file", fsPath } } });
  const a = editor("/a/one.txt");
  const sibling = editor("/a/two.txt");
  const b = editor("/b/one.txt");
  async function select(textEditor, time, kind = 1) {
    now = time;
    if (window.activeTextEditor !== textEditor) {
      activeChanged?.(undefined);
      window.activeTextEditor = textEditor;
      activeChanged?.(textEditor);
    }
    selectionChanged({ textEditor, kind });
    await new Promise(setImmediate);
  }

  await select(a, 0, 3);
  assert.equal(posts.length, 0);
  await select(a, 30);
  await select(sibling, 50);
  await select(sibling, 5_100);
  await select(b, 5_200);
  await select(a, 5_300);
  await select(b, 5_400, 3);
  await select(a, 5_500);
  assert.deepEqual(posts.map(post => post.body.file),
    ["/a/one.txt", "/a/two.txt", "/b/one.txt", "/a/one.txt", "/a/one.txt"]);
  assert.equal(posts[0].focus, posts[1].focus);
  assert.equal(new Set(posts.map(post => post.focus)).size, 4);

  const selectedFocus = posts.at(-1).focus;
  await presencePoll();
  await new Promise(setImmediate);
  assert.equal(posts.length, 6);
  assert.equal(posts[5].path, "/v1/presence");
  assert.equal(posts[5].body.file, "/a/one.txt");
  assert.equal(posts[5].focus, selectedFocus);

  window.state.focused = false;
  windowChanged({ focused: false });
  await presencePoll();
  assert.deepEqual(left, [{ body: { file: "/a/one.txt", focused: false }, focus: selectedFocus, path: "/v1/presence" }]);
  windowChanged({ focused: false });
  assert.equal(left.length, 1);
  window.activeTextEditor = undefined;
  window.state.focused = true;
  windowChanged({ focused: true });
  await presencePoll();
  await new Promise(setImmediate);
  assert.equal(posts.length, 6);

  window.activeTextEditor = a;
  activeChanged(a);
  await presencePoll();
  await new Promise(setImmediate);
  assert.equal(posts.length, 7);
  assert.equal(posts[6].path, "/v1/presence");
  assert.notEqual(posts[6].focus, selectedFocus);

  const task = {
    group: { id: "test" }, scope: { uri: { scheme: "file", fsPath: "/a" } },
    name: "private task", execution: { commandLine: "private command" },
  };
  async function viewport(time, editor = a) {
    now = time;
    viewportChanged({ textEditor: editor, visibleRanges: ["private ranges"] });
    await new Promise(setImmediate);
  }
  await viewport(11_000);
  taskEnded({ execution: { task }, exitCode: 7 });
  assert.equal(posts.length, 7);
  enabled = true;
  settingsChanged({ affectsConfiguration: key => key === "tandem.projectSignals" });
  await viewport(12_000);
  await viewport(12_500);
  await viewport(18_000, b);
  await viewport(19_000);
  assert.deepEqual(posts.slice(7).map(({ path, body }) => [path, body]), [
    ["/v1/viewport", { file: "/a/one.txt" }], ["/v1/viewport", { file: "/a/one.txt" }],
  ]);
  assert.equal(posts[7].focus, posts[8].focus);
  window.state.focused = false;
  windowChanged({ focused: false });
  await viewport(25_000);
  assert.equal(posts.length, 9);
  taskEnded({ execution: { task }, exitCode: 7 });
  taskEnded({ execution: { task: { ...task, group: { id: "build" } } }, exitCode: 0 });
  taskEnded({ execution: { task }, exitCode: undefined });
  taskEnded({ execution: { task: { ...task, scope: 1 } }, exitCode: 0 });
  taskEnded({ execution: { task: { ...task, group: { id: "clean" } } }, exitCode: 0 });
  assert.deepEqual(posts.slice(9), [
    { body: { folder: "/a", group: "test", success: false }, path: "/v1/task-outcome", focus: undefined },
    { body: { folder: "/a", group: "build", success: true }, path: "/v1/task-outcome", focus: undefined },
  ]);

  const health = async pattern => {
    await commands["tandem.captureHealth"]();
    assert.match(messages.at(-1), pattern);
  };
  window.state.focused = true;
  await health(/disabled/);
  assert.equal(posts.some(p => p.path === "/v1/review-binding"), false);
  review = true;
  for (const [code, state] of [[0, /offline/], [204, /unsupported/], [422, /tracked folder/], [409, /paused/], [200, /no selection/]]) {
    status = code;
    await health(state);
  }
  const position = n => ({ n, isEqual: other => other.n === n });
  async function drag(n, kind = 2, gap = 70) {
    now += gap;
    selectionChanged({ textEditor: a, kind, selections: [{ anchor: position(0), active: position(n), isEmpty: !n }] });
    await new Promise(setImmediate);
  }
  await drag(0);
  await drag(1);
  await drag(2, 3); // command
  await drag(3);
  await drag(4);
  binding = "d".repeat(32); // remapped during the gesture
  await drag(5);
  await health(/no selection/);
  await drag(6, 2, 600);
  await drag(7, 2, 900); // gap
  await drag(8);
  await health(/no selection/);
  await drag(9);
  await health(/recorded \(1 local/);
  for (const post of posts.filter(p => p.path === "/v1/review-binding")) {
    assert.deepEqual(post.body, { file: "/a/one.txt", folder: "/a" });
  }
  activeChanged(b);
  await health(/no selection/);
  review = false;
  settingsChanged({ affectsConfiguration: key => key === "tandem.reviewCapture" });
  await health(/disabled/);

  await t.test("slow requests cannot suppress a new workspace or refocused window", async () => {
    delayResponses = true;
    const start = posts.length;
    async function interact(editor, time) {
      await select(editor, time);
      await viewport(time, editor);
    }
    await interact(a, 40_000);
    await interact(sibling, 40_050);
    await interact(b, 40_100);
    window.state.focused = false;
    windowChanged(window.state);
    window.state.focused = true;
    windowChanged(window.state);
    await interact(b, 40_200);
    assert.equal(posts.length - start, 6);
    for (const response of delayed.reverse()) response.emit("end");
    await new Promise(setImmediate);
    await interact(b, 40_300);

    const samples = posts.slice(start);
    assert.deepEqual(samples.map(p => [p.path, p.body.file]),
      [a, b, b].flatMap(editor => ["/v1/editor-activity", "/v1/viewport"]
        .map(path => [path, editor.document.uri.fsPath])));
    assert.equal(new Set(samples.map(p => p.focus)).size, 3);
    for (let i = 0; i < samples.length; i += 2) {
      assert.equal(samples[i].focus, samples[i + 1].focus);
    }
  });
});

test("connects to the local recorder without a pasted code, and stays off after disconnect", async () => {
  const commands = {};
  const stored = new Map();
  const posts = [];
  let selectionChanged, now = 0;
  const disposable = { dispose() {} };
  const editor = { document: { uri: { scheme: "file", fsPath: "/a/one.txt" } } };
  const window = {
    state: { focused: true }, activeTextEditor: editor,
    onDidChangeWindowState: () => disposable, onDidChangeActiveTextEditor: () => disposable,
    onDidChangeTextEditorVisibleRanges: () => disposable,
    onDidChangeTextEditorSelection: callback => { selectionChanged = callback; return disposable; },
    showInformationMessage: () => {},
  };
  const files = { "/home/me/.local/share/tandem/state/editor.code": `9001:${"b".repeat(64)}\n` };
  const mocked = {
    vscode: { window, commands: { registerCommand: (name, run) => { commands[name] = run; return disposable; } },
      workspace: { getConfiguration: () => ({ get: () => false }), getWorkspaceFolder: () => ({ uri: "file:///a" }), onDidChangeConfiguration: () => disposable,
        onDidChangeTextDocument: () => disposable },
      tasks: { onDidEndTaskProcess: () => disposable }, TextEditorSelectionChangeKind: { Keyboard: 1, Mouse: 2 } },
    "node:fs": { readFileSync: file => { if (!(file in files)) throw new Error("missing"); return files[file]; } },
    "node:os": { homedir: () => "/home/me" },
    "node:path": require("node:path").posix, // the fake machine is Linux, even when the test runs on Windows
    "node:http": { request(options, receive) {
      const request = new EventEmitter();
      request.end = () => {
        posts.push({ port: options.port, authorization: options.headers.Authorization });
        const response = new EventEmitter();
        response.statusCode = 201; response.resume = () => {};
        receive(response); response.emit("end");
      };
      return request;
    } },
  };
  const module = {};
  runInNewContext(extension, { module, require: name => mocked[name] ?? require(name), process: { env: {}, platform: "linux" },
    AbortSignal, Buffer, performance: { now: () => now }, setInterval: () => 1, clearInterval: () => {} });
  await module.exports.activate({ subscriptions: [], secrets: {
    get: async key => stored.get(key), store: async (key, value) => { stored.set(key, value); }, onDidChange: () => disposable,
  } });
  const type = async () => { now += 6_000; selectionChanged({ textEditor: editor, kind: 1 }); await new Promise(setImmediate); };
  await type();
  assert.deepEqual(posts, [{ port: 9001, authorization: `Bearer ${"b".repeat(64)}` }]);
  await commands["tandem.disconnect"]();
  await type();
  assert.equal(posts.length, 1);
});

async function editorHarness() {
  let selectionChanged, documentChanged, commandEnded, windowChanged, now = 0, checks = true;
  const disposable = { dispose() {} };
  const posts = [];
  const document = { uri: { scheme: "file", fsPath: "/a/one.js" } };
  const textEditor = { document };
  const window = {
    state: { focused: true }, activeTextEditor: textEditor,
    onDidChangeWindowState: callback => { windowChanged = callback; return disposable; },
    onDidChangeActiveTextEditor: () => disposable,
    onDidChangeTextEditorSelection: callback => { selectionChanged = callback; return disposable; },
    onDidChangeTextEditorVisibleRanges: () => disposable,
    onDidEndTerminalShellExecution: callback => { commandEnded = callback; return disposable; },
  };
  const mocked = {
    vscode: {
      window,
      commands: { registerCommand: () => disposable },
      workspace: {
        isTrusted: true, getConfiguration: () => ({ get: key => key === "checkResults" ? checks : false }),
        onDidChangeConfiguration: () => disposable,
        onDidChangeTextDocument: callback => { documentChanged = callback; return disposable; },
        getWorkspaceFolder: () => ({ uri: "file:///a" }),
      },
      tasks: { onDidEndTaskProcess: () => disposable },
      TextEditorSelectionChangeKind: { Keyboard: 1, Mouse: 2, Command: 3 },
    },
    "node:http": {
      request(options, receive) {
        const request = new EventEmitter();
        request.end = body => {
          posts.push({ path: options.path, body: JSON.parse(body) });
          const response = new EventEmitter();
          response.statusCode = 201;
          response.resume = () => {};
          receive(response);
          response.emit("end");
        };
        return request;
      },
    },
  };
  const module = {};
  runInNewContext(extension, { module, require: name => mocked[name] ?? require(name),
    AbortSignal, Buffer, performance: { now: () => now }, setInterval: () => 1, clearInterval: () => {} });
  await module.exports.activate({ subscriptions: [], secrets: {
    get: async () => `8765:${"a".repeat(64)}`, onDidChange: () => disposable,
  } });
  return {
    posts, document, textEditor,
    change(time, details = {}) {
      now = time;
      documentChanged?.({ document, ...details });
    },
    focus(focused) {
      window.state.focused = focused;
      windowChanged({ focused });
    },
    async select(time, kind = 1, selections = []) {
      now = time;
      selectionChanged({ textEditor, kind, selections });
      await new Promise(setImmediate);
    },
    check(value, exitCode, cwd = { scheme: "file", fsPath: "/a" }) {
      commandEnded({ execution: { commandLine: { value }, cwd }, exitCode });
    },
    disableChecks() { checks = false; },
  };
}

test("document and navigation notifications describe interaction, not the author of a change", async t => {
  const caret = character => ({ line: 0, character });
  const selection = position => ({ anchor: position, active: position, start: position, end: position, isEmpty: true });
  // Neither API supplies actor identity. In both of these histories the file gains "x"
  // at offset 7 and a keyboard selection ends at offset 8: typing, or external
  // insertion plus Right. Record the navigation, never a human-owned artifact change.
  const insertion = [{ range: { start: caret(7), end: caret(7) }, rangeOffset: 7, rangeLength: 0, text: "x" }];
  for (const [name, changes, reason, refocus, end] of [
    ["typing and the indistinguishable external-edit-plus-navigation twin", insertion, undefined, false, 8],
    ["agent edited another location, then arrow key", insertion, undefined, false, 12],
    ["external formatting, then arrow key", [{ ...insertion[0], rangeLength: 3, text: "  " }], undefined, false, 8],
    ["undo, then arrow key", insertion, 1, false, 8],
    ["redo, then arrow key", insertion, 2, false, 8],
    ["dirty-state notification without a text change", [], undefined, false, 8],
    ["blur then refocus the same file", insertion, undefined, true, 8],
  ]) {
    await t.test(name, async () => {
      const h = await editorHarness();
      h.document.version = 3;
      h.textEditor.selections = [selection(caret(7))];
      await h.select(0, 1, h.textEditor.selections);
      h.document.version++;
      h.change(12_000, { contentChanges: changes, reason });
      if (refocus) { h.focus(false); h.focus(true); }
      h.textEditor.selections = [selection(caret(end))];
      await h.select(12_001, 1, h.textEditor.selections);
      assert.deepEqual(h.posts.map(({ path, body }) => [path, body]), [
        ["/v1/editor-activity", { file: "/a/one.js" }],
        ...(refocus ? [["/v1/presence", { file: "/a/one.js", focused: false }]] : []),
        ["/v1/editor-activity", { file: "/a/one.js" }],
      ]);
    });
  }
});

test("unfocused or command-only changes add no human activity", async () => {
  const h = await editorHarness();
  h.focus(false);
  h.change(10, { contentChanges: [] });
  await h.select(20);
  h.focus(true);
  await h.select(21, 3);
  assert.deepEqual(h.posts, []);
});

test("reports enabled terminal check results without treating them as human authorship", async () => {
  const h = await editorHarness();
  h.check("npm test", 1);
  h.check("git status", 0); // not a check: never sent
  h.check("pytest", undefined);
  h.check("pytest", 0, { scheme: "vscode-remote", fsPath: "/a" });
  h.disableChecks();
  h.check("npm test", 0);
  await new Promise(setImmediate);
  assert.deepEqual(h.posts,
    [{ path: "/v1/check", body: { folder: "/a", command: "npm test", exit: 1 } }]);
});

test("private scratchpad emits one choice, no text, key, paste duration or synthetic input", () => {
  const { html } = runInNewContext(extension + "\n;({ html: composerHtml('p','d') })",
    { module: {}, require: name => name === "vscode" ? {} : require(name) });
  const script = html.match(/<script nonce="d">([\s\S]*?)<\/script>/)[1];
  for (const [type, trusted, expected] of [
    ["insertFromPaste", true, false], ["insertText", false, false],
    ["insertText", true, true], ["insertCompositionText", true, true],
  ]) {
    const messages = [];
    const pad = { addEventListener(_, cb) { this.input = cb; }, get value() { throw Error(); } };
    const button = { addEventListener(_, cb) { this.click = cb; } };
    runInNewContext(script, { acquireVsCodeApi: () => ({ postMessage: m => messages.push(JSON.stringify(m)) }),
      document: { activeElement: pad, hasFocus: () => true, querySelector: () => pad, querySelectorAll: () => [button] } });
    pad.input({ inputType: type, isTrusted: trusted, get data() { throw Error(); } });
    for (const isTrusted of [false, true, true]) button.click({ isTrusted });
    assert.deepEqual(messages, [JSON.stringify({ parent: "p", draft: "d", choice: 0, edited: expected })]);
  }
});

test("a return requires the exact check, draft, document, consent and local binding", async () => {
  let enabled = false, binding = "local", now = 0, panel, items, selected = 0, tick;
  const messages = [];
  const editor = { document: { version: 1, uri: {} } }, folder = { uri: { scheme: "file", fsPath: "/p" } };
  const vscode = {
    ViewColumn: { Beside: 2 },
    workspace: { isTrusted: true, getConfiguration: () => ({ get: () => enabled }), getWorkspaceFolder: () => folder },
    window: { activeTextEditor: editor, state: { focused: true }, showInformationMessage: m => messages.push(m),
      showQuickPick: async rows => { items = rows; return rows[selected]; },
      createWebviewPanel: (_kind, _label, _column, options) => {
        assert.equal(options.localResourceRoots.length, 0);
        panel = { active: true, onDidDispose(cb) { this.closed = cb; }, onDidChangeViewState() {},
          dispose() { this.active = false; this.closed(); },
          webview: { onDidReceiveMessage(cb) { this.submit = cb; } } };
        return panel;
      } },
  };
  const create = runInNewContext(extension + "\n;privateChecks", {
    module: {}, require: name => name === "vscode" ? vscode : require(name),
    performance: { now: () => now }, Date: class extends Date { static now() { return now; } },
    setInterval: cb => { tick = cb; return 1; }, clearInterval() {},
  });
  const checks = create(async () => ({ id: binding }), () => false);
  const event = () => ({ execution: { task: { group: { id: "test" }, scope: folder } }, exitCode: 1 });
  await checks.outcome(event());
  enabled = true;
  const first = event();
  await checks.outcome(first);
  await checks.outcome(first);
  await checks.outcome(event());
  await checks.open();
  assert.equal(items.length, 2);
  const msg = () => ({ parent: items[selected].row.id, draft: panel.webview.html.match(/script nonce="(\w+)"/)[1],
    choice: 1, edited: true });
  const original = msg();
  await panel.webview.submit({ ...original, parent: items[1].row.id });
  await panel.webview.submit({ ...original, draft: "wrong" });
  assert.equal(messages.length, 0);
  await panel.webview.submit(original);
  await panel.webview.submit(original);
  assert.equal(messages.length, 1);
  selected = 1;
  await checks.open();
  assert.match(items[0].description, /another approach/);
  assert.match(items[1].description, /No next step/);
  await panel.webview.submit(original);
  editor.document.version++;
  await panel.webview.submit(msg());
  await checks.open();
  binding = "remapped";
  await panel.webview.submit(msg());
  assert.equal(messages.length, 1);
  assert.equal(panel.active, false);
  binding = "local";
  await checks.outcome(event());
  selected = 0;
  await checks.open();
  now += 900_000;
  tick();
  assert.equal(panel.active, false);
  await panel.webview.submit(msg());
  assert.equal(messages.length, 1);
});

test("Roo reports only root task execution and disposes all listeners", async () => {
  const api = new EventEmitter();
  const vscode = {
    extensions: { getExtension: () => ({ isActive: true, exports: api }) },
    workspace: { isTrusted: true, workspaceFolders: [{uri:{scheme:"file",fsPath:"/repo"}}] },
  };
  const sent = [];
  const ctx = { module: {}, require: name => name === "vscode" ? vscode : require(name), setInterval, clearInterval };
  runInNewContext(extension + "\nmodule.exports = watchRoo;", ctx);
  ctx.localRequest = (_, body, __, route) => sent.push([route, JSON.parse(body)]);
  api.getCurrentTaskStack = () => [];
  const handle = ctx.module.exports(() => ({ authorization: "local" }));
  try {
    api.getCurrentTaskStack = () => ["private-task"];
    api.emit("taskStarted", "private-task");
    api.emit("taskActive", "private-task");
    api.emit("taskInteractive", "private-task");
    api.emit("taskActive", "private-task");
    api.emit("taskCompleted", "private-task", {content:"sensitive"});
    api.getCurrentTaskStack = () => ["parent", "child"];
    api.emit("taskActive", "child");
    vscode.workspace.workspaceFolders.push({uri:{scheme:"file",fsPath:"/other"}});
    api.getCurrentTaskStack = () => ["child"];
    api.emit("taskActive", "child");
    await new Promise(setImmediate);
    assert.deepEqual(sent.map(([path,b]) => path + "/" + b.hook_event_name),
      ["/v1/roo/start", "/v1/roo/unknown", "/v1/roo/start", "/v1/roo/stop"]);
    assert.equal(sent[0][1].session_id, sent[1][1].session_id);
    assert.notEqual(sent[0][1].session_id, sent[2][1].session_id);
    assert.doesNotMatch(JSON.stringify(sent), /sensitive|private-task/);
  } finally { handle.dispose(); }
  assert.equal(api.listenerCount("taskActive"), 0);
});
