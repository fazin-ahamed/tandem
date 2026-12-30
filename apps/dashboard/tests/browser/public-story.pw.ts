// SPDX-License-Identifier: AGPL-3.0-only
import { test, expect } from '@playwright/test';
import { fileURLToPath } from 'node:url';

test('the landing page only counts while you are here, and the page fits every screen', async ({ page }) => {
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
  // Both of them time this visit. Yours stops when you wander off, and your agent's doesn't.
  const hero = page.locator('.hero'), you = hero.locator('.tag').first(), agent = hero.locator('.tag').last();
  const seconds = async (of: typeof you) => { const [m, s] = (await of.locator('b').innerText()).split(':').map(Number); return m * 60 + s; };
  await page.clock.pauseAt(Date.now() + 60_000);
  await page.mouse.move(300, 300);
  await expect(hero).not.toHaveClass(/away/);
  await page.clock.runFor(4000);
  await expect(hero).not.toHaveClass(/away/);
  await page.clock.runFor(30_000);
  await expect(hero).toHaveClass(/away/);
  await expect(agent).toContainText('not counted');
  const mine = await seconds(you), its = await seconds(agent);
  expect(its - mine).toBeGreaterThan(20);
  await page.clock.runFor(10_000);
  expect(await seconds(you)).toBe(mine);
  expect(await seconds(agent)).toBe(its + 10);
  await page.mouse.move(320, 300);
  await expect(hero).not.toHaveClass(/away/);
  await page.clock.runFor(3000);
  expect(await seconds(you)).toBe(mine + 3);
  await page.clock.resume();

  // Picking a square, a day and the repo links switch each change what is said next to them.
  await page.getByRole('button', { name: 'Amp', exact: true }).click();
  await expect(page.locator('.told h3')).toHaveText('Amp tells Tandem when');
  await expect(page.locator('.says')).toHaveText('i only say when i run');
  const month = page.getByRole('slider', { name: 'Day of the month' });
  await month.press('Home');
  for (let i = 0; i < 3; i++) await month.press('ArrowRight');
  await expect(page.locator('#month .day')).toHaveText('The 4th was a nap.');
  await expect(month).toHaveAttribute('aria-valuetext', 'The 4th was a nap.');
  const links = page.getByRole('switch', { name: 'Send repo links' }), choice = page.locator('#privacy .choice');
  const stays = page.locator('.side').first(), goes = page.locator('.side').last();
  await expect(links).toBeChecked();
  await expect(goes).toContainText('Repo links');
  await links.click();
  await expect(links).not.toBeChecked();
  await expect(stays).toContainText('Repo links');
  await expect(choice).toContainText('Repo links stay with you');

  await page.getByRole('tab', { name: 'Windows' }).click();
  await expect(page.getByRole('tabpanel', { name: 'Windows' })).toBeVisible();
  await page.getByRole('tab', { name: 'Windows' }).press('ArrowRight');
  await expect(page.getByRole('tabpanel', { name: 'macOS' })).toBeVisible();
  expect(errors).toEqual([]);
});
