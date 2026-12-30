// SPDX-License-Identifier: AGPL-3.0-only
// Research help with the API mocked: nothing is sent before agreement, an answer is exactly four fields, no
// activity is read for it, and the whole flow works from the keyboard.
import { expect, test, type Page } from '@playwright/test';

const SCENARIOS = [{ id: 'reading-docs', version: 1, title: 'Reading before writing', steps: ['A developer reads a page.', 'They write a function.'] }];

async function serve(page: Page) {
  const writes: { path: string; body: unknown }[] = [];
  const read: string[] = [];
  const state = { participating: false, dismissed: false, answered: [] as string[] };
  await page.route('**/api/v1/**', async (route) => {
    const request = route.request();
    const path = new URL(request.url()).pathname;
    const json = (body: unknown) => route.fulfill({ contentType: 'application/json', body: JSON.stringify(body) });
    if (path === '/api/v1/stream') return route.fulfill({ contentType: 'text/event-stream', body: '' });
    if (request.method() !== 'GET') {
      const body = request.postDataJSON();
      writes.push({ path, body });
      if (path === '/api/v1/me/research-preferences') {
        if (body.participating !== undefined) state.participating = body.participating;
        state.dismissed ||= body.dismissed === true || body.participating === false;
      }
      if (path === '/api/v1/research/contributions') state.answered.push(`${body.scenario_id}@${body.scenario_version}`);
      return route.fulfill({ status: 204 });
    }
    read.push(path);
    if (path === '/api/v1/me') return json({ id: '1', handle: 'ada', display_name: 'Ada', public: false });
    if (path === '/api/v1/auth/methods') return json({ invite_code: true, hackclub: false, model_estimated: false, model_synthetic: false });
    if (path === '/api/v1/me/research-preferences') return json({ consent_version: 1, invite: false, ...state });
    if (path === '/api/v1/research/scenarios') return json(SCENARIOS);
    if (path === '/api/v1/research/contribution-schema')
      return json({ schema_version: 1, consent_version: 1, kept_days: 365, responses: [], fields: ['scenario_id', 'scenario_version', 'response', 'schema_version'] });
    if (path === '/api/v1/access-log') return json({ next: null, reads: [] });
    if (path === '/api/v1/evidence-requests') return json({ next: null, requests: [] });
    return route.fulfill({ status: 404, contentType: 'application/json', body: '{"code":"not_found"}' });
  });
  return { writes, read };
}

test('an answer is sent only after agreeing, holds four fields, and reads no activity', async ({ page }) => {
  const { writes, read } = await serve(page);
  await page.setViewportSize({ width: 360, height: 700 });
  await page.goto('/settings?section=learning');
  const opener = page.getByRole('button', { name: 'See how I can help' });
  await opener.focus();
  await page.keyboard.press('Enter');
  const dialog = page.getByRole('dialog', { name: 'Help Tandem understand how we build.' });
  await expect(dialog.getByText('will never change your tracked hours or rewards', { exact: false })).toBeVisible();
  expect(writes, 'opening it sends nothing').toEqual([]);

  await dialog.getByRole('button', { name: 'I agree, show an example' }).click();
  await expect(dialog.getByRole('heading', { name: 'Reading before writing' })).toBeVisible();
  const send = dialog.getByRole('button', { name: 'Send answer' });
  await expect(send, 'no answer is chosen in advance').toBeDisabled();
  await dialog.getByRole('radio', { name: 'Not sure' }).focus();
  await page.keyboard.press('Space');
  await send.click();
  await expect(dialog.getByText('Thanks for helping improve Tandem.', { exact: false })).toBeVisible();

  expect(writes).toEqual([
    { path: '/api/v1/me/research-preferences', body: { participating: true, consent_version: 1 } },
    { path: '/api/v1/research/contributions', body: { scenario_id: 'reading-docs', scenario_version: 1, response: 'not_sure', schema_version: 1 } },
  ]);
  expect(read.filter((p) => /overview|timeline|events|projects|time|breakdown|export/.test(p))).toEqual([]);
  await page.keyboard.press('Escape');
  await expect(dialog).toBeHidden();
  const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
  expect(overflow).toBeLessThanOrEqual(1);
});

test('saying no sends only the refusal', async ({ page }) => {
  const { writes } = await serve(page);
  await page.goto('/settings?section=learning');
  await page.getByRole('button', { name: 'See how I can help' }).click();
  await page.getByRole('dialog').getByRole('button', { name: 'No thanks' }).click();
  await expect(page.getByRole('dialog')).toBeHidden();
  expect(writes).toEqual([{ path: '/api/v1/me/research-preferences', body: { dismissed: true } }]);
});

test('the examples open whichever of their two files arrives first', async ({ page }) => {
  await serve(page);
  // The order that left the dialog blank for good: the schema lands while the examples are still on their way.
  await page.route('**/api/v1/research/scenarios', async (route) => {
    await new Promise((done) => setTimeout(done, 500));
    await route.fulfill({ json: SCENARIOS });
  });
  await page.goto('/settings?section=learning');
  await page.getByRole('button', { name: 'See how I can help' }).click();
  await expect(page.getByRole('button', { name: 'I agree, show an example' })).toBeVisible();
});

test('a scoped dispute previews the exact interval and allows a refusal without sharing', async ({ page }) => {
  const { writes } = await serve(page);
  await page.route('**/api/v1/evidence-requests', route => route.fulfill({ json: { next: null, requests: [{
    id: 'window', app_name: 'Organizer', project_id: 'project', purpose: 'dispute', status: 'awaiting_owner',
    extra: ['intervals'], created_at: '2026-12-18T00:00:00Z',
    interval_from_ms: Date.parse('2026-12-15T12:00:00Z'), interval_to_ms: Date.parse('2026-12-15T12:02:00Z'),
    summary: { from: '2026-12-11T00:00:00Z', to: '2026-12-18T00:00:00Z', status: 'ok', revision: 'r1', policy_id: 'test' },
  }] } }));
  await page.goto('/settings?section=privacy');
  const card = page.locator('#evidence li').filter({ hasText: 'Organizer' });
  await expect(card).toContainText('2026-12-15T12:00:00.000Z until 2026-12-15T12:02:00.000Z');
  await expect(card).toContainText('May Organizer see the intervals');
  await expect(card).toContainText('No intervals are shared before approval');
  await expect(card).not.toContainText('every stretch');
  await expect(card).not.toContainText('small sample');
  expect(writes).toEqual([]);
  await card.getByRole('button', { name: 'Deny' }).click();
  await expect.poll(() => writes).toEqual([{ path: '/api/v1/evidence-requests/window/decision', body: { decision: 'deny' } }]);
});

test('pending requests use the grant identity even when apps share a name', async ({ page }) => {
  const { writes } = await serve(page);
  await page.route('**/api/v1/grants', route => route.fulfill({ json: ['one','two'].map((id, i) =>
    ({id, app_name: 'Club', scopes: ['evidence:read'], last_used_at: null, pending_requests: i})) }));
  await page.route('**/api/v1/evidence-requests?pending_for=two', route => route.fulfill({ json: { next: null, requests: [{
    id: 'answer', app_name: 'Club', project_id: 'p', purpose: 'verification', status: 'awaiting_owner',
    extra: ['answer'], required_direct_ms: 60001, created_at: '2026-12-18T00:00:00Z',
    summary: { from: '2026-12-11T00:00:00Z', to: '2026-12-18T00:00:00Z', status: 'supported', revision: 'r1', policy_id: 'test' },
  }] } }));
  await page.goto('/settings?section=apps');
  const link = page.getByRole('link', {name:'Requests (1)'});
  await expect(link).toHaveCount(1);
  await link.click();
  await expect(page.locator('#evidence li')).toContainText('60.001 seconds');
  await expect(page.getByRole('button', {name:'Share only the answer'})).toBeVisible();
  await expect(page.locator('#evidence li')).not.toContainText('sample');
  await page.getByRole('link', {name:'Show all requests'}).click();
  await expect(page.locator('#evidence')).toContainText('No app has asked');
  expect(writes).toEqual([]);
});
