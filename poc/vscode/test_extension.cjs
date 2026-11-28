// SPDX-License-Identifier: AGPL-3.0-only
const assert = require("node:assert/strict");
const { EventEmitter } = require("node:events");
const { readFileSync } = require("node:fs");
const { test } = require("node:test");
const { runInNewContext } = require("node:vm");

const extension = readFileSync(require.resolve("./extension.cjs"), "utf8");

test("workspace switches break capture and focused polls report presence", async () => {
  let activeChanged, selectionChanged, windowChanged, viewportChanged, settingsChanged, taskEnded, presencePoll, now = 0;
  let enabled = false;
  const disposable = { dispose() {} };
  const posts = [];
  const window = {
    state: { focused: true },
    onDidChangeWindowState: callback => { windowChanged = callback; return disposable; },
    onDidChangeActiveTextEditor: callback => { activeChanged = callback; return disposable; },
    onDidChangeTextEditorSelection: callback => { selectionChanged = callback; return disposable; },
    onDidChangeTextEditorVisibleRanges: callback => { viewportChanged = callback; return disposable; },
  };
  const mocked = {
    vscode: {
      window,
      commands: { registerCommand: () => disposable },
      workspace: {
        isTrusted: true, getConfiguration: () => ({ get: () => enabled }),
        onDidChangeConfiguration: callback => { settingsChanged = callback; return disposable; },
        getWorkspaceFolder: uri => ({ uri: `file:///${uri.fsPath.split("/")[1]}` }),
      },
      tasks: { onDidEndTaskProcess: callback => { taskEnded = callback; return disposable; } },
      TextEditorSelectionChangeKind: { Keyboard: 1, Mouse: 2, Command: 3 },
    },
    "node:http": {
      request(options, receive) {
        const request = new EventEmitter();
        request.end = body => {
          posts.push({ body: JSON.parse(body), focus: options.headers["X-Tandem-Focus"], path: options.path });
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
    AbortSignal, Buffer, performance: { now: () => now },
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
      workspace: { getWorkspaceFolder: () => ({ uri: "file:///a" }), onDidChangeConfiguration: () => disposable },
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
