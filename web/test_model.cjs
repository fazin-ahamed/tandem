// SPDX-License-Identifier: AGPL-3.0-only
const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const model = require('./model.js');
const sample = JSON.parse(fs.readFileSync(path.join(__dirname, '..', 'data', 'synthetic-session.json'), 'utf8'));

test('sample totals keep tracked, engaged and verified nested', () => {
  const totals = model.totals(sample.receipts);
  assert.deepEqual(totals, {
    tracked: 720,
    engaged: 540,
    verified: 300,
    agent: 120,
    unseen: 240,
    contradictions: 60,
  });
});

test('agent and off-project time never become human engaged time', () => {
  const totals = model.totals([
    { start: 0, end: 60, state: 'outline', families: ['agent'] },
    { start: 60, end: 120, state: 'off', families: ['os'] },
  ]);
  assert.equal(totals.tracked, 120);
  assert.equal(totals.engaged, 0);
  assert.equal(totals.verified, 0);
  assert.equal(totals.agent, 60);
});

test('verification requires two families and rejects contradicted solid time', () => {
  const result = model.verifyEvidence([
    { start: 0, end: 60, state: 'solid', families: ['editor'] },
    { start: 60, end: 120, state: 'solid', families: ['editor', 'os'], flag: true },
  ]);
  assert.equal(result.ok, false);
  assert.equal(result.issues.length, 2);
  assert.match(result.issues[0], /two independent/);
  assert.match(result.issues[1], /contradiction/);
});

test('replay detects a changed expected total without hiding the difference', () => {
  const expected = { tracked: 720, engaged: 540, verified: 301, agent: 120, unseen: 240 };
  const result = model.replayReceipts(sample.receipts, expected);
  assert.equal(result.ok, false);
  assert.equal(result.actual.verified, 300);
  assert.deepEqual(result.differences, ['verified: expected 301, replayed 300']);
});

test('a disagreement creates a local audit request, not a fake server result', () => {
  const request = model.buildAuditRequest(sample.receipts[2]);
  assert.equal(request.status, 'local_request');
  assert.equal(request.reason, 'user_disagrees');
  assert.equal(request.start, 120);
  assert.equal(request.end, 180);
  assert.equal('id' in request, true);
});

test('route state keeps advanced preference in the URL', () => {
  assert.deepEqual(model.parseRoute('#session?view=advanced'), { screen: 'session', advanced: true });
  assert.deepEqual(model.parseRoute('#label'), { screen: 'label', advanced: false });
  assert.deepEqual(model.parseRoute(''), { screen: 'session', advanced: false });
});

test('new labels are unseen and export replaces only the same annotator', () => {
  const windows = model.annotationWindows(sample, 'new annotator');
  assert.equal(windows.length, 12);
  assert.ok(windows.every(window => window.state === 'unseen'));
  windows[0].state = 'engaged';
  windows[0].struggle = 'S1';
  const exported = model.annotationDocument(sample, 'new annotator', windows);
  assert.equal(exported.annotations.length, 3);
  assert.equal(exported.annotations[2].annotator, 'new annotator');
  assert.equal(exported.annotations[2].windows[0].struggle, 'S1');
  assert.equal(sample.annotations.length, 2);
});

test('validation rejects private content fields and malformed sessions', () => {
  assert.throws(() => model.validateSession({ schema_version: 1, prompt_text: 'private' }), /private content/);
  assert.throws(() => model.validateSession({ schema_version: 2 }), /schema/);
  assert.equal(model.validateSession(sample).session_id, 'synthetic-session');
});

test('duration formatting keeps zero and subminute time visible', () => {
  assert.equal(model.formatDuration(0), '0m');
  assert.equal(model.formatDuration(59), '<1m');
  assert.equal(model.formatDuration(60), '1m');
  assert.equal(model.formatDuration(3720), '1h 02m');
});

test('label export excludes observations, receipts and product narratives', () => {
  const windows = model.annotationWindows(sample, 'label-only');
  const exported = model.annotationDocument(sample, 'label-only', windows);
  for (const key of ['heartbeats', 'kairos_events', 'receipts', 'cruxes', 'expected_totals', 'audit_log']) {
    assert.equal(key in exported, false, key);
  }
  assert.deepEqual(Object.keys(exported).sort(), [
    'annotations', 'duration_seconds', 'participant_id', 'provenance',
    'schema_version', 'session_id', 'strata',
  ]);
});

test('existing annotations restore across minute windows without shared references', () => {
  const windows = model.annotationWindows(sample, 'synthetic-a');
  assert.equal(windows.length, 12);
  assert.ok(windows.every(window => window.state === 'engaged' && window.struggle === 'S1'));
  windows[0].state = 'not_engaged';
  assert.equal(sample.annotations[0].windows[0].state, 'engaged');
});

test('local audit requests are deterministic and explicitly unsent', () => {
  const first = model.buildAuditRequest(sample.receipts[2]);
  const second = model.buildAuditRequest(sample.receipts[2]);
  assert.equal(first.id, second.id);
  assert.equal(first.status, 'local_request');
  assert.equal('sent_at' in first, false);
  assert.equal('server_receipt' in first, false);
});

test('failed invariants block verified time even with two evidence families', () => {
  const receipts = [{ start: 0, end: 60, state: 'solid', families: ['editor', 'os'], invariant: 'fail' }];
  assert.equal(model.totals(receipts).verified, 0);
  assert.equal(model.verifyEvidence(receipts).ok, false);
});

test('session validation rejects nested private content and malformed receipt ranges', () => {
  assert.throws(() => model.validateSession({
    ...sample,
    nested: { clipboard_contents: 'private' },
  }), /private content/);
  assert.throws(() => model.validateSession({
    ...sample,
    receipts: [{ start: 60, end: 0, state: 'solid', families: ['editor', 'os'] }],
  }), /ends before/);
});

test('every prohibited content field is rejected at any nesting depth', () => {
  const fields = [
    'key_identity', 'key_content', 'typed_text', 'source_code', 'prompt', 'prompt_text',
    'response', 'response_text', 'model_response', 'screenshot', 'screenshots', 'webcam',
    'clipboard', 'clipboard_contents', 'window_title', 'window_titles', 'url', 'urls',
    'screen_recording', 'recording', 'keypress', 'keystroke', 'key_timings', 'keystroke_dynamics',
  ];
  for (const field of fields) {
    assert.throws(() => model.validateSession({ ...sample, [field]: 'private' }), /private content/, field);
    assert.throws(() => model.validateSession({ ...sample, nested: { [field]: 'private' } }), /private content/, field);
  }
});

test('unknown routes and view values fail to the simple session', () => {
  assert.deepEqual(model.parseRoute('#unknown?view=advanced'), { screen: 'session', advanced: false });
  assert.deepEqual(model.parseRoute('#session?view=other'), { screen: 'session', advanced: false });
});
