// SPDX-License-Identifier: AGPL-3.0-only
// A member's Slack picture shows beside their name under the page's own content policy, and a picture that fails to
// load leaves their first letter instead of a broken image.
import { expect, test, type Page } from '@playwright/test';

const PICTURE = 'https://avatars.slack-edge.com/2026-07-01/1_abc_512.png';
// A one pixel PNG.
const PNG = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==', 'base64');

async function serve(page: Page, picture: 'loads' | 'fails') {
  const violations: string[] = [];
  page.on('console', (message) => {
    if (/content security policy/i.test(message.text())) violations.push(message.text());
  });
  await page.route('https://avatars.slack-edge.com/**', (route) =>
    picture === 'loads' ? route.fulfill({ contentType: 'image/png', body: PNG }) : route.fulfill({ status: 404 }),
  );
  await page.route('**/api/v1/**', async (route) => {
    const path = new URL(route.request().url()).pathname;
    const json = (body: unknown) => route.fulfill({ contentType: 'application/json', body: JSON.stringify(body) });
    if (path === '/api/v1/stream') return route.fulfill({ contentType: 'text/event-stream', body: '' });
    if (path === '/api/v1/me')
      return json({ id: '1', handle: 'ada', display_name: 'Ada Lovelace', avatar_url: PICTURE, public: false });
    if (path === '/api/v1/auth/methods') return json({ invite_code: true, hackclub: false, model_estimated: false, model_synthetic: false });
    if (path === '/api/v1/leaderboard')
      return json({
        period: 'week',
        entries: [{ rank: 1, handle: 'ada', display_name: 'Ada Lovelace', avatar_url: PICTURE, public: false, seconds: 7200 }],
        me: { rank: 1, seconds: 7200 },
      });
    return route.fulfill({ status: 404, contentType: 'application/json', body: '{"code":"not_found"}' });
  });
  return violations;
}

test('the picture shows beside the name, and the content policy allows it', async ({ page }) => {
  const violations = await serve(page, 'loads');
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto('/leaderboard');
  const rail = page.locator('.rail-who');
  await expect(rail.locator('img')).toBeVisible();
  expect(await rail.locator('img').evaluate((img: HTMLImageElement) => img.naturalWidth)).toBe(1);
  await expect(page.locator('.board img')).toBeVisible();
  await expect(page.getByText(/can’t fully verify/)).toBeVisible();
  expect(violations, 'nothing was blocked by the content policy').toEqual([]);
});

test('a picture that fails to load leaves the first letter', async ({ page }) => {
  await serve(page, 'fails');
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto('/leaderboard');
  await expect(page.locator('.rail-who .avatar')).toHaveText('A');
  await expect(page.locator('.rail-who img')).toHaveCount(0);
});
