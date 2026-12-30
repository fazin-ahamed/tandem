// SPDX-License-Identifier: AGPL-3.0-only
import { existsSync, readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { expect, test } from 'vitest';

const here = fileURLToPath(new URL('../../static/water.js', import.meta.url));
const landing = fileURLToPath(new URL('../../../../site/water.js', import.meta.url));

// The dashboard is also built on its own, without the landing page beside it.
test.skipIf(!existsSync(landing))('the way-in pages draw the same water as the landing page', () => {
  expect(readFileSync(here, 'utf8')).toBe(readFileSync(landing, 'utf8'));
});
