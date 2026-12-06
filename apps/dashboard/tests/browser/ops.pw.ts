// SPDX-License-Identifier: AGPL-3.0-only
// The operator page with its answers filled in. There is no API server in this suite, so the three reads the
// page makes are stubbed here from the shapes in openapi.json. What this checks is what an operator sees:
// whether the bars are visible, whether two pointer moves read as two moves, and whether the pause answers.
import { expect, test } from '@playwright/test';
import type { Schemas } from '../../src/lib/api/client.ts';

const at = (minutesAgo: number) => new Date(Date.now() - minutesAgo * 60_000).toISOString();
const day = (daysAgo: number) => new Date(Date.now() - daysAgo * 86_400_000).toISOString();

const operator: Schemas['Me'] = {
  id: '0f6f6f6f-6f6f-4f6f-8f6f-6f6f6f6f6f6f',
  handle: 'operator-one',
  display_name: 'One',
  operator: true,
};

const health: Schemas['Health'] = {
  notice: 'Operator view of this Tandem.',
  at: at(1),
  ingest: {
    accounts_last_day: 41,
    devices_seen_last_day: 58,
    devices_total: 73,
    events_last_day: 12_480,
    events_last_hour: 940,
    last_received_at: at(2),
    sign_ins_last_day: 17,
  },
  reconcile: {
    last_pass_at: at(9),
    ledgers: 38,
    oldest_due_at: at(4),
    open_chunks: 12,
    queue_depth: 5,
    queue_overdue: 2,
    webhook_failed_last_day: 0,
    webhook_pending: 3,
  },
  research: {
    completed_last_day: 22,
    expired_leases: 1,
    paused: 2,
    queued: 6,
    refused_last_day: 4,
    running: 2,
    sandbox_refusals_last_day: 3,
  },
};

const coverage: Schemas['OpsCoverage'] = {
  notice: 'Operator view of this Tandem.',
  at: at(1),
  capabilities: [
    {
      source_kind: 'device_key',
      contracts: 4,
      available: 3,
      degraded: 1,
      absent: 0,
      unknown: 0,
      transport_verified: 2,
      last_observed_at: at(20),
    },
    {
      source_kind: 'wakatime_compat',
      contracts: 2,
      available: 0,
      degraded: 1,
      absent: 1,
      unknown: 0,
      transport_verified: 1,
      last_observed_at: at(300),
    },
  ],
  channels: [
    { channel: 'device_key', events_last_day: 9_800 },
    { channel: 'unattributed', events_last_day: 210 },
  ],
  fields: [
    { field: 'app', contracts_claiming_it: 3 },
    { field: 'project', contracts_claiming_it: 1 },
  ],
};

/// The rows as they stand before the pause is touched. The hold stub edits a copy of this.
const research: Schemas['Research'] = {
  notice: 'Operator view of this Tandem.',
  at: at(1),
  pointer: {
    artifact_digest: `sha256:${'a'.repeat(64)}`,
    estimator_version: '3.1.0',
    policy_digest: `sha256:${'b'.repeat(64)}`,
    previous_artifact_digest: `sha256:${'c'.repeat(64)}`,
    promoted_at: day(3),
    revision: 4,
  },
  lane: {
    covered_accounts: 2,
    fallback_reasons: { no_release: 1 },
    latest_at: at(40),
    metric_definition: 'experimental_learned_human_time_estimate',
    policy_id: 'learned-human-v1',
    revisions: 12,
    statuses: { supported: 9, limited: 3 },
  },
  estimators: [
    {
      aggregable: false,
      metric_definition: 'human_time_estimate_v1',
      policy_digest: `sha256:${'d'.repeat(64)}`,
      policy_id: 'strict',
      valid_from: day(90),
      valid_to: day(20),
    },
    {
      aggregable: true,
      metric_definition: 'human_time_estimate_v2',
      policy_digest: `sha256:${'e'.repeat(64)}`,
      policy_id: 'strict',
      valid_from: day(20),
      valid_to: null,
    },
  ],
  history: [
    {
      action: 'promote',
      reason: 'gate_passed',
      estimator_version: '3.1.0',
      to_artifact_digest: `sha256:${'a'.repeat(64)}`,
      from_artifact_digest: `sha256:${'c'.repeat(64)}`,
      at: day(3),
    },
    {
      action: 'rollback',
      reason: 'slo_regression',
      estimator_version: '3.0.4',
      to_artifact_digest: `sha256:${'c'.repeat(64)}`,
      from_artifact_digest: `sha256:${'f'.repeat(64)}`,
      at: day(9),
    },
  ],
  candidates: [
    {
      id: '11111111-1111-4111-8111-111111111111',
      artifact_digest: `sha256:${'a'.repeat(64)}`,
      declared_class: 'C1',
      derived_class: 'C0',
      state: 'evaluating',
      generated_by: 'rule_search',
      engine_version: '3.1.0',
      updated_at: at(30),
      gate: { state: 'passed', cases: 240, ci_low: 0.02, ci_high: 0.08, finished_at: at(12) },
    },
    {
      id: '22222222-2222-4222-8222-222222222222',
      artifact_digest: `sha256:${'f'.repeat(64)}`,
      declared_class: 'C0',
      derived_class: null,
      state: 'submitted',
      generated_by: 'hand_written',
      engine_version: '3.1.0',
      updated_at: at(5),
      gate: null,
    },
  ],
  counterexamples: [
    {
      id: '33333333-3333-4333-8333-333333333333',
      signature: 'segment:quiet_reading:single_record_group',
      failure_digest: `sha256:${'1'.repeat(64)}`,
      fixture_ref: 'fixture:edge/quiet-reading-7',
      status: 'open',
      minimized: false,
      split: 'holdout',
      opened_at: at(180),
      expires_at: day(-20),
    },
  ],
  quota: {
    bands: { integrity: 4, quality: 11 },
    cases_ceiling: 12_000,
    cases_today: 3_600,
    cpu_ms_ceiling: 7_200_000,
    cpu_ms_today: 1_800_000,
    states: { completed: 22, running: 2 },
  },
  switch: {
    automatic_hold: null,
    consecutive_health_failures: 0,
    observed_queue_delay_ms: 400,
    observed_storage_used_pct: 61,
    operator_hold: false,
    paused: false,
    updated_at: at(1),
  },
};

/// Every read the page makes, answered from the shapes above. `ops` counts the calls, so the member case can
/// show the page never made one.
async function stub(page: import('@playwright/test').Page, signedIn: Schemas['Me']) {
  const ops: string[] = [];
  let live = research;
  const on = (pathname: string) => (url: URL) => url.pathname === pathname;
  await page.route(on('/api/v1/me'), (route) => route.fulfill({ json: signedIn }));
  await page.route(on('/api/v1/ops/research/hold'), async (route) => {
    const { hold } = JSON.parse(route.request().postData() ?? '{}') as { hold: boolean };
    live = { ...live, switch: { ...live.switch, operator_hold: hold, paused: hold } };
    await route.fulfill({ json: live.switch });
  });
  await page.route(on('/api/v1/ops/health'), (route) => {
    ops.push('health');
    return route.fulfill({ json: health });
  });
  await page.route(on('/api/v1/ops/coverage'), (route) => {
    ops.push('coverage');
    return route.fulfill({ json: coverage });
  });
  await page.route(on('/api/v1/ops/research'), (route) => {
    ops.push('research');
    return route.fulfill({ json: live });
  });
  return ops;
}

test('an operator sees the whole page, and it fits a phone', async ({ page }) => {
  const ops = await stub(page, operator);
  await page.goto('/ops');

  await expect(page.getByRole('heading', { name: 'Operations' })).toBeVisible();
  for (const title of [
    'Research pause',
    'Ingestion',
    'Reconciliation',
    'Research queue',
    'Source coverage',
    'Estimator versions',
    "Cost against the day's ceiling",
    'Candidates and their gates',
    'Latest counterexamples',
  ]) {
    await expect(page.getByRole('heading', { name: title })).toBeVisible();
  }
  expect(ops.sort()).toEqual(['coverage', 'health', 'research']);

  // The quota bars are two segments of one row. An invisible bar reads as "nothing spent", which is a lie.
  const bars = page.locator('.split-bar > span');
  await expect(bars.first()).toBeVisible();
  const widths = await page.evaluate(() =>
    [...document.querySelectorAll<HTMLElement>('.split-bar > span')].map((el) => el.getBoundingClientRect().width),
  );
  expect(widths).toHaveLength(4);
  for (const width of widths) expect(width).toBeGreaterThan(4);

  // Two pointer moves have to read as two moves.
  const moves = page.locator('[aria-labelledby="estimators-title"] .rows').last().locator('.badge');
  const shown = await moves.allInnerTexts();
  expect(shown).toHaveLength(2);
  expect(shown[0]).not.toBe(shown[1]);

  // Nothing scrolls sideways, at the widths an operator's phone and a narrow window come in at.
  for (const width of [360, 420, 760]) {
    await page.setViewportSize({ width, height: 800 });
    const [over, wide] = await page.evaluate(() => {
      const d = document.documentElement;
      const cw = d.clientWidth;
      return [
        d.scrollWidth - cw,
        [...document.body.querySelectorAll<HTMLElement>('*')]
          .filter((el) => el.getBoundingClientRect().right > cw + 1)
          .slice(0, 8)
          .map(
            (el) =>
              `${el.tagName.toLowerCase()}.${el.className || '-'}@${Math.round(el.getBoundingClientRect().right)}`,
          ),
      ];
    });
    expect(over, `horizontal overflow at ${width}px: ${JSON.stringify(wide)}`).toBeLessThanOrEqual(1);
  }
});

test('the pause switch stops research and says so', async ({ page }) => {
  await stub(page, operator);
  await page.goto('/ops');

  const pause = page.getByRole('switch');
  await expect(pause).toHaveAttribute('aria-checked', 'false');
  await expect(page.getByText('Research dispatches on its own.')).toHaveCount(2);
  await expect(page.getByText('You paused research.')).toHaveCount(0);

  await pause.click();

  // The answer comes from the server's row, so the wording switches to the operator's own hold, in both
  // places it is said: beside the switch and above the cost bars.
  await expect(pause).toHaveAttribute('aria-checked', 'true');
  await expect(page.getByText('You paused research.')).toHaveCount(2);
  await expect(page.getByText('Research dispatches on its own.')).toHaveCount(0);
  await expect(
    page.getByText('Research is held. The scheduler reads this row at every start'),
  ).toBeVisible();
  await expect(page.locator('.toast')).toHaveText('Research is paused. Everything else keeps running.');
});

test('a member who is not an operator is turned away and nothing is read', async ({ page }) => {
  const ops = await stub(page, { ...operator, handle: 'member-one', operator: false });
  await page.goto('/ops');

  await expect(page.getByRole('heading', { name: 'Not for members' })).toBeVisible();
  await expect(page.getByRole('heading', { name: 'Ingestion' })).toHaveCount(0);
  expect(ops).toEqual([]);
});
