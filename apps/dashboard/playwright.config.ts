// SPDX-License-Identifier: AGPL-3.0-only
// The dashboard's browser smoke test. It runs against the static build (`vite preview`), with no API server:
// the sign-in page renders without one, and a failed sign-in attempt shows its error alert either way.
import { defineConfig } from '@playwright/test';

export default defineConfig({
  testDir: './tests/browser',
  // `.pw.ts`, not `.spec.ts`: vitest would otherwise collect these as unit tests.
  testMatch: '**/*.pw.ts',
  timeout: 30_000,
  webServer: {
    command: 'pnpm preview --host 127.0.0.1 --port 4173 --strictPort',
    url: 'http://127.0.0.1:4173/login',
    timeout: 30_000,
    reuseExistingServer: !process.env.CI,
  },
  use: { baseURL: 'http://127.0.0.1:4173' },
});
