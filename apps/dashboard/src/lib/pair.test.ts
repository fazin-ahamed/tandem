// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from 'vitest';
import { approvedUrl, defaultDeviceName, deniedUrl, parsePairing } from './pair.ts';

const challenge = 'a'.repeat(43);
const state = 'S'.repeat(43);
const query = (overrides: Record<string, string> = {}) =>
  new URLSearchParams({ port: '8123', state, challenge, platform: 'linux-x86_64', ...overrides });

describe('the pairing request', () => {
  it('accepts a request the terminal makes', () => {
    expect(parsePairing(query())).toEqual({ port: 8123, state, challenge, platform: 'linux-x86_64' });
  });

  it('keeps the port to an integer from 1024 to 65535', () => {
    for (const port of ['1023', '65536', '0', '-1', '01024', '80.5', '8080abc', '', ' 8080', '1e4']) {
      expect(parsePairing(query({ port })), port).toBeNull();
    }
    expect(parsePairing(query({ port: '1024' }))?.port).toBe(1024);
    expect(parsePairing(query({ port: '65535' }))?.port).toBe(65535);
  });

  it('needs a 43-character base64url challenge', () => {
    for (const bad of ['a'.repeat(42), 'a'.repeat(44), `${'a'.repeat(42)}+`, `${'a'.repeat(42)}=`, '']) {
      expect(parsePairing(query({ challenge: bad })), bad).toBeNull();
    }
  });

  it('bounds the state and the platform', () => {
    expect(parsePairing(query({ state: 'x'.repeat(19) }))).toBeNull();
    expect(parsePairing(query({ state: 'x'.repeat(129) }))).toBeNull();
    expect(parsePairing(query({ state: 'x'.repeat(20) }))).not.toBeNull();
    for (const bad of ['', 'linux x86', '../etc', 'Linux', 'a'.repeat(41)]) {
      expect(parsePairing(query({ platform: bad })), bad).toBeNull();
    }
  });

  it('refuses a request with any part missing', () => {
    for (const key of ['port', 'state', 'challenge', 'platform']) {
      const params = query();
      params.delete(key);
      expect(parsePairing(params), key).toBeNull();
    }
  });
});

describe('where the browser is sent back', () => {
  const pairing = parsePairing(query())!;

  it('is always this computer, on the port the request named', () => {
    for (const url of [approvedUrl(pairing, 'tdp_code'), deniedUrl(pairing)]) {
      expect(url.startsWith('http://127.0.0.1:8123/callback?')).toBe(true);
    }
  });

  it('carries the code and the state on approval, and an error on denial', () => {
    const approved = new URL(approvedUrl(pairing, 'tdp_a&b c'));
    expect(approved.searchParams.get('code')).toBe('tdp_a&b c');
    expect(approved.searchParams.get('state')).toBe(state);
    const denied = new URL(deniedUrl(pairing));
    expect(denied.searchParams.get('error')).toBe('denied');
    expect(denied.searchParams.get('state')).toBe(state);
    expect(denied.searchParams.has('code')).toBe(false);
  });
});

describe('the default device name', () => {
  it('names the system, never the person or the machine', () => {
    expect(defaultDeviceName('linux-x86_64')).toBe('Linux computer');
    expect(defaultDeviceName('macos-aarch64')).toBe('Mac computer');
    expect(defaultDeviceName('plan9-mips')).toBe('This computer');
  });
});
