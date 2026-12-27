// SPDX-License-Identifier: AGPL-3.0-only
import { test, expect } from '@playwright/test';
import { fileURLToPath } from 'node:url';

test('the sample session keeps its clock across screen sizes and keyboard navigation', async ({ page }) => {
  const errors: string[] = [];
  page.on('pageerror', e => errors.push(e.message));
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await page.route('**/*', route => {
    const { origin, pathname } = new URL(route.request().url());
    if (origin !== 'https://story.test' || pathname.startsWith('/api/')) return route.fulfill({ status: 404 });
    return route.fulfill({ path: fileURLToPath(new URL('../../../../site' + pathname, import.meta.url)) });
  });
  await page.goto('https://story.test/index.html');
  await page.evaluate(() => document.fonts.ready);
  const clock = page.getByRole('slider', { name: 'Minutes into Sam’s session' });
  for (const width of [1280, 768, 390, 320]) {
    await page.setViewportSize({ width, height: 900 });
    await page.locator('#minutes').scrollIntoViewIfNeeded();
    await page.evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
    await expect(clock).toHaveAttribute('max', '30');
    await expect(clock).toHaveValue('30');
    await expect(page.locator('#mine')).toHaveText('12 min');
    await expect(page.locator('#theirs')).toHaveText('30 min');
    await expect(page.locator('#split')).toHaveText('2 min estimated review · 10 min direct testing · 18 min agent only');
    const boxes = await page.locator('#minutes .words, #leave, .tally, #week').evaluateAll(nodes =>
      nodes.map(n => n.getBoundingClientRect().toJSON()));
    if (process.env.TANDEM_TEST_SHOTS) await page.locator('#minutes').screenshot({path: process.env.TANDEM_TEST_SHOTS + '/story-' + width + '.png'});
    expect(boxes[0].bottom).toBeLessThanOrEqual(boxes[1].top);
    expect(boxes[2].bottom).toBeLessThanOrEqual(boxes[3].top);
  }
  await page.locator('.story button').first().press('Enter');
  await expect(clock).toHaveValue('2');
  await expect(page.locator('#split')).toContainText('2 min estimated review · 0 min direct testing');
  await page.getByRole('button', { name: 'Test', exact: true }).click();
  await expect(clock).toHaveValue('12');
  await clock.press('ArrowRight');
  await expect(page.locator('#mine')).toHaveText('12 min');
  await expect(page.locator('#split')).toContainText('1 min agent only');
  expect(errors).toEqual([]);
});
