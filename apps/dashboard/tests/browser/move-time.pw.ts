// SPDX-License-Identifier: AGPL-3.0-only
// Moving counted time between projects, with the API mocked: a preview first, an explicit confirmation, the history
// with an undo, and the server's refusal shown in its own words.
import { expect, test, type Page } from '@playwright/test';

const A = '6d4d39f0-b925-4ce6-8ac0-0650f5d1a479';
const B = '0b1f3a2e-4c55-4d7c-9a57-3b6f1d7e8a10';
const stamp = (ms: number) => new Date(Math.floor(ms / 1000) * 1000).toISOString();
const now = Date.now();

type Call = { path: string; body: Record<string, unknown> | null };

async function serve(page: Page, refuse = false): Promise<Call[]> {
  const calls: Call[] = [];
  const moves: Record<string, unknown>[] = [];
  await page.route('**/api/v1/**', (route) => {
    const request = route.request();
    const url = new URL(request.url());
    const body = request.postDataJSON?.() ?? null;
    if (request.method() !== 'GET') calls.push({ path: url.pathname, body });
    const json = (value: unknown, status = 200) => route.fulfill({ status, contentType: 'application/json', body: JSON.stringify(value) });
    if (url.pathname === '/api/v1/me') return json({ id: A, handle: 'ada', display_name: 'Ada' });
    if (url.pathname === '/api/v1/projects') {
      return json([
        { id: A, name: 'Orchard', repo_url: '', public: false, archived: false },
        { id: B, name: 'Pantry', repo_url: '', public: false, archived: false },
      ]);
    }
    if (url.pathname === `/api/v1/projects/${A}`) return json({ id: A, name: 'Orchard', repo_url: '', public: false, archived: false });
    if (url.pathname === '/api/v1/attribution-moves' && request.method() === 'GET') return json({ moves });
    if (url.pathname === '/api/v1/attribution-moves' && request.method() === 'POST') {
      if (refuse && !body?.dry_run) {
        return json({ code: 'pinned', title: 'Conflict', status: 409, detail: 'A program has pinned a figure for one of these projects in that range, so the time can’t move.' }, 409);
      }
      const move = { id: 'm1', ...body, moved_seconds: 2_700, created_at: stamp(now), undone_at: null };
      if (!body?.dry_run) moves.push(move);
      return json(move, body?.dry_run ? 200 : 201);
    }
    if (url.pathname === '/api/v1/attribution-moves/m1/undo') {
      moves[0] = { ...moves[0], undone_at: stamp(now) };
      return json(moves[0]);
    }
    return json({}, 404);
  });
  return calls;
}

async function fill(page: Page) {
  await page.goto(`/projects/${A}?tab=manage`);
  const section = page.getByRole('region', { name: 'Move time to another project' });
  await section.getByLabel('Move it to').selectOption(B);
  await section.getByLabel('From').fill('2026-12-10T09:00');
  await section.getByLabel('Until').fill('2026-12-10T10:00');
  await section.getByLabel('Reason').fill('wrong folder');
  return section;
}

test('time moves only after a preview and a second, explicit step', async ({ page }) => {
  const calls = await serve(page);
  const section = await fill(page);
  await expect(section.getByRole('button', { name: 'Move this time' })).toBeDisabled();

  await section.getByRole('button', { name: 'Check what moves' }).click();
  await expect(section.getByRole('status')).toContainText('45m of counted time in Orchard would move to Pantry. Your total stays the same.');
  expect(calls.map((c) => c.body?.dry_run)).toEqual([true]);

  await section.getByRole('button', { name: 'Move this time' }).click();
  await expect(section.getByRole('listitem')).toContainText('45m from Orchard to Pantry');
  expect(calls.map((c) => c.body?.dry_run)).toEqual([true, false]);
  expect(calls[1].body).toMatchObject({ from_project: A, to_project: B, reason: 'wrong folder' });

  // Changing the range throws the preview away, so the confirmation can never apply to a different range.
  await section.getByLabel('Until').fill('2026-12-10T11:00');
  await expect(section.getByRole('button', { name: 'Move this time' })).toBeDisabled();
});

test('a correction can be undone and stays in the history', async ({ page }) => {
  const calls = await serve(page);
  const section = await fill(page);
  await section.getByRole('button', { name: 'Check what moves' }).click();
  await section.getByRole('button', { name: 'Move this time' }).click();
  await section.getByRole('button', { name: 'Undo' }).click();
  await expect(section.getByText('Moved back', { exact: false })).toBeVisible();
  await expect(section.getByRole('button', { name: 'Undo' })).toHaveCount(0);
  expect(calls.at(-1)?.path).toBe('/api/v1/attribution-moves/m1/undo');
});

test('a pinned figure refuses the move and says why', async ({ page }) => {
  await serve(page, true);
  const section = await fill(page);
  await section.getByRole('button', { name: 'Check what moves' }).click();
  await section.getByRole('button', { name: 'Move this time' }).click();
  await expect(section.getByRole('alert')).toContainText('pinned a figure');
});

test('the form fits a phone', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 800 });
  await serve(page);
  await fill(page);
  const overflow = await page.evaluate(() => document.documentElement.scrollWidth > window.innerWidth);
  expect(overflow).toBe(false);
});
