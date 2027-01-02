// SPDX-License-Identifier: AGPL-3.0-only
// Furry mode is off until someone asks, changes the page at once, and is still on after a reload.
import { expect, test } from '@playwright/test';

test('furry mode is a choice, and is remembered', async ({ page }) => {
  await page.goto('/settings');
  const flip = page.getByRole('switch', { name: 'Furry mode' });
  const root = page.locator('html');
  await expect(flip).not.toBeChecked();
  await expect(root).not.toHaveAttribute('data-furry');
  const plain = await page.locator('.furry .pal--you').getAttribute('src');

  await flip.click();
  await expect(root).toHaveAttribute('data-furry');
  await expect(page.locator('.furry .pal--you')).not.toHaveAttribute('src', plain!);

  await page.reload();
  await expect(flip).toBeChecked();
  await expect(root).toHaveAttribute('data-furry');

  await flip.click();
  await expect(root).not.toHaveAttribute('data-furry');
  await expect(page.locator('.furry .pal--you')).toHaveAttribute('src', plain!);
});
