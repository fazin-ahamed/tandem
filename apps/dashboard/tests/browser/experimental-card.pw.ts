// SPDX-License-Identifier: AGPL-3.0-only
// The project page's experimental card, with the API mocked: it appears with a shadow figure, disappears without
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

const FIGURE = (over: Record<string, unknown> = {}) => ({
  policy_id: 'learned-human-v1',
  metric_definition: 'experimental_learned_human_time_estimate',
  revision: 'rev_12',
  status: 'supported',
  as_of: stamp(now),
  total_seconds: 4_500,
  total_milliseconds: 4_500_000,
  human_milliseconds: 4_500_000,
  delegated_milliseconds: 0,
  owned_milliseconds: 5_000_000,
  credited_ppm: 900_000,
  frozen_before_ms: now - 20 * DAY,
  graph_confidence_pm: null,
  release: {
    engine_digest: '1'.repeat(64),
    feature_digest: '2'.repeat(64),
    model_digest: '3'.repeat(64),
    calibration_digest: '4'.repeat(64),
    policy_digest: '5'.repeat(64),
    release_digest: '6'.repeat(64),
    learned_model: false,
    fallback_reason: 'no_release',
  },
  ...over,
});

const EXPERIMENTAL = (learned: unknown) => ({
  label: 'experimental',
  official: false,
  usable_for_programs: false,
  notice: 'The learned figure is an experiment on your own data. It is not Tandem’s official metric, and no program may be paid from it.',
  from,
  to,
  project_id: PROJECT,
  strict: TIME,
  learned,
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

async function serve(page: Page, learned: unknown): Promise<string[]> {
  const asked: string[] = [];
  await page.route('**/api/v1/**', (route) => {
    const url = new URL(route.request().url());
    asked.push(url.pathname + url.search);
    if (url.pathname === '/api/v1/experimental/time') {
      return route.fulfill({ contentType: 'application/json', body: JSON.stringify(EXPERIMENTAL(learned)) });
    }
    const body = ROUTES[url.pathname];
    if (body === undefined) return route.fulfill({ status: 404, contentType: 'application/json', body: '{"code":"not_found"}' });
    return route.fulfill({ contentType: 'application/json', body: JSON.stringify(body) });
  });
  return asked;
}

test('the card shows beside the counted figure, labelled as an experiment', async ({ page }) => {
  const asked = await serve(page, FIGURE());
  await page.goto(`/projects/${PROJECT}`);

  const card = page.getByRole('region', { name: 'Experimental' });
  await expect(card).toBeVisible();
  await expect(card.getByText('1h 15m')).toBeVisible();
  await expect(card.getByText('15m less than the figure above')).toBeVisible();
  await expect(card.getByText('90% of the time it was shown was credited to you.')).toBeVisible();
  await expect(card.getByText('No trained release has been approved yet', { exact: false })).toBeVisible();
  // The label and the refusal travel with the number, so it cannot be read as the official metric.
  await expect(card.getByText('not Tandem’s official metric', { exact: false })).toBeVisible();
  await expect(card.getByText('1h 30m')).toHaveCount(0, 'the counted figure stays out of the experimental card');

  const read = asked.find((path) => path.startsWith('/api/v1/experimental/time'));
  expect(read, 'the card asks for its own window and project').toContain(`project=${PROJECT}`);
});

test('the card is absent when there is no shadow figure', async ({ page }) => {
  await serve(page, null);
  await page.goto(`/projects/${PROJECT}`);
  await expect(page.getByRole('region', { name: 'Counted time' })).toBeVisible();
  await expect(page.getByRole('region', { name: 'Experimental' })).toHaveCount(0);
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
  await page.goto(`/projects/${PROJECT}`);
  await expect(page.getByRole('region', { name: 'Counted time' })).toBeVisible();
  await expect(page.getByRole('region', { name: 'Experimental' })).toHaveCount(0);
  await expect(page.getByRole('alert')).toHaveCount(0);
});

test('the card does not widen the page at 360px', async ({ page }) => {
  await serve(page, FIGURE());
  await page.setViewportSize({ width: 360, height: 800 });
  await page.goto(`/projects/${PROJECT}`);
  await expect(page.getByRole('region', { name: 'Experimental' })).toBeVisible();
  const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
  expect(overflow, 'horizontal overflow with the card open').toBeLessThanOrEqual(1);
});
