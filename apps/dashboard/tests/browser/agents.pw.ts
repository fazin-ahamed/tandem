// SPDX-License-Identifier: AGPL-3.0-only
// The Agents page shows one card per agent the recorder reported, with its runtime and the share you were there for,
// says so plainly when no agent ran, and fits a phone.
import { expect, test, type Page } from '@playwright/test';

const H = 3600;

async function serve(page: Page, ran: { value: string; seconds: number }[], counted: { value: string; seconds: number }[]) {
  const part = (p: { value: string; seconds: number }) => ({ state: 'reported', value: p.value, seconds: p.seconds });
  await page.route('**/api/v1/**', (route) => {
    const path = new URL(route.request().url()).pathname;
    const json = (body: unknown) => route.fulfill({ contentType: 'application/json', body: JSON.stringify(body) });
    if (path === '/api/v1/stream') return route.fulfill({ contentType: 'text/event-stream', body: '' });
    if (path === '/api/v1/me') return json({ id: '1', handle: 'ada', display_name: 'Ada Lovelace', public: false });
    if (path === '/api/v1/auth/methods') return json({ invite_code: true, hackclub: false, model_estimated: false, model_synthetic: false });
    if (path === '/api/v1/projects') return json([{ id: 'p1', name: 'tandem', archived: false, public: false, repo_url: '' }]);
    if (path === '/api/v1/overview')
      return json({ as_of: new Date().toISOString(), days: [], policy_id: 'strict-v1', provisional: false, revision: '1', sources: [] });
    if (path === '/api/v1/breakdown')
      return json({
        agent: {
          total_seconds: ran.reduce((a, p) => a + p.seconds, 0),
          dimensions: [
            { name: 'harness', parts: ran.map(part) },
            { name: 'model', parts: ran.length ? [part({ value: 'claude-opus-5-5', seconds: ran[0].seconds })] : [] },
          ],
        },
        counted: [{ name: 'harness', parts: counted.map(part) }],
        from: '',
        to: '',
        policy_id: 'strict-v1',
        revision: '1',
        produced: { input_tokens: 48_200_000, output_tokens: 1_900_000, runs_ended: 12, runs_with_tokens: 12, detail_expired: false },
      });
    return route.fulfill({ status: 404, contentType: 'application/json', body: '{"code":"not_found"}' });
  });
}

test('each agent gets a card with its runtime and the share you were there for', async ({ page }) => {
  await serve(page, [{ value: 'claude-code', seconds: 8 * H }, { value: 'codex', seconds: 2 * H }], [{ value: 'claude-code', seconds: 6 * H }]);
  await page.goto('/agents');
  const agents = page.getByRole('list', { name: 'Agents' });
  await expect(agents.getByRole('heading', { name: 'Claude Code' })).toBeVisible();
  await expect(agents.getByRole('listitem').first()).toContainText('75%');
  await expect(agents.getByRole('listitem').nth(1)).toContainText('Codex');
  await expect(page.getByRole('region', { name: 'Agent totals' })).toContainText('48.2M · 1.9M');
  await expect(page.getByText('$')).toHaveCount(0);
});

test('a week with no agent runs says so and points to connecting one', async ({ page }) => {
  await serve(page, [], []);
  await page.goto('/agents');
  await expect(page.getByRole('heading', { name: 'No agent runs this week' })).toBeVisible();
  await expect(page.getByRole('link', { name: 'Connect an agent' })).toHaveAttribute('href', '/settings?section=devices');
});

test('on a phone one agent shows in full, another is picked from the list, and nothing scrolls sideways', async ({ page }) => {
  await serve(page, [{ value: 'claude-code', seconds: 8 * H }, { value: 'gemini-cli', seconds: H }], [{ value: 'claude-code', seconds: 6 * H }]);
  await page.setViewportSize({ width: 360, height: 800 });
  await page.goto('/agents');
  const cards = page.getByRole('list', { name: 'Agents' });
  await expect(cards.getByRole('heading', { name: 'Claude Code' })).toBeVisible();
  await expect(cards.getByRole('heading', { name: 'Gemini CLI' })).toBeHidden();
  await page.getByRole('region', { name: 'Other agents' }).getByRole('button', { name: /Gemini CLI/ }).click();
  await expect(cards.getByRole('heading', { name: 'Gemini CLI' })).toBeVisible();
  await expect(cards.getByRole('heading', { name: 'Claude Code' })).toBeHidden();
  await expect(page.getByRole('group', { name: 'Show agent' }).getByRole('button', { name: 'Gemini CLI' })).toHaveAttribute('aria-pressed', 'true');
  const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
  expect(overflow).toBeLessThanOrEqual(1);
});
