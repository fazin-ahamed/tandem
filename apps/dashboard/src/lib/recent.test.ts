// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from 'vitest';
import { needsRecentSignIn, signInAgain } from './recent.ts';

describe('signing in again before a sensitive action', () => {
  it('recognises only the recent sign-in refusal', () => {
    expect(needsRecentSignIn({ code: 'recent_sign_in_required' })).toBe(true);
    expect(needsRecentSignIn({ code: 'unauthorized' })).toBe(false);
    expect(needsRecentSignIn(null)).toBe(false);
  });

  it('sends members to reauthenticate with Hack Club before returning to settings', () => {
    expect(signInAgain('/settings?delete=1')).toBe('/api/v1/auth/hackclub/start?reauth=true&next=%2Fsettings%3Fdelete%3D1');
  });
});
