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

test('a shared network limit delays the read and the page recovers without a reload', async ({ page }) => {
  await serve(page, [{ value: 'codex', seconds: H }], []);
  const reads: number[] = [];
  await page.route('**/api/v1/breakdown?*', (route) => {
    // The independent monthly query for plan costs can run alongside this week's read.
    const params = new URL(route.request().url()).searchParams;
    if (Date.parse(params.get('to')!) - Date.parse(params.get('from')!) > 27 * 86400000) return route.fallback();
    reads.push(Date.now());
    if (reads.length > 1) return route.fallback();
    return route.fulfill({ status: 429, headers: { 'Retry-After': '1' }, json: { code: 'rate_limited' } });
  });
  await page.goto('/agents');
  await expect(page.getByRole('list', { name: 'Agents' }).getByRole('heading', { name: 'Codex' })).toBeVisible();
  expect(reads).toHaveLength(2);
  expect(reads[1] - reads[0]).toBeGreaterThanOrEqual(1000);
});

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

test('coding time ends today and shows uncounted agent time on earlier days', async ({ page }) => {
  await page.clock.setFixedTime(new Date('2026-12-21T12:00:00Z')); // Monday
  await serve(page, [], []);
  await page.route('**/api/v1/overview?*', route => {
    const edges = new URL(route.request().url()).searchParams.get('edges')!.split(',').map(Number);
    return route.fulfill({ json: {
      last_activity_at: new Date().toISOString(),
      activity: edges.slice(1).map(() => ({ agent_wall_ms: H * 1000, overlap_ms: 0, human_supported_ms: 0, combined_activity_ms: H * 1000 })),
      days: edges.slice(0, -1).map((_, day) => ({
        day, project_id: 'p1', seconds: day === 13 ? H : H / 2, with_agent_seconds: 0,
        direct_seconds: day === 13 ? H : H / 2, inferred_seconds: 0, agent_alone_seconds: H,
      })),
    } });
  });
  await page.goto('/dashboard');
  const days = page.getByRole('group', { name: 'Pick a day' }).getByRole('button');
  await expect(days).toHaveCount(14);
  await expect(days.first()).toContainText('Dec 8');
  await expect(days.last()).toContainText('Today');
  await expect(page.locator('.stat').first()).toContainText('1h 0m');
  await expect(page.locator('.stat-change')).toContainText('+100%');
  await expect(page.locator('.fortnight canvas')).toBeVisible();
  await days.first().hover();
  await expect(page.locator('.fn-tip')).toContainText('1h 0m agent outside counted work');
  await days.first().click();
  await expect(page).toHaveURL(/day=2026-12-08$/);
  await expect(days.nth(8)).toHaveAttribute('aria-pressed', 'true');
});

test('missing account activity stays unavailable and the private estimate loads on demand', async ({ page }) => {
  await serve(page, [], []);
  const requested: string[] = [];
  await page.route('**/api/v1/overview?*', route => {
    const include = new URL(route.request().url()).searchParams.get('include_delegated')!;
    requested.push(include);
    const days = ['p1','p2'].map(project_id => ({
      project_id, day: 13, seconds: 60, direct_seconds: 60, inferred_seconds: 0, with_agent_seconds: 0,
      agent_alone_seconds: 60, delegated_ms: include === 'true' ? 30000 : 0,
    }));
    return route.fulfill({ json: { policy_id: 'strict-v5', days, sources: [], revision: '1', last_activity_at: new Date().toISOString() } });
  });
  await page.goto('/dashboard');
  await expect(page.locator('.hero-kinds .is-quiet dd')).toHaveText('Unavailable');
  expect(new Set(requested)).toEqual(new Set(['false']));
  await page.getByRole('button', { name: 'Show private delegated estimate' }).click();
  await expect(page.getByText(/with delegated work/)).toBeVisible();
  expect(requested).toContain('true');
});

test('parallel agents share one clock for a whole range across API batches', async ({ page }) => {
  await page.clock.setFixedTime(new Date('2026-12-21T12:00:00Z'));
  await serve(page, [], []);
  await page.route('**/api/v1/overview?*', route => {
    const edges = new URL(route.request().url()).searchParams.get('edges')!.split(',');
    const activity = edges.slice(1).map(() => ({
      human_supported_ms: 60000, agent_wall_ms: 180000, overlap_ms: 60000, combined_activity_ms: 180000,
      credit_by_reason_ms: { HUMAN_PROMPT_COMPOSE: 40000, HUMAN_EDIT: 20000 },
    }));
    const days = activity.flatMap((_, day) => ['p1', 'p2'].map((project_id, i) => ({
      day, project_id, seconds: i * 60, direct_seconds: i * 60, inferred_seconds: 0, with_agent_seconds: i * 60,
      agent_alone_seconds: 180 - i * 60,
    })));
    return route.fulfill({ json: { days, activity, sources: [], revision: '1', last_activity_at: new Date().toISOString() } });
  });
  await page.goto('/dashboard?range=90');
  await expect(page.locator('.hero-big')).toHaveText('1h 30m');
  await expect(page.locator('.hero-kinds .is-quiet dd')).toHaveText('3h 0m');
  await page.getByText('What counted').click();
  await expect(page.locator('.credit-breakdown dl div').first()).toContainText('Writing prompts1h 0m');
  await expect(page.locator('.credit-breakdown dl div').last()).toContainText('Editing30m');
  const clock = page.getByText('4h 30m of activity across all projects');
  await clock.click();
  await expect(page.locator('.hero-note[open]:not(.credit-breakdown)')).toContainText('1h 30m overlapped your work');
});

test('phone overview keeps the week picker beside the title and shows seven selectable days', async ({ page }) => {
  await serve(page, [{ value: 'claude-code', seconds: 8 * H }, { value: 'codex', seconds: 6 * H }], [{ value: 'claude-code', seconds: 6 * H }]);
  await page.route('**/api/v1/overview?*', (route) => route.fulfill({ json: {
    last_activity_at: new Date().toISOString(),
    days: Array.from({ length: 14 }, (_, day) => ({
      day, project_id: 'p1', seconds: (day % 5 + 2) * H, with_agent_seconds: (day % 5 + 1) * H / 2,
      direct_seconds: (day % 5 + 2) * H, inferred_seconds: 0, agent_alone_seconds: 0,
    })),
  } }));
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto('/dashboard');
  const picker = page.getByRole('button', { name: /^Choose time range/ });
  const chart = page.getByRole('group', { name: 'Pick a day' });
  await expect(chart.getByRole('button')).toHaveCount(7);
  await expect(page.locator('.fortnight .rule')).toContainText('7 days');
  await picker.click();
  await page.getByRole('dialog').getByRole('button', { name: 'Last week', exact: true }).click();
  await expect(page).toHaveURL(/week=/);
  await chart.getByRole('button').first().click();
  await expect(page).toHaveURL(/day=/);
  for (const width of [320, 360, 430]) {
    await page.setViewportSize({ width, height: 800 });
    const title = await page.getByRole('heading', { name: 'Overview' }).boundingBox();
    const control = await picker.boundingBox();
    expect(Math.abs(title!.y - control!.y)).toBeLessThan(12);
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(width);
  }
  await page.setViewportSize({ width: 1280, height: 900 });
  await expect(chart.getByRole('button')).toHaveCount(14);
  await expect(page.getByRole('button', { name: 'Previous week' })).toBeVisible();
});

test('overview opens reported limits and links to tool details without inflating short-session costs', async ({page}) => {
  await serve(page, [{value:'codex',seconds:1800},{value:'oh-my-pi',seconds:900}], [{value:'codex',seconds:89}]);
  await page.addInitScript(() => localStorage.setItem('tandem.plans',JSON.stringify({codex:{tier:'Pro',price:100}})));
  await page.route('**/api/v1/overview?*', route => route.fulfill({json:{last_activity_at:new Date().toISOString(),days:[],sources:[]}}));
  await page.route('**/api/v1/me/tool-limits', route => route.fulfill({json:[{tool:'codex',tier:'prolite',windows:[{minutes:10080,used_percent:12,resets_at:Math.floor(Date.now()/1000)+3600}]}]}));
  await page.goto('/dashboard');
  const tool = page.getByRole('button',{name:'Codex',exact:true});
  await expect(tool).toContainText('Pro Lite');
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await tool.click();
  await expect(tool).toHaveAttribute('aria-expanded', 'true');
  await expect(page.getByText('88% left')).toBeVisible();
  await page.getByRole('link',{name:/More details/}).click();
  await expect(page).toHaveURL(/agents\?tool=codex/);
  await expect(page.getByText('After 1h')).toBeVisible();
  await expect(page.getByText('Add plan')).toHaveCount(0);
});

test('90 days split at the API boundary, then a custom day opens on mobile', async ({page}) => {
  await serve(page, [], []);
  const sizes:number[] = [];
  await page.route('**/api/v1/overview?*', route => {
    const size = new URL(route.request().url()).searchParams.get('edges')!.split(',').length - 1;
    sizes.push(size);
    return route.fulfill({json:{last_activity_at:new Date().toISOString(),sources:[],days:[]}});
  });
  await page.setViewportSize({width:360,height:800});
  await page.goto('/dashboard');
  const picker = page.getByRole('button',{name:/^Choose time range/});
  const panel = page.getByRole('dialog');
  await picker.click();
  await panel.getByRole('button',{name:'Last 90 days'}).click();
  await expect(page.locator('.fortnight .rule')).toContainText('90 days');
  await expect.poll(()=>sizes).toEqual(expect.arrayContaining([62,28]));
  await page.getByRole('button',{name:'Earlier days'}).click();
  await expect(page.getByRole('button',{name:'Newer days'})).toBeEnabled();
  await picker.click();
  // Type one day into both ends of the range.
  for (const end of ['From','Through']) {
    await panel.getByRole('group',{name:end}).getByRole('spinbutton',{name:/month/i}).click();
    await page.keyboard.type('10012025');
  }
  await panel.getByRole('button',{name:'Apply'}).click();
  await expect(page).toHaveURL(/from=2025-10-01&to=2025-10-01/);
  await expect(page.getByRole('group',{name:'Pick a day'}).getByRole('button')).toHaveCount(1);
  expect(await page.evaluate(()=>document.documentElement.scrollWidth)).toBe(360);
});

test('other tools show activity only, even with a previously saved price', async ({ page }) => {
  await serve(page, ['cursor', 'gemini-cli', 'omp', 'copilot'].map(value => ({ value, seconds: H })), []);
  await page.addInitScript(() => localStorage.setItem('tandem.plans', JSON.stringify({ cursor: { tier: 'Pro', price: 80 } })));
  await page.goto('/agents');
  await expect(page.getByRole('heading', { name: 'Cursor' })).toBeVisible();
  await expect(page.locator('.plan-edit, .quota')).toHaveCount(0);
  await expect(page.getByText(/monthly fee|\$80|monthly prices/i)).toHaveCount(0);
});

test('bars are as long as their share, and hover labels are the site\'s own', async ({ page }) => {
  await serve(page, [{ value: 'codex', seconds: H }], []);
  await page.goto('/agents');
  const groove = (await page.locator('.groove').first().boundingBox())!;
  const fill = (await page.locator('.groove .fill').first().boundingBox())!;
  expect(fill.height).toBe(groove.height);
  expect(fill.width).toBeCloseTo(groove.width, 0);
  expect(await page.locator('[title]').count()).toBe(0);
  await page.evaluate(() => document.querySelector('h1')!.setAttribute('data-tip', 'Over the words'));
  await page.locator('h1').hover();
  await expect(page.locator('.tip')).toHaveText('Over the words');
  await page.keyboard.press('Escape');
  await expect(page.locator('.tip')).toHaveCount(0);
});

test('a project can issue a scoped cloud key and hide it', async ({page}) => {
  await serve(page, [], []);
  await page.route('**/api/v1/projects/p1', route => route.fulfill({json: {
    id:'p1', name:'Cloud test', archived:false, public:false, repo_url:'',
  }}));
  await page.route('**/api/v1/devices/agent-keys', route => {
    expect(route.request().postDataJSON()).toEqual({project_id:'p1',provider:'amp-orb'});
    return route.fulfill({status:201,json:{api_key:'tdm_example',api_url:'https://tandem.test/api/v1/agent-runs',device_id:'example'}});
  });
  await page.goto('/projects/p1?tab=manage');
  const select = page.getByRole('combobox', { name: 'Provider' });
  await select.selectOption('codex-cloud');
  await expect(page.getByText(/Personal Codex Cloud/)).toBeVisible();
  await select.selectOption('amp-orb');
  await expect(page.getByText('tandem cloud amp')).toBeVisible();
  await page.getByRole('button', {name:'Create cloud key'}).click();
  await expect(page.getByText(/TANDEM_AGENT_KEY=tdm_example/)).toBeVisible();
  await expect(select).toBeDisabled();
  await page.getByRole('button', {name:'Hide key'}).click();
  await expect(page.getByText(/tdm_example/)).toHaveCount(0);
});

test('a cloud receipt cannot imply local tracking and its key can be revoked', async ({ page }) => {
  await serve(page, [], []);
  const now = new Date().toISOString();
  const device = { id: 'orb', label: 'Amp on Sample', platform: 'amp-orb', last_seen_at: now };
  const report = { ...device, kind: 'agent_key', last_reported_at: now,
    sources: [{ source_id: 'amp-orb', last_reported_at: now, status: 'unknown' }] };
  let removed = false;
  await page.route('**/api/v1/devices', route => route.fulfill({ json: removed ? [] : [device] }));
  await page.route('**/api/v1/integrations', route => route.fulfill({ json: removed ? [] : [report] }));
  await page.route('**/api/v1/devices/orb', route => {
    expect(route.request().method()).toBe('DELETE');
    removed = true;
    return route.fulfill({ status: 204 });
  });
  await page.goto('/settings?section=devices');
  await expect(page.getByRole('heading', { name: 'Cloud agents only' })).toBeVisible();
  await expect(page.getByText(/Cloud agent key, last sent/)).toBeVisible();
  await page.getByRole('button', { name: 'Remove Amp on Sample' }).click();
  await page.getByRole('dialog').getByRole('button', { name: 'Remove' }).click();
  await expect(page.getByRole('heading', { name: 'Not connected yet' })).toBeVisible();
  expect(removed).toBe(true);
});
