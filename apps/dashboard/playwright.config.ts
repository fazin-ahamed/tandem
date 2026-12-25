// SPDX-License-Identifier: AGPL-3.0-only
// The dashboard's browser smoke test. It runs against the static build (`vite preview`), with no API server:
// the sign-in page renders without one, and a failed sign-in attempt shows its error alert either way.
import { defineConfig } from '@playwright/test';

// Never run fixtures against an unrelated app that happens to use Vite's default port.
const port = Number(process.env.TANDEM_TEST_PORT || 4173);
const baseURL = `http://127.0.0.1:${port}`;

export default defineConfig({
  testDir: './tests/browser',
  // `.pw.ts`, not `.spec.ts`: vitest would otherwise collect these as unit tests.
  testMatch: '**/*.pw.ts',
  timeout: 30_000,
  webServer: {
    command: `pnpm preview --host 127.0.0.1 --port ${port} --strictPort`,
    url: `${baseURL}/login`,
    timeout: 30_000,
    reuseExistingServer: false,
  },
  use: { baseURL },
});
