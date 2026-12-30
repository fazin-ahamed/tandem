// SPDX-License-Identifier: AGPL-3.0-only
// A single-page app: the server only answers the API, so nothing renders ahead of time.
export const ssr = false;
// The pages listed in vite.config.ts still get an empty page of their own, which names the files that page needs.
// The browser then fetches them all at once, and not one round after another.
export const prerender = 'auto';
