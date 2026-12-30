// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from 'vitest';
import { readLabel, scopesLabel } from './access.ts';

describe('access log wording', () => {
  it('names each kind of read the server records, and a fallback for any other', () => {
    expect(readLabel('time.read')).toBe('read your hours');
    expect(readLabel('measurement.create')).toBe('pinned a figure of your hours');
    expect(readLabel('something.new')).toBe('read your data');
  });

  it('says what an app may see, and never hides a permission it does not know', () => {
    expect(scopesLabel(['time:read', 'evidence:read'])).toBe('your hours, why time counted');
    expect(scopesLabel(['new:thing'])).toBe('new:thing');
  });
});
