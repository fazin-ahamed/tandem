// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from 'vitest';
import { detect, editorCommand, installCommand, RELEASE } from './setup.ts';

describe('setup', () => {
  it('picks the system from the browser', () => {
    expect(detect('Mozilla/5.0 (Windows NT 10.0; Win64; x64)')).toBe('windows');
    expect(detect('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)')).toBe('mac');
    expect(detect('Mozilla/5.0 (X11; Linux x86_64)')).toBe('linux');
  });

  it('pins the release and pairs with this site', () => {
    for (const system of ['linux', 'windows', 'mac'] as const) {
      const command = installCommand(system, 'https://tandem.example');
      expect(command).toContain(RELEASE);
      expect(command).toContain('setup --server https://tandem.example');
    }
  });

  it('keeps a copy of old editor settings', () => {
    expect(editorCommand('linux', 'https://t/api', 'k')).toContain('.wakatime.cfg.bak');
    expect(editorCommand('windows', 'https://t/api', 'k')).toContain('`napi_key = k');
  });
});
