// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from 'vitest';
import { hackClubError, verificationLabel } from './hackclub.ts';

describe('sign-in failures', () => {
  it('turns every code the server sends into a sentence, and nothing without a code', () => {
    for (const code of ['denied', 'state', 'provider', 'identity', 'signed_out', 'wrong_account', 'linked_elsewhere', 'already_linked', 'unavailable']) {
      const error = hackClubError(code);
      expect(error?.message, code).not.toMatch(/^Sign-in didn/);
    }
    expect(hackClubError(null)).toBeNull();
    expect(hackClubError('something-new')?.message).toMatch(/didn’t finish/);
  });

  it('says what verification means', () => {
    expect(verificationLabel('verified')).toBe('Verified');
    expect(verificationLabel(null)).toBe('Not reported');
  });
});
