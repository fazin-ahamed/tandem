import { describe, expect, it } from 'vitest';
import { CHROME_EXTENSION_ID, CHROME_PUBLIC_KEY, FIREFOX_ID, PERMISSIONS, buildManifest } from './manifest';
import { RESEARCH_SITES, originPattern } from './lib/sites';
import { LOCAL_MATCHES } from './lib/probe';

/** Chrome derives the ID from SHA-256 of the DER public key: first 16 bytes, each nibble mapped to a..p. */
async function idFromKey(base64Key: string): Promise<string> {
  const der = Uint8Array.from(atob(base64Key), (char) => char.charCodeAt(0));
  const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', der)).subarray(0, 16);
  let id = '';
  for (const byte of digest) id += String.fromCharCode(97 + (byte >> 4)) + String.fromCharCode(97 + (byte & 15));
  return id;
}

describe('Chrome key and extension ID', () => {
  it('the committed public key derives the fixed extension ID', async () => {
    expect(await idFromKey(CHROME_PUBLIC_KEY)).toBe(CHROME_EXTENSION_ID);
    expect(CHROME_EXTENSION_ID).toBe('mckigbklgahfapgccbfcojpppngappjd');
  });

  it('the chromium build ships that key, and Firefox gets the gecko id instead', () => {
    expect(buildManifest('chromium').key).toBe(CHROME_PUBLIC_KEY);
    expect(buildManifest('chromium').browser_specific_settings).toBeUndefined();
    expect(buildManifest('firefox').key).toBeUndefined();
    expect(buildManifest('firefox').browser_specific_settings).toEqual({
      gecko: { id: 'tandem@fazin.surf', data_collection_permissions: { required: ['none'] } },
    });
    expect(FIREFOX_ID).toBe('tandem@fazin.surf');
  });
});

describe('manifest permissions (least privilege)', () => {
  const manifest = buildManifest('chromium');

  it('never runs in private windows (Chromium); Firefox is private-off by default', () => {
    expect(manifest.incognito).toBe('not_allowed');
  });

  it('asks only for the listed extension permissions', () => {
    expect([...(manifest.permissions ?? [])].sort()).toEqual([...PERMISSIONS].sort());
    expect(manifest.permissions).not.toContain('tabs');
    expect(manifest.permissions).not.toContain('history');
    expect(manifest.permissions).not.toContain('webRequest');
    expect(manifest.permissions).not.toContain('cookies');
    expect(manifest.permissions).not.toContain('clipboardRead');
    expect(manifest.permissions).not.toContain('activeTab');
  });

  it('gives always-on host access only to localhost, 127.0.0.1 and [::1], over http and https', () => {
    expect(manifest.host_permissions).toEqual([...LOCAL_MATCHES]);
    for (const pattern of manifest.host_permissions ?? []) {
      expect(pattern).toMatch(/^https?:\/\/(localhost|127\.0\.0\.1|\[::1\])\/\*$/);
    }
  });

  it('makes every documentation and AI site an optional host permission, one per exact host', () => {
    expect(manifest.optional_host_permissions).toEqual(RESEARCH_SITES.map((site) => originPattern(site.host)));
    expect(manifest.optional_host_permissions).toHaveLength(13);
    expect(manifest.host_permissions).not.toEqual(expect.arrayContaining(manifest.optional_host_permissions ?? []));
  });

  it('has no broad patterns, no remote code and a strict extension CSP', () => {
    const everything = JSON.stringify(manifest);
    expect(everything).not.toContain('<all_urls>');
    expect(everything).not.toContain('*://*');
    expect(everything).not.toContain('https://*/*');
    expect(manifest.content_security_policy?.extension_pages).toBe("script-src 'self'; object-src 'none';");
    expect(manifest.content_security_policy?.extension_pages).not.toMatch(/unsafe|http/);
  });
});
