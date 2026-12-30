// SPDX-License-Identifier: AGPL-3.0-only
// Sending a project and answering one. There is no API server in this suite, so the shapes come from openapi.json
// and every write is kept, to check what the page really sends.
import { expect, test, type Page } from '@playwright/test';
import type { Schemas } from '../../src/lib/api/client.ts';

const M = 60_000;
const AT = '2026-12-20T10:00:00Z';
const days: Schemas['SentDay'][] = [
  { date: '2026-12-18', you_ms: 90 * M, with_ms: 30 * M, alone_ms: 20 * M },
  { date: '2026-12-19', you_ms: 60 * M, with_ms: 120 * M, alone_ms: 0 },
];
const program: Schemas['Program'] = { slug: 'tidepool', name: 'Tidepool', starts_on: '2026-12-01', open: true, role: 'lead' };
const about = {
  about: 'A radio that plays the tide tables near you.',
  code_url: 'https://github.com/juno/kelp-radio-with-a-rather-long-repository-name-to-wrap',
  demo_url: 'https://kelp-radio.example.com',
  features: ['Works with no signal', 'Rings before low tide'],
};
const item = (id: string, name: string, more: Partial<Schemas['QueueItem']> = {}): Schemas['QueueItem'] => ({
  id, project_name: name, program_slug: 'tidepool', program: 'Tidepool', maker: 'juno', about: about.about, kind: 'first', state: 'waiting', total_ms: 300 * M, with_ms: 150 * M, sent_at: AT, ...more,
});
const waiting: Schemas['Case'] = {
  ...about, id: 'a', project_name: 'Kelp Radio', program: 'Tidepool', maker: 'juno', state: 'waiting', round: 1, version: 3, total_ms: 300 * M, days,
  coverage: 'supported', policy_id: 'strict-v5', revision: '1', whats_new: '', fix_note: '', from_ms: 0, to_ms: 1, sent_at: AT, answers: [], can_undo: false, verified: true,
};
const evidence: Schemas['ReviewEvidence'] = {
  version: 3, other_makers: 1, overlaps_approval: false, recount: { total_ms: 305 * M, as_of: AT, changed_days: ['2026-12-18'] },
  checks: [{ kind: 'activity', state: 'done', checked_at: AT }, { kind: 'code', state: 'done', checked_at: AT }],
  findings: [
    {
      id: 'copied_typing', weight: 'conflict', title: 'The same work was recorded twice', seen: '212 moments on Dec 18 have the same pauses as Dec 11.', usual: 'Two real days don’t share their pauses.',
      ask: 'Your activity on Dec 18 has the same pauses as an earlier day. How was it recorded?', days: ['2026-12-18'], off: true, affected_ms: 120 * M,
    },
    { id: 'code_others', weight: 'ask', title: 'Other people wrote part of it', seen: '9 of 31 commits are by another GitHub account.', usual: 'A team, or the maker’s second GitHub account.', ask: 'Who else made these commits, and which parts are yours?' },
    { id: 'one_push', weight: 'unknown', title: 'It arrived in one push', seen: 'All 31 commits reached GitHub together, so their dates can’t be compared.' },
    { id: 'arrived_live', weight: 'clear', title: 'Recorded as it happened', seen: '98% of the activity reached Tandem within minutes.' },
  ],
  code: {
    code: 'github.com/juno/kelp-radio', created_on: '2026-12-17', commits: 31, more: false, before: 2, by_others: 9, lines: 1840,
    days: [{ date: '2026-12-18', commits: 12, arrived: 0 }, { date: '2026-12-19', commits: 19, arrived: 31 }],
  },
  ships: [{ program: 'Boba Drops', approved_at: '2026-10-02T10:00:00Z', hours: 5, code: 'github.com/juno/an-earlier-project-with-quite-a-long-name', whose: 'maker', same_code: false, same_demo: false, shared: false, ours: false }],
  ships_checked_at: AT,
};
const second: Schemas['Case'] = {
  ...waiting, id: 'b', project_name: 'Moss Timer', maker: 'wren', state: 'second',
  answers: [{ action: 'decline', by: 'bee', mine: false, message: 'The demo is a template.', round: 1, at: AT, detail: { works: [], cuts: [], fixes: [] } }],
};
const sentBack = {
  ...about, version: 2, id: 's', project_id: 'p1', project_name: 'Kelp Radio', program: 'Tidepool', state: 'fixes', total_ms: 300 * M, sent_at: AT, unread: false, days, from_ms: 0, to_ms: 1, whats_new: '',
  answers: [{ action: 'fixes', message: '', at: AT, detail: { works: [true, false], cuts: [], fixes: ['Make the bell louder'] } }], opened: [{ handle: 'ari', at: AT }],
} satisfies Schemas['SentProject'];

type Write = { method: string; path: string; body: unknown };

/** Every read answered, every write kept. `preview` can be swapped for a refusal. */
async function serve(page: Page, preview: { status?: number; body: unknown } = { body: { days, from_ms: 0, to_ms: 1, total_ms: 300 * M } }) {
  const writes: Write[] = [];
  const reads: Record<string, unknown> = {
    '/api/v1/me': { id: '1', handle: 'ari', display_name: 'Ari', operator: true, review: { answered: 0, waiting: 2 } } satisfies Schemas['Me'],
    '/api/v1/auth/methods': { invite_code: true, hackclub: false, model_estimated: false, model_synthetic: false },
    '/api/v1/projects': [{ id: 'p1', name: 'Kelp Radio', archived: false, public: false, repo_url: about.code_url }],
    '/api/v1/programs': [program],
    '/api/v1/programs/tidepool/team': [{ handle: 'ari', role: 'lead' }, { handle: 'bee', role: 'reviewer' }] satisfies Schemas['Teammate'][],
    '/api/v1/review': { held: [], waiting: [item('a', 'Kelp Radio')], proposed: [item('b', 'Moss Timer', { kind: 'second', state: 'second' })], answered: [] } satisfies Schemas['Queue'],
    '/api/v1/review/a': waiting,
    '/api/v1/review/a/evidence': evidence,
    '/api/v1/review/b/evidence': { ...evidence, findings: [], ships: [], recount: null, code: null } satisfies Schemas['ReviewEvidence'],
    '/api/v1/review/b': second,
    '/api/v1/submissions': [sentBack],
    '/api/v1/submissions/s': sentBack,
  };
  await page.route('**/api/v1/**', (route) => {
    const request = route.request();
    const path = new URL(request.url()).pathname;
    if (path === '/api/v1/stream') return route.fulfill({ contentType: 'text/event-stream', body: '' });
    if (request.method() !== 'GET') {
      writes.push({ method: request.method(), path, body: request.postDataJSON() });
      return path === '/api/v1/submissions' ? route.fulfill({ status: 201, json: { id: 's' } }) : route.fulfill({ status: 204 });
    }
    if (path === '/api/v1/programs/tidepool/preview') return route.fulfill({ status: preview.status ?? 200, json: preview.body });
    return path in reads ? route.fulfill({ json: reads[path] }) : route.fulfill({ status: 404, json: { code: 'not_found', detail: 'Not here.' } });
  });
  return writes;
}

test('approving needs every feature tried and a note, and sends the time taken off', async ({ page }) => {
  const writes = await serve(page);
  await page.goto('/review/a');
  await expect(page.getByRole('heading', { name: 'Kelp Radio' })).toBeVisible();
  await expect(page.getByRole('button', { name: '2 things left to try' })).toBeVisible();

  await page.keyboard.press('w');
  await expect(page.getByRole('button', { name: 'Write a note first' })).toBeDisabled();
  await page.getByRole('button', { name: 'Take some time off' }).click();
  await page.getByLabel('Minutes to take off').fill('30');
  await page.getByLabel('Why?').fill('An open tab');
  // Not taken off yet, so the shortcut must not approve the whole time.
  await page.keyboard.press('Control+Enter');
  expect(writes).toEqual([]);
  await page.getByRole('button', { name: 'Take it off' }).click();
  await page.getByLabel('Note to juno').fill('Lovely bell.');
  await expect(page.getByRole('button', { name: 'Approve 4h 30m' })).toBeEnabled();
  await page.keyboard.press('Control+Enter');

  await expect(page.getByText('Approved 4h 30m')).toBeVisible();
  expect(writes).toEqual([{ method: 'POST', path: '/api/v1/review/a/answer', body: { version: 3, action: 'approve', message: 'Lovely bell.', works: [true, true], cuts: [{ minutes: 30, why: 'An open tab' }], fixes: [] } }]);
  await page.getByRole('button', { name: 'Undo' }).click();
  await expect.poll(() => writes.at(-1)?.path).toBe('/api/v1/review/a/undo');
});

test('a feature that does not work becomes the first fix', async ({ page }) => {
  const writes = await serve(page);
  await page.goto('/review/a');
  await page.getByRole('group', { name: 'Rings before low tide' }).getByRole('button', { name: 'Doesn’t' }).click();
  await expect(page.getByLabel('Fix 1')).toHaveValue('“Rings before low tide” doesn’t work');
  await page.getByRole('button', { name: 'Ask for a fix' }).click();
  await expect.poll(() => writes.length).toBe(1);
  expect(writes[0].body).toMatchObject({ action: 'fixes', works: [], fixes: ['“Rings before low tide” doesn’t work'] });
});

test('the second person is never made to agree by a shortcut', async ({ page }) => {
  const writes = await serve(page);
  await page.goto('/review/b');
  const reason = page.getByLabel('Or say why it should get another look');
  await reason.fill('I tried it and it is their own work.');
  await reason.press('Control+Enter');
  await page.getByRole('button', { name: 'Put it back in the queue' }).click();
  await expect.poll(() => writes.length).toBe(1);
  expect(writes[0].body).toMatchObject({ action: 'disagree', message: 'I tried it and it is their own work.' });
});

test('sending shows the time first, and sends what was written', async ({ page }) => {
  const writes = await serve(page);
  await page.goto('/send/new?project=p1');
  await expect(page.getByRole('heading', { name: 'Send Kelp Radio to Tidepool' })).toBeVisible();
  await page.getByLabel('What is it?').fill(about.about);
  await page.getByLabel('Demo').fill(about.demo_url);
  await page.getByLabel('Thing to try 1').fill('Works with no signal');
  await page.getByRole('checkbox').check();
  await page.getByRole('button', { name: 'Send 5h' }).click();
  await expect(page).toHaveURL(/\/send\/s$/);
  expect(writes[0]).toMatchObject({ method: 'POST', path: '/api/v1/submissions', body: { program: 'tidepool', project_id: 'p1', details: { features: ['Works with no signal'], own_work: true } } });
});

test('work that was approved before cannot be sent again', async ({ page }) => {
  const message = 'Tidepool already gave Kelp Radio 5h, and nothing has been counted since.';
  await serve(page, { status: 409, body: { code: 'nothing_new', detail: message } });
  await page.goto('/send/new?project=p1');
  await expect(page.getByRole('alert')).toContainText(message);
  await expect(page.locator('.send-form')).toHaveCount(0);
});

test('nothing is wider than the screen, from a small phone to a tablet', async ({ page }) => {
  await serve(page);
  for (const [path, ready] of [
    ['/review', 'Kelp Radio'], ['/review/a', 'Counted time'], ['/review/b', 'Needs a second person'], ['/review/programs', 'Tidepool'],
    ['/send', 'Kelp Radio'], ['/send/new?project=p1', 'What reviewers see'], ['/send/s', 'Make the bell louder'],
  ]) {
    await page.goto(path);
    await expect(page.getByText(ready).first()).toBeVisible();
    for (const width of [320, 360, 820]) {
      await page.setViewportSize({ width, height: 800 });
      const over = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
      expect(over, `${path} at ${width}px`).toBeLessThanOrEqual(1);
    }
  }
});

test('a filtered desk keeps its place and investigations leave decisions untouched', async ({ page }) => {
  const writes = await serve(page);
  await page.goto('/review');
  await page.getByRole('button', { name: /Awaiting second/ }).click();
  await expect(page.getByText('Moss Timer')).toBeVisible();
  await page.getByRole('button', { name: /Needs review/ }).click();
  await page.getByLabel('Search queue').fill('juNO');
  await page.getByText('Kelp Radio').click();
  await page.getByLabel('Note to juno').fill('I tested the tide alarm.');
  await page.getByRole('button', { name: /^Investigation/ }).click();
  await expect(page.getByText('+5m')).toBeVisible();
  await expect(page.getByText(/1 other maker/)).toBeVisible();
  await page.getByRole('button', { name: 'Time', exact: true }).click();
  await page.getByText('Daily breakdown in UTC').click();
  await expect(page.getByRole('cell', { name: '2026-12-18' })).toBeVisible();
  await expect(page.getByLabel('Note to juno')).toHaveValue('I tested the tide alarm.');
  await page.getByRole('link', { name: 'Review queue' }).click();
  await expect(page.getByLabel('Search queue')).toHaveValue('juNO');
  expect(writes).toEqual([]);
});

test('a hold is deliberate and never sends the draft decision', async ({ page }) => {
  const writes = await serve(page);
  await page.goto('/review/a');
  await page.getByLabel('Note to juno').fill('Unfinished note');
  await page.getByRole('button', { name: 'Put on hold' }).click();
  const message = 'Which features did you build in this shared repository?';
  await page.getByLabel('Question for juno').fill(message);
  await page.keyboard.press('Control+Enter');
  expect(writes).toEqual([]);
  await page.getByRole('button', { name: 'Send question and hold' }).click();
  await expect.poll(() => writes.length).toBe(1);
  expect(writes[0].body).toMatchObject({ action: 'hold', message, version: 3 });
});

test('marking the rest as working never erases a failed feature', async ({ page }) => {
  const writes = await serve(page);
  await page.goto('/review/a');
  const broken = page.getByRole('group', { name: 'Works with no signal' }).getByRole('button', { name: 'Doesn’t' });
  await broken.click();
  await page.keyboard.press('w');
  await expect(broken).toHaveAttribute('aria-pressed', 'true');
  await page.getByRole('button', { name: 'Ask for a fix' }).click();
  await expect.poll(() => writes.length).toBe(1);
  expect(writes[0].body).toMatchObject({ action: 'fixes', works: [false, true] });
});

test('unavailable evidence stays unknown, including on a phone', async ({ page }) => {
  await serve(page);
  await page.route('**/api/v1/review/a/evidence', route => route.fulfill({
    json: { version: 3, other_makers: 0, overlaps_approval: false, recount: null, checks: [{ kind: 'activity', state: 'waiting' }, { kind: 'code', state: 'failed' }], findings: [] } satisfies Schemas['ReviewEvidence'],
  }));
  await page.setViewportSize({ width: 320, height: 700 });
  await page.goto('/review/a');
  await page.getByRole('button', { name: /^Investigation/ }).click();
  await expect(page.getByText(/Comparison unavailable/)).toBeVisible();
  await expect(page.getByText('No change')).toHaveCount(0);
  await expect(page.getByText(/Still checking the activity/)).toBeVisible();
  await expect(page.getByText(/The repository couldn’t be checked/)).toBeVisible();
  await expect(page.getByText('Nothing stands out.')).toHaveCount(0);
  expect(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)).toBeLessThanOrEqual(1);
});

test('a finding can become a question or time off, and nothing is sent by itself', async ({ page }) => {
  const writes = await serve(page);
  await page.goto('/review/a');
  await expect(page.getByRole('button', { name: '2 things left to try' })).toBeVisible();
  await page.keyboard.press('w');
  await page.getByRole('button', { name: 'Something doesn’t add up' }).click();
  await expect(page.getByRole('region', { name: 'Doesn’t add up' })).toContainText('The same work was recorded twice');

  await page.getByRole('region', { name: 'Worth asking' }).getByRole('button', { name: 'Ask juno' }).click();
  await expect(page.getByLabel('Question for juno')).toBeFocused();
  await expect(page.getByLabel('Question for juno')).toHaveValue('Who else made these commits, and which parts are yours?');
  await page.getByRole('button', { name: 'Cancel' }).click();

  await page.getByRole('button', { name: 'Take 2h 0m off' }).click();
  await expect(page.getByText('Taken off', { exact: true })).toBeVisible();
  await expect(page.getByRole('button', { name: 'Take 2h 0m off' })).toHaveCount(0);
  await page.getByLabel('Note to juno').fill('Lovely bell.');
  expect(writes).toEqual([]);
  await page.getByRole('button', { name: 'Approve 3h 0m' }).click();
  await expect.poll(() => writes.length).toBe(1);
  expect(writes[0].body).toMatchObject({ action: 'approve', cuts: [{ minutes: 120, why: 'The same work was recorded twice, Dec 18' }] });
  expect(Object.keys((writes[0].body as { cuts: object[] }).cuts[0])).toEqual(['minutes', 'why']);
});

test('findings and commits fit every width', async ({ page }) => {
  await serve(page);
  await page.goto('/review/a');
  await page.getByRole('button', { name: /Investigation/ }).click();
  await page.getByText('Every day in UTC').click();
  await expect(page.getByRole('row', { name: '2026-12-19 3h 0m 19 31' })).toBeVisible();
  for (const width of [320, 360, 820]) {
    await page.setViewportSize({ width, height: 800 });
    const over = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
    expect(over, `${width}px`).toBeLessThanOrEqual(1);
  }
});
