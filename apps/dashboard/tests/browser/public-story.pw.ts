// SPDX-License-Identifier: AGPL-3.0-only
import { test, expect } from '@playwright/test';
import { fileURLToPath } from 'node:url';

test('the landing page clocks only count while you are here, and the page fits every screen', async ({ page }) => {
  const errors: string[] = [];
  page.on('pageerror', e => errors.push(e.message));
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await page.clock.install();
  await page.route('**/*', route => {
    const { origin, pathname } = new URL(route.request().url());
    if (origin !== 'https://story.test' || pathname.startsWith('/api/')) return route.fulfill({ status: 404 });
    return route.fulfill({ path: fileURLToPath(new URL('../../../../site' + pathname, import.meta.url)) });
  });
  await page.goto('https://story.test/index.html');
  await page.evaluate(() => document.fonts.ready);
  for (const width of [1280, 1024, 820, 768, 390, 320]) {
    await page.setViewportSize({ width, height: 900 });
    await page.evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
    expect(await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth)).toBeLessThanOrEqual(0);
  }

  await page.setViewportSize({ width: 1280, height: 900 });
  // The clocks time this visit. Yours stops when you wander off, and your agent's doesn't.
  const clocks = page.locator('.clocks'), counted = clocks.locator('.time').first(), not = clocks.locator('.time').last();
  const seconds = async (of: typeof counted) => { const [m, s] = (await of.locator('b').innerText()).split(':').map(Number); return m * 60 + s; };
  await page.mouse.move(300, 300);
  await expect(clocks).not.toHaveClass(/away/);
  await page.clock.runFor(4000);
  await expect(clocks).not.toHaveClass(/away/);
  await page.clock.runFor(30_000);
  await expect(clocks).toHaveClass(/away/);
  const mine = await seconds(counted), alone = await seconds(not);
  expect(alone).toBeGreaterThan(20);
  await page.clock.runFor(10_000);
  expect(await seconds(counted)).toBe(mine);
  expect(await seconds(not)).toBe(alone + 10);
  await page.mouse.move(320, 300);
  await expect(clocks).not.toHaveClass(/away/);
  await page.clock.runFor(3000);
  expect(await seconds(counted)).toBe(mine + 3);
  await clocks.locator('.pair').click({ position: { x: 60, y: 200 } });
  await expect(clocks.locator('.bubble').first()).toHaveText('hey!');

  // Picking a square, a day and the repo links switch each change what is said next to them.
  await page.getByRole('button', { name: 'Amp', exact: true }).click();
  await expect(page.locator('.told h3')).toHaveText('Amp tells Tandem when');
  await page.getByRole('button', { name: /^The 4th/ }).click();
  await expect(page.locator('#month .pen')).toHaveText('the 4th was a nap');
  const sent = page.locator('.goes').getByText('Repo links'), kept = page.locator('.stays').getByText('Repo links');
  await expect(sent).toBeVisible();
  await expect(kept).toBeHidden();
  await page.getByRole('switch', { name: 'Send repo links' }).click();
  await expect(sent).toBeHidden();
  await expect(kept).toBeVisible();

  await page.getByRole('tab', { name: 'Windows' }).click();
  await expect(page.getByRole('tabpanel', { name: 'Windows' })).toBeVisible();
  await page.getByRole('tab', { name: 'Windows' }).press('ArrowRight');
  await expect(page.getByRole('tabpanel', { name: 'macOS' })).toBeVisible();
  expect(errors).toEqual([]);
});
