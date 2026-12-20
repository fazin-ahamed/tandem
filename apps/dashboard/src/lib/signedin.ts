// SPDX-License-Identifier: AGPL-3.0-only
// A hint, not a credential: the landing page on the parent domain (tandem.fazin.surf, served by Caddy) can't see
// the HttpOnly session cookie, so the dashboard leaves this readable flag for it to offer "Open dashboard" in place of
// sign-up. It holds nothing but "1", and a stale one only sends someone to the sign-in page.
const NAME = 'tandem_signed_in';

export function signedIn(on: boolean) {
  const host = location.hostname;
  const domain = host.startsWith('app.') ? `; Domain=${host.slice(4)}` : '';
  const secure = location.protocol === 'https:' ? '; Secure' : '';
  document.cookie = `${NAME}=${on ? '1' : ''}; Path=/; SameSite=Lax; Max-Age=${on ? 30 * 86_400 : 0}${domain}${secure}`;
}
