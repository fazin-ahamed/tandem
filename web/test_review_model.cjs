// SPDX-License-Identifier: AGPL-3.0-only
const test = require('node:test');
const assert = require('node:assert/strict');

const model = require('./review-model.js');

test('base URLs allow HTTPS and loopback HTTP and normalize trailing slashes', () => {
  assert.equal(model.validateBaseUrl('https://audits.example.com/'), 'https://audits.example.com');
  assert.equal(model.validateBaseUrl('https://audits.example.com/root/'), 'https://audits.example.com/root');
  assert.equal(model.validateBaseUrl('http://127.0.0.1:8787/'), 'http://127.0.0.1:8787');
  assert.equal(model.validateBaseUrl('http://localhost:8787'), 'http://localhost:8787');
  assert.equal(model.validateBaseUrl('http://[::1]:8787'), 'http://[::1]:8787');
});

test('base URLs reject insecure remote hosts, credentials, queries and non-http schemes', () => {
  for (const value of [
    'http://example.com', 'http://192.168.1.4', 'ftp://127.0.0.1',
    'https://user:secret@example.com', 'https://example.com/?next=https://other.example',
    'https://example.com/#fragment', '', 'not a URL', null,
  ]) assert.throws(() => model.validateBaseUrl(value));
});

test('safe errors retain HTTP status but redact URLs, markup delimiters and controls', () => {
  const error = new Error('Denied https://private.example/path\n<script>details</script>');
  error.status = 403;
  error.expose = true;
  error.safeMessage = error.message;
  const formatted = model.formatError(error);
  assert.match(formatted, /^HTTP 403\./);
  assert.match(formatted, /\[removed\]/);
  assert.doesNotMatch(formatted, /https?:\/\//i);
  assert.doesNotMatch(formatted, /[<>]/);
  assert.doesNotMatch(formatted, /[\n\r]/);
});

test('unexposed failures never echo raw exception content', () => {
  const formatted = model.formatError(new Error('fetch https://private.example failed'));
  assert.doesNotMatch(formatted, /private\.example/);
  assert.doesNotMatch(formatted, /https?:\/\//i);
});

test('opening validation accepts scoped CLI-shaped JSON without interpreting window payloads', () => {
  const opening = {
    schema_version: 1,
    segment_id: 'segment-7',
    leaves: [{ window_index: 0, state: 'solid' }],
    proofs: [{ leaf_index: 0, leaf_hash: 'abc123', siblings: ['deadbeef'], root: 'cafe1234' }],
  };
  assert.equal(model.validateOpening(opening), opening);
});

test('opening validation rejects malformed documents and incomplete proof sets', () => {
  for (const value of [null, [], {}, 'opening', 4]) assert.throws(() => model.validateOpening(value));
  assert.throws(() => model.validateOpening({ schema_version: 2 }), /schema_version/);
  assert.throws(() => model.validateOpening({ schema_version: 1, segment_id: '' }), /segment_id/);
  assert.throws(() => model.validateOpening({ schema_version: 1, segment_id: 's', leaves: [], proofs: [] }), /leaves/);
  assert.throws(() => model.validateOpening({ schema_version: 1, segment_id: 's', leaves: [{}], proofs: [] }), /parallel/);
  assert.throws(() => model.validateOpening({
    schema_version: 1, segment_id: 's', leaves: [{}],
    proofs: [{ leaf_index: 1, leaf_hash: 'a', siblings: [], root: 'b' }],
  }), /leaf_index/);
  assert.throws(() => model.validateOpening({
    schema_version: 1, segment_id: 's', leaves: [{}],
    proofs: [{ leaf_index: 0, leaf_hash: 'a', siblings: [''], root: 'b' }],
  }), /siblings/);
});

test('opening validation rejects private evidence fields at every depth', () => {
  const privateFields = ['prompt', 'source_code', 'window_title', 'url', 'typed_text', 'clipboard_contents'];
  for (const key of privateFields) {
    const opening = {
      schema_version: 1, segment_id: 's', leaves: [{ proof: { [key]: 'private' } }],
      proofs: [{ leaf_index: 0, leaf_hash: 'a', siblings: [], root: 'b' }],
    };
    assert.throws(() => model.validateOpening(opening), /prohibited private field/);
  }
});

test('opening validation rejects URL strings, non-finite numbers and cycles', () => {
  const valid = () => ({
    schema_version: 1, segment_id: 's', leaves: [{}],
    proofs: [{ leaf_index: 0, leaf_hash: 'a', siblings: [], root: 'b' }],
  });
  const withUrl = valid();
  withUrl.leaves[0].metadata = 'see https://private.example';
  assert.throws(() => model.validateOpening(withUrl), /URLs/);
  const withInfinity = valid();
  withInfinity.leaves[0].value = Number.POSITIVE_INFINITY;
  assert.throws(() => model.validateOpening(withInfinity), /finite/);
  const cyclic = valid();
  cyclic.self = cyclic;
  assert.throws(() => model.validateOpening(cyclic), /cycles/);
});

test('selection summaries count collections and omit private fields', () => {
  const rows = model.summarizeSelection({
    claimed_hours: 3.5,
    selected_segments: ['a', 'b'],
    proof: { leaf: 'abc' },
    source_code: 'do not render',
    window_title: 'do not render',
  });
  assert.deepEqual(rows, [
    { key: 'claimed_hours', label: 'claimed hours', value: '3.5' },
    { key: 'selected_segments', label: 'selected segments', value: '2 items' },
    { key: 'proof', label: 'proof', value: '1 field' },
  ]);
  assert.doesNotMatch(JSON.stringify(rows), /do not render/);
});

test('selection summaries redact URLs and never expand nested content', () => {
  const rows = model.summarizeSelection({
    reference: 'https://private.example/path',
    nested: { prompt: 'hidden prompt', code: 'hidden code' },
    unsupported: null,
  });
  assert.equal(rows[0].value, '[removed]');
  assert.equal(rows[1].value, '2 fields');
  assert.doesNotMatch(JSON.stringify(rows), /hidden|private\.example/);
  assert.equal(rows.length, 2);
});

test('audit creation validates and normalizes only the API request fields', () => {
  assert.deepEqual(model.validateAuditCreation({
    reason: '  Check uncertain evidence  ', claimed_hours: 2.5,
    uncertain_segments: [' segment-a ', 'segment-b'], ignored: true,
  }), { reason: 'Check uncertain evidence', claimed_hours: 2.5, uncertain_segments: ['segment-a', 'segment-b'] });
  assert.deepEqual(model.validateAuditCreation({ reason: 'Random selection', claimed_hours: 1, uncertain_segments: [] }), {
    reason: 'Random selection', claimed_hours: 1, uncertain_segments: [],
  });
});

test('audit creation rejects missing reasons, invalid hours and malformed segment IDs', () => {
  for (const value of [
    { reason: '', claimed_hours: 1, uncertain_segments: [] },
    { reason: 'Check', claimed_hours: 0, uncertain_segments: [] },
    { reason: 'Check', claimed_hours: Number.NaN, uncertain_segments: [] },
    { reason: 'Check', claimed_hours: 1, uncertain_segments: 'segment-a' },
    { reason: 'Check', claimed_hours: 1, uncertain_segments: [''] },
    { reason: 'Check', claimed_hours: 1, uncertain_segments: [4] },
  ]) assert.throws(() => model.validateAuditCreation(value));
});

test('decision validation accepts only server outcomes and returns a trimmed reason', () => {
  for (const outcome of ['passed', 'failed', 'declined']) {
    assert.deepEqual(model.validateDecision({ outcome, reason: '  Evidence reviewed  ', extra: true }), {
      outcome, reason: 'Evidence reviewed',
    });
  }
  for (const value of [
    { outcome: 'approved', reason: 'Evidence reviewed' },
    { outcome: 'passed', reason: '' },
    { outcome: null, reason: 'Evidence reviewed' },
    null,
  ]) assert.throws(() => model.validateDecision(value));
});
