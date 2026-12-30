// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from '@playwright/test';

test('shared learning only enrolls on request and distinguishes missing scores from zero', async ({page}) => {
  let participating = false;
  let sent = false;
  await page.route('**/api/v1/**', route => {
    const path = new URL(route.request().url()).pathname;
    if (path === '/api/v1/me') return route.fulfill({json:{id:'1', handle:'ada', display_name:'Ada'}});
    if (path === '/api/v1/me/research-preferences') return route.fulfill({json:{answered:[], consent_version:1, dismissed:false, invite:false, participating:false}});
    if (path === '/api/v1/me/time-feedback') {
      if (route.request().method() === 'PUT') {
        expect(route.request().postDataJSON()).toEqual({start_ms:1800000, minutes:0, release:'demo'});
        sent = true;
        return route.fulfill({status:204});
      }
      return route.fulfill({json:{starts:sent ? [] : [1800000],release:'demo'}});
    }
    if (path === '/api/v1/me/learning') {
      if (route.request().method() === 'PUT') {
        participating = route.request().postDataJSON().participating;
        return route.fulfill({status:204});
      }
      return route.fulfill({json: participating ? {participating, generation:1, training_windows:500, test_windows:100, brier:0, baseline:0.25, evaluated_at:new Date().toISOString()} : {participating,generation:0}});
    }
    return route.fulfill({json:{}});
  });
  await page.goto('/settings?section=learning');
  const toggle = page.getByRole('switch', {name:'Include my activity in shared learning'});
  await expect(toggle).not.toBeChecked();
  await page.getByText('What’s used, and what leaving does').click();
  await expect(page.getByText(/scores disappear for everyone until the next evaluation/)).toBeVisible();
  await expect(page.getByText(/waiting for enough activity/)).toBeVisible();
  await toggle.click();
  await expect(page.getByText(/Latest forecast error: 0\.0000/)).toBeVisible();
  await page.getByRole('combobox',{name:'Recent activity'}).click();
  await page.getByRole('option').first().click();
  await page.getByLabel('Minutes you worked').fill('0');
  await page.getByRole('button',{name:'Send time review'}).click();
  await expect(page.getByText('Review saved.')).toBeVisible();
  expect(sent).toBe(true);
  await toggle.click();
  await expect(page.getByText(/waiting for enough activity/)).toBeVisible();
  expect(participating).toBe(false);
});

test('an editor key can be saved and another created without reloading', async ({ page }) => {
  const labels: string[] = [];
  await page.route('**/api/v1/**', route => {
    const path = new URL(route.request().url()).pathname;
    if (path === '/api/v1/me') return route.fulfill({json:{id:'1',handle:'ada',display_name:'Ada'}});
    if (path === '/api/v1/devices/wakatime-keys') {
      labels.push(route.request().postDataJSON().label);
      return route.fulfill({json:{device_id:String(labels.length),api_url:'https://example.test',api_key:'fixture'}});
    }
    return route.fulfill({json:[]});
  });
  await page.goto('/settings?section=devices');
  await page.getByRole('tab',{name:'Editor plugin'}).click();
  const create = page.getByRole('button',{name:'Create key'});
  await create.click();
  const another = page.getByRole('button',{name:'Set up another key'});
  await another.click();
  await page.getByLabel('Key name').fill('Second editor');
  await create.click();
  await expect(another).toBeVisible();
  expect(labels).toEqual(['My editors','Second editor']);
});
