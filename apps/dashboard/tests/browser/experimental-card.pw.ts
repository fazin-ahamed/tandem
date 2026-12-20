// SPDX-License-Identifier: AGPL-3.0-only
// The project page's experimental card, with the API mocked: it appears with an estimate, disappears without
// one, keeps the counted figure in its own words, and does not break the page at phone width.
import { expect, test, type Page } from '@playwright/test';

const PROJECT = '6d4d39f0-b925-4ce6-8ac0-0650f5d1a479';
const DAY = 86_400_000;
const stamp = (ms: number) => new Date(Math.floor(ms / 1000) * 1000).toISOString();
const now = Date.now();
const from = stamp(now - 30 * DAY);
const to = stamp(now + DAY);

const TIME = {
  project_id: PROJECT,
  from,
  to,
  total_seconds: 5_400,
  total_milliseconds: 5_400_000,
  metric_definition: 'human_productive_time_estimate',
  policy_id: 'strict-v1',
  policy_digest: 'd'.repeat(64),
  revision: 'rev_12',
  status: 'supported',
  provisional: false,
  as_of: stamp(now),
};

const ESTIMATE = {
  method: 'prior-v1',
  calibrated: false,
  counted_milliseconds: 2_700_000,
  quiet_milliseconds: 600_000,
  delegated_milliseconds: 1_200_000,
  pending_milliseconds: 300_000,
  human_milliseconds: 3_300_000,
  total_milliseconds: 4_500_000,
  covered_from: from,
};

const EXPERIMENTAL = (estimate: unknown) => ({
  label: 'experimental',
  official: false,
  usable_for_programs: false,
  notice: 'Your counted time stays the same.',
  from,
  to,
  project_id: PROJECT,
  strict: TIME,
  learned: null,
  estimate,
});

const ROUTES: Record<string, unknown> = {
  '/api/v1/me': { id: PROJECT, handle: 'ada', display_name: 'Ada' },
  [`/api/v1/projects/${PROJECT}`]: { id: PROJECT, name: 'Orchard', repo_url: '', public: true, archived: false },
  [`/api/v1/projects/${PROJECT}/time`]: TIME,
  [`/api/v1/projects/${PROJECT}/days`]: {
    ...TIME,
    days: [{ date: stamp(now).slice(0, 10), project_id: PROJECT, total_seconds: 5_400, total_milliseconds: 5_400_000, direct_seconds: 5_400, inferred_seconds: 0 }],
  },
  [`/api/v1/projects/${PROJECT}/evidence`]: {
    status: 'supported',
    metric_definition: 'human_productive_time_estimate',
    policy_id: 'strict-v1',
    policy_digest: 'd'.repeat(64),
    provisional: false,
    revision: 'rev_12',
    from,
    to,
    evaluated_at: stamp(now),
    total_milliseconds: 5_400_000,
    credit: [{ code: 'HUMAN_EDIT', explanation: 'Time you spent editing.', seconds: 5_400, milliseconds: 5_400_000 }],
    reasons: [],
    sources: ['vscode'],
    source_availability: 'all',
  },
  [`/api/v1/projects/${PROJECT}/analytics`]: { agent_wall_seconds: 0, alongside_agent_seconds: 0, harnesses: [] },
};

async function serve(page: Page, estimate: unknown): Promise<string[]> {
  const asked: string[] = [];
  await page.route('**/api/v1/**', (route) => {
    const url = new URL(route.request().url());
    asked.push(url.pathname + url.search);
    if (url.pathname === '/api/v1/experimental/time') {
      return route.fulfill({ contentType: 'application/json', body: JSON.stringify(EXPERIMENTAL(estimate)) });
    }
    const body = ROUTES[url.pathname];
    if (body === undefined) return route.fulfill({ status: 404, contentType: 'application/json', body: '{"code":"not_found"}' });
    return route.fulfill({ contentType: 'application/json', body: JSON.stringify(body) });
  });
  return asked;
}

/** The measurement view, with the experiments asked for: they are never read until someone does. */
async function ask(page: Page) {
  await page.goto(`/projects/${PROJECT}?tab=measurement`);
  await page.getByRole('button', { name: 'Preview rules' }).click();
}

test('an experiment shows apart from the counted figure, labelled as one', async ({ page }) => {
  const asked = await serve(page, ESTIMATE);
  await ask(page);

  const card = page.getByRole('region', { name: 'Rule-based estimate', exact: true });
  await expect(card).toBeVisible();
  await expect(card.getByText('1h 15m')).toBeVisible();
  await expect(card.getByText('45m counted', { exact: false })).toBeVisible();
  await expect(card.getByText('5m waiting for review', { exact: false })).toBeVisible();
  await expect(card.getByText('Uses fixed weights', { exact: false })).toBeVisible();
  // The label and the refusal travel with the number, so it cannot be read as the official metric.
  await expect(card.getByText('Your counted time stays the same', { exact: false })).toBeVisible();
  await expect(card.getByText('1h 30m')).toHaveCount(0, 'the counted figure stays out of the experimental card');

  const read = asked.find((path) => path.startsWith('/api/v1/experimental/time'));
  expect(read, 'the card asks for its own window and project').toContain(`project=${PROJECT}`);
});

test('the card is absent when there is no estimate', async ({ page }) => {
  await serve(page, null);
  await ask(page);
  await expect(page.getByRole('region', { name: 'Why it counts' })).toBeVisible();
  await expect(page.getByRole('region', { name: 'Rule-based estimate', exact: true })).toHaveCount(0);
});

test('a member the route refuses gets no card and no error', async ({ page }) => {
  await page.route('**/api/v1/**', (route) => {
    const url = new URL(route.request().url());
    if (url.pathname === '/api/v1/experimental/time') {
      // A range straddling an approved definition change is a normal answer here, not a page failure.
      return route.fulfill({ status: 409, contentType: 'application/problem+json', body: '{"code":"metric_boundary","detail":"This range spans two metric definitions."}' });
    }
    const body = ROUTES[url.pathname];
    if (body === undefined) return route.fulfill({ status: 404, contentType: 'application/json', body: '{"code":"not_found"}' });
    return route.fulfill({ contentType: 'application/json', body: JSON.stringify(body) });
  });
  await ask(page);
  await expect(page.getByRole('region', { name: 'Why it counts' })).toBeVisible();
  await expect(page.getByRole('region', { name: 'Rule-based estimate', exact: true })).toHaveCount(0);
  await expect(page.getByRole('alert')).toHaveCount(0);
});

test('the card does not widen the page at 360px', async ({ page }) => {
  await serve(page, ESTIMATE);
  await page.setViewportSize({ width: 360, height: 800 });
  await ask(page);
  await expect(page.getByRole('region', { name: 'Rule-based estimate', exact: true })).toBeVisible();
  const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
  expect(overflow, 'horizontal overflow with the card open').toBeLessThanOrEqual(1);
});

test('opening a project reads no experiment until one is asked for', async ({ page }) => {
  const asked = await serve(page, ESTIMATE);
  await page.goto(`/projects/${PROJECT}`);
  await expect(page.getByRole('region', { name: 'Counted time' })).toBeVisible();
  await page.getByRole('link', { name: 'Measurement' }).click();
  await expect(page.getByRole('button', { name: 'Preview rules' })).toBeVisible();
  expect(asked.filter((path) => path.startsWith('/api/v1/experimental'))).toEqual([]);
});

test('reviewed minutes calibrate only the experimental personal estimate', async ({ page }) => {
  await serve(page, null);
  await page.route('**/api/v1/experimental/time?*', route => route.fulfill({json:{
    ...EXPERIMENTAL(null),
    learned: {release: {learned_model: true}},
    calibrated_time: {original_ms: 2700000, adjusted_ms: 3000000, test_windows: 45, original_error_ms: 60000, calibrated_error_ms: 32000},
  }}));
  await page.route('**/api/v1/me/learning', route => route.fulfill({json:{participating:true}}));
  await page.goto(`/projects/${PROJECT}?tab=measurement`);
  const card = page.getByRole('region', {name:'Shared estimate'});
  await expect(card).toContainText('50m');
  await expect(card).toContainText('45m');
  await expect(card).toContainText('60s to 32s');
  await expect(card).not.toContainText('1h 30m');
});

test('a rules preview never exposes a returned model reading after opt-out', async ({ page }) => {
  await serve(page, ESTIMATE);
  await page.route('**/api/v1/me/learning', route => route.fulfill({json:{participating:false}}));
  await page.route('**/api/v1/experimental/time?*', route => route.fulfill({json:{
    ...EXPERIMENTAL(ESTIMATE),
    learned: {release:{learned_model:true},total_milliseconds:2700000},
    calibrated_time: {adjusted_ms:3000000},
  }}));
  await ask(page);
  await expect(page.getByRole('heading',{name:'Rule-based estimate'})).toBeVisible();
  await expect(page.getByRole('heading',{name:/Shared estimate|Human time estimate/})).toHaveCount(0);
});
