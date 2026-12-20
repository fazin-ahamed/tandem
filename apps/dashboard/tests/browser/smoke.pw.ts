// SPDX-License-Identifier: AGPL-3.0-only
// Browser smoke test: one page loads, the skip link reaches main content by keyboard, one interaction
// (a sign-in attempt) shows its alert, and nothing scrolls sideways at phone width.
import { expect, test } from '@playwright/test';

test('the sign-in page loads and the skip link moves focus to main content', async ({ page }) => {
  await page.goto('/login');
  await expect(page.getByRole('heading', { name: 'Sign in' })).toBeVisible();

  await page.keyboard.press('Tab');
  const skip = page.getByRole('link', { name: 'Skip to main content' });
  await expect(skip).toBeFocused();
  await expect(skip).toBeVisible();

  await page.keyboard.press('Enter');
  await expect
    .poll(() => page.evaluate(() => document.activeElement?.id ?? ''))
    .toBe('main');
});

test('a sign-in attempt shows its error alert', async ({ page }) => {
  await page.goto('/login?with=code');
  const input = page.getByLabel(/Sign-in code/);
  const submit = page.getByRole('button', { name: 'Sign in' });
  await expect(submit).toBeDisabled();

  await input.fill('test-code');
  await expect(submit).toBeEnabled();
  await submit.click();

  // There is no API server in this test, so the attempt fails; the page must say so, not hang.
  await expect(page.getByRole('alert').first()).toBeVisible();
});

test('no horizontal scrolling at 360px on the main pages', async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 800 });
  for (const path of ['/login', '/', '/dashboard', '/projects', '/sessions', '/agents', '/connections', '/setup', '/settings', '/leaderboard', '/developers']) {
    await page.goto(path);
    await expect(page.locator('#main')).toBeVisible();
    const overflow = await page.evaluate(
      () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
    );
    expect(overflow, `horizontal overflow on ${path}`).toBeLessThanOrEqual(1);
  }
});
