// SPDX-License-Identifier: AGPL-3.0-only
import adapter from '@sveltejs/adapter-static';
import { sveltekit } from '@sveltejs/kit/vite';
import tailwindcss from '@tailwindcss/vite';
import { defineConfig } from 'vite';

// The development server proxies the API so cookies and the origin check behave as in production.
const api = process.env.TANDEM_API ?? 'http://127.0.0.1:8080';

export default defineConfig({
  plugins: [
    tailwindcss(),
    sveltekit({
      // The server sends the .br and .gz copies as they are, so nothing is compressed per request.
      adapter: adapter({ fallback: '200.html', precompress: true }),
      prerender: { entries: ['/dashboard', '/sessions', '/leaderboard', '/settings', '/review', '/login', '/setup', '/pair', '/projects', '/agents', '/docs'] },
      csp: {
        mode: 'hash',
        directives: {
          'default-src': ['self'],
          'script-src': ['self'],
          // Component styles set widths and tones through style attributes.
          'style-src': ['self', 'unsafe-inline'],
          // Members' pictures come from Slack's own picture host, which the server checks before it stores an address.
          'img-src': ['self', 'data:', 'https://avatars.slack-edge.com'],
          'font-src': ['self'],
          'connect-src': ['self'],
        },
      },
    }),
  ],
  server: {
    proxy: { '/api': { target: api, changeOrigin: true, headers: { origin: api } } },
  },
});
