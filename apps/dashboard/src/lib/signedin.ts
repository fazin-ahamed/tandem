// SPDX-License-Identifier: AGPL-3.0-only
// The landing page can read this display hint. Keep it host-only like the HttpOnly session.
const NAME = 'tandem_signed_in';

export function signedIn(on: boolean) {
  const secure = location.protocol === 'https:' ? '; Secure' : '';
  document.cookie = `${NAME}=${on ? '1' : ''}; Path=/; SameSite=Lax; Max-Age=${on ? 30 * 86_400 : 0}${secure}`;
}
