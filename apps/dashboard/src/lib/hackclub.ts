// SPDX-License-Identifier: AGPL-3.0-only
// Sign in with Hack Club. The server sends back only a short code, never a provider message; these are its sentences.

const failures: Record<string, string> = {
  denied: 'Hack Club sign-in was cancelled. Try again when you’re ready.',
  state: 'That sign-in expired or was already used. Start again.',
  provider: 'Hack Club didn’t answer. Try again shortly.',
  identity: 'Hack Club’s sign-in couldn’t be verified. Try again.',
  signed_out: 'Sign in to Tandem first, then connect Hack Club from Settings.',
  wrong_account: 'You’re signed in as another member. Sign in as the member you’re connecting, then try again.',
  linked_elsewhere: 'That Hack Club account already belongs to another Tandem member.',
  already_linked: 'This account already has a different Hack Club account. Disconnect it first.',
  unavailable: 'Tandem couldn’t finish signing you in. Try again shortly.',
};

/** The error to show for a sign-in code from the URL, or null when there's none. */
export function hackClubError(code: string | null): Error | null {
  return code ? new Error(failures[code] ?? 'Sign-in didn’t finish. Try again.') : null;
}

const statuses: Record<string, string> = {
  needs_submission: 'Not submitted yet',
  pending: 'Under review',
  verified: 'Verified',
  ineligible: 'Not eligible',
};

/** Hack Club's verification of the member, in words. */
export const verificationLabel = (status: string | null | undefined): string =>
  (status && statuses[status]) || 'Not reported';
