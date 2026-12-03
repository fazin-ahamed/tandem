// SPDX-License-Identifier: AGPL-3.0-only
export const RECENT_SIGN_IN = 'recent_sign_in_required';

/** Whether a refusal is the "sign in again" one. */
export const needsRecentSignIn = (error: unknown): boolean => (error as { code?: string } | null)?.code === RECENT_SIGN_IN;

/** Where linked members sign in again before returning to `next`. */
export function signInAgain(next: string): string {
  return `/api/v1/auth/hackclub/start?reauth=true&next=${encodeURIComponent(next)}`;
}
