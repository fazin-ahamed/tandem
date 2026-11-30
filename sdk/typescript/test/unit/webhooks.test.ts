// SPDX-License-Identifier: AGPL-3.0-only
import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { TandemError, verify } from '../../src/index.js';

// Vector computed outside this package with Python's hmac (HMAC-SHA256 over `${timestamp}.${body}`, UTF-8 secret),
// which is the algorithm in crates/server/src/webhooks.rs `signature()`.
const SECRET = 'whsec_TESTVECTOR_0123456789abcdefABCDEF'; // gitleaks:allow (made-up test vector)
const TIMESTAMP = '1767225600';
const DELIVERY = '7f3c1e2a-9b4d-4e8f-a1c2-3d4e5f607182';
const BODY =
  '{"id":"7f3c1e2a-9b4d-4e8f-a1c2-3d4e5f607182","type":"project.time.updated","created_at":"2026-01-01T00:00:00Z","data":{"grant_id":"0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d","project_ids":["6d4d39f0-b925-4ce6-8ac0-0650f5d1a479"],"policy_id":"strict-v1","revision":"rev_187"}}';
const VECTOR_SIGNATURE = 'v1=a4760615918ec45b33e60efbc0fb45c74d15f379edbc7f45f83382c337bd6c58';
const NOW = Number(TIMESTAMP);

function headers(overrides: Record<string, string | undefined> = {}): Record<string, string | undefined> {
  return {
    'user-agent': 'Tandem-Webhooks/1',
    'content-type': 'application/json',
    'tandem-delivery': DELIVERY,
    'tandem-timestamp': TIMESTAMP,
    'tandem-signature': VECTOR_SIGNATURE,
    ...overrides,
  };
}

async function codeOf(promise: Promise<unknown>): Promise<string> {
  try {
    await promise;
  } catch (error) {
    assert.ok(error instanceof TandemError, `expected TandemError, got ${String(error)}`);
    return error.code;
  }
  return 'resolved';
}

describe('webhooks.verify', () => {
  it('accepts the server signature vector and returns the typed event', async () => {
    const event = await verify({ headers: headers(), body: BODY, secret: SECRET, now: NOW });
    assert.equal(event.type, 'project.time.updated');
    assert.equal(event.id, DELIVERY);
    // UnknownWebhookEvent keeps `type` as string, so the union does not narrow; cast to the known shape here.
    const data = event.data as { project_ids: string[]; policy_id: string };
    assert.deepEqual(data.project_ids, ['6d4d39f0-b925-4ce6-8ac0-0650f5d1a479']);
    assert.equal(data.policy_id, 'strict-v1');
  });

  it('accepts raw bytes and Headers instances, and matches names case-insensitively', async () => {
    const h = new Headers({ 'Tandem-Delivery': DELIVERY, 'Tandem-Timestamp': TIMESTAMP, 'Tandem-Signature': VECTOR_SIGNATURE });
    const event = await verify({ headers: h, body: new TextEncoder().encode(BODY), secret: SECRET, now: NOW });
    assert.equal(event.id, DELIVERY);
    const upper = { 'TANDEM-DELIVERY': DELIVERY, 'TANDEM-TIMESTAMP': TIMESTAMP, 'TANDEM-SIGNATURE': VECTOR_SIGNATURE };
    assert.equal((await verify({ headers: upper, body: BODY, secret: SECRET, now: NOW })).id, DELIVERY);
  });

  it('accepts when one of several candidate signatures matches', async () => {
    const signature = `v1=${'0'.repeat(64)} ${VECTOR_SIGNATURE}`;
    assert.equal((await verify({ headers: headers({ 'tandem-signature': signature }), body: BODY, secret: SECRET, now: NOW })).id, DELIVERY);
  });

  it('rejects a wrong secret, a changed body and a changed timestamp', async () => {
    assert.equal(await codeOf(verify({ headers: headers(), body: BODY, secret: 'whsec_wrong', now: NOW })), 'signature_invalid');
    assert.equal(await codeOf(verify({ headers: headers(), body: BODY.replace('rev_187', 'rev_188'), secret: SECRET, now: NOW })), 'signature_invalid');
    assert.equal(await codeOf(verify({ headers: headers({ 'tandem-timestamp': String(NOW + 1) }), body: BODY, secret: SECRET, now: NOW })), 'signature_invalid');
  });

  it('rejects a signature with no v1 candidate', async () => {
    assert.equal(await codeOf(verify({ headers: headers({ 'tandem-signature': 'v2=abc' }), body: BODY, secret: SECRET, now: NOW })), 'signature_invalid');
  });

  it('enforces the replay window in both directions', async () => {
    assert.equal(await codeOf(verify({ headers: headers(), body: BODY, secret: SECRET, now: NOW + 301 })), 'timestamp_out_of_window');
    assert.equal(await codeOf(verify({ headers: headers(), body: BODY, secret: SECRET, now: NOW - 301 })), 'timestamp_out_of_window');
    assert.equal((await verify({ headers: headers(), body: BODY, secret: SECRET, now: NOW + 300 })).id, DELIVERY);
    assert.equal(await codeOf(verify({ headers: headers(), body: BODY, secret: SECRET, now: NOW + 61, toleranceSeconds: 60 })), 'timestamp_out_of_window');
  });

  it('requires the three Tandem headers', async () => {
    assert.equal(await codeOf(verify({ headers: headers({ 'tandem-signature': undefined }), body: BODY, secret: SECRET, now: NOW })), 'signature_missing');
    assert.equal(await codeOf(verify({ headers: headers({ 'tandem-delivery': undefined }), body: BODY, secret: SECRET, now: NOW })), 'signature_missing');
  });

  it('refuses a parsed object: the signature covers exact bytes', async () => {
    const parsed = JSON.parse(BODY) as unknown as string;
    assert.equal(await codeOf(verify({ headers: headers(), body: parsed, secret: SECRET, now: NOW })), 'raw_body_required');
  });

  it('refuses a delivery header that does not match the signed event id', async () => {
    // The delivery id is not signed, so the signature still verifies; the mismatch is caught by the id check.
    assert.equal(
      await codeOf(verify({ headers: headers({ 'tandem-delivery': '00000000-0000-4000-8000-000000000000' }), body: BODY, secret: SECRET, now: NOW })),
      'delivery_mismatch',
    );
  });

  it('returns unknown future types verified but untyped', async () => {
    const future = BODY.replace('project.time.updated', 'project.new.thing');
    const vector = await signatureFor(future);
    const event = await verify({ headers: headers({ 'tandem-signature': vector }), body: future, secret: SECRET, now: NOW });
    assert.equal(event.type, 'project.new.thing');
  });

  it('accepts a signed ping', async () => {
    const ping = `{"id":"${DELIVERY}","type":"ping","created_at":"2026-01-01T00:00:00Z","data":{}}`;
    const event = await verify({ headers: headers({ 'tandem-signature': await signatureFor(ping) }), body: ping, secret: SECRET, now: NOW });
    assert.equal(event.type, 'ping');
  });
});

/** Same algorithm as the server, built with the Web Crypto API this package uses. */
async function signatureFor(body: string): Promise<string> {
  const key = await globalThis.crypto.subtle.importKey('raw', new TextEncoder().encode(SECRET), { name: 'HMAC', hash: 'SHA-256' }, false, ['sign']);
  const mac = new Uint8Array(await globalThis.crypto.subtle.sign('HMAC', key, new TextEncoder().encode(`${TIMESTAMP}.${body}`)));
  return `v1=${Array.from(mac, (b) => b.toString(16).padStart(2, '0')).join('')}`;
}
