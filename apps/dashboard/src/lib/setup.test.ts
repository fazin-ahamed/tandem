// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from 'vitest';
import shell from '../../static/install.sh?raw';
import windows from '../../static/windows.txt?raw';
import { detect, editorCommand, HOSTED, installCommand, RELEASE } from './setup.ts';

describe('setup', () => {
  it('picks the system from the browser', () => {
    expect(detect('Mozilla/5.0 (Windows NT 10.0; Win64; x64)')).toBe('windows');
    expect(detect('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)')).toBe('mac');
    expect(detect('Mozilla/5.0 (X11; Linux x86_64)')).toBe('linux');
  });

  it('is one short paste on the hosted site', () => {
    expect(installCommand('linux', HOSTED)).toBe(`curl -fsSL ${HOSTED}/install.sh | sh`);
    expect(installCommand('windows', HOSTED)).toBe(`irm ${HOSTED}/windows.txt | iex`);
  });

  it('pairs with another server when that one serves the page', () => {
    expect(installCommand('mac', 'https://tandem.example')).toContain('TANDEM_SERVER=https://tandem.example sh');
    expect(installCommand('windows', 'https://tandem.example')).toContain('$env:TANDEM_SERVER="https://tandem.example"');
  });

  it('serves scripts that pin the release the page names', () => {
    expect(shell).toContain(`version=${RELEASE}\n`);
    expect(windows).toContain(`'${RELEASE}'`);
  });

  it('keeps a copy of old editor settings', () => {
    expect(editorCommand('linux', 'https://t/api', 'k')).toContain('.wakatime.cfg.bak');
    expect(editorCommand('windows', 'https://t/api', 'k')).toContain('`napi_key = k');
  });
});
