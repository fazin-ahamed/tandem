// SPDX-License-Identifier: AGPL-3.0-only
// Sessions lists the week's sittings by day, filters them by who was working, and picking one shows its split. The old
// Activity address lands here.
import { expect, test, type Page } from '@playwright/test';

const MIN = 60_000;

async function serve(page: Page) {
  const breakdowns: string[] = [];
  await page.route('**/api/v1/**', (route) => {
    const url = new URL(route.request().url());
    const json = (body: unknown) => route.fulfill({ contentType: 'application/json', body: JSON.stringify(body) });
    if (url.pathname === '/api/v1/stream') return route.fulfill({ contentType: 'text/event-stream', body: '' });
    if (url.pathname === '/api/v1/me') return json({ id: '1', handle: 'ada', display_name: 'Ada Lovelace', public: false });
    if (url.pathname === '/api/v1/auth/methods') return json({ invite_code: true, hackclub: false, model_estimated: false, model_synthetic: false });
    if (url.pathname === '/api/v1/projects')
      return json([
        { id: 'p1', name: 'orchard', archived: false, public: false, repo_url: '' },
        { id: 'p2', name: 'pantry', archived: false, public: false, repo_url: '' },
      ]);
    if (url.pathname === '/api/v1/overview')
      return json({ as_of: new Date().toISOString(), days: [], policy_id: 'strict-v1', provisional: false, revision: '1', sources: [] });
    if (url.pathname === '/api/v1/timeline') {
      const [from, to] = (url.searchParams.get('edges') ?? '').split(',').map(Number);
      // Only today has sittings: one on your own, one with the agent, and the agent alone afterwards.
      if (!(Date.now() >= from && Date.now() < to)) return json({ provisional: false, revision: '1', segments: [] });
      const at = (minutes: number) => from + 9 * 60 * MIN + minutes * MIN;
      const seg = (start: number, end: number, kind: string, project: string) => ({ start_ms: at(start), end_ms: at(end), counted_ms: (end - start) * MIN, kind, project_id: project });
      return json({
        provisional: false,
        revision: '1',
        segments: [seg(0, 40, 'you', 'p2'), seg(60, 100, 'you', 'p1'), seg(100, 160, 'with_agent', 'p1'), seg(300, 360, 'agent_alone', 'p1')],
      });
    }
    if (url.pathname === '/api/v1/breakdown') {
      breakdowns.push(url.search);
      return json({
        agent: { total_seconds: 3600, dimensions: [{ name: 'harness', parts: [{ state: 'reported', value: 'claude-code', seconds: 3600 }] }, { name: 'model', parts: [{ state: 'reported', value: 'claude-opus-5-5', seconds: 3600 }] }] },
        counted: [],
        from: '',
        to: '',
        policy_id: 'strict-v1',
        revision: '1',
        produced: { input_tokens: 1_200_000, output_tokens: 48_000, runs_ended: 7, runs_with_tokens: 7, detail_expired: false },
      });
    }
    return route.fulfill({ status: 404, contentType: 'application/json', body: '{"code":"not_found"}' });
  });
  return breakdowns;
}

test('the week lists its sittings, filters them, and a picked one fills the panel', async ({ page }) => {
  await serve(page);
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/sessions');
  const list = page.getByRole('region', { name: 'Sittings' });
  const today = list.getByRole('region', { name: 'Today' });
  await expect(today.getByRole('button')).toHaveCount(3);
  await expect(today).toContainText('2h 20m counted');

  const timeline = page.getByRole('region', { name: 'Timeline' });
  await expect(timeline.getByRole('img')).toHaveCount(2);
  const hours = await timeline.locator('.hours span').evaluateAll(nodes => nodes.map(n => n.getBoundingClientRect()));
  expect(hours.length).toBeGreaterThan(1);
  for (let i = 1; i < hours.length; i++) expect(hours[i].left).toBeGreaterThan(hours[i - 1].right);
  await expect(timeline.locator('.seg--with_agent').first()).toBeVisible();

  // The newest sitting is picked first: the agent alone, not counted.
  const panel = page.getByRole('region', { name: 'orchard' });
  await expect(panel).toContainText('Agent alone, not counted');
  await expect(panel).toContainText('Claude Code');
  await list.getByRole('button', { name: 'Agent alone 1', exact: true }).click();
  await expect(today).toContainText('2h 20m counted that day');
  await list.getByRole('button', { name: 'All 3', exact: true }).click();

  // Pin an agent-only sitting, then hide it with a filter. Don't leave a hidden sitting in the detail panel.
  await today.getByRole('button', { name: /orchard.*Only agent activity observed/ }).click();
  await list.getByRole('button', { name: 'You only 1' }).click();
  await expect(today.getByRole('button')).toHaveCount(1);
  await expect(today.getByRole('button', { name: /pantry/ })).toHaveAttribute('aria-pressed', 'true');
  await expect(panel).toHaveCount(0);
  await expect(page.getByRole('region', { name: 'pantry' })).toContainText('Just you');
  await expect(page.getByRole('region', { name: 'pantry' })).not.toContainText('In this time');
});

test('the old Activity address lands on Sessions with its week', async ({ page }) => {
  await serve(page);
  await page.goto('/activity?week=2026-12-07');
  await expect(page).toHaveURL(/\/sessions\?week=2026-12-07$/);
  await expect(page.getByRole('heading', { name: 'Sessions', level: 1 })).toBeVisible();
});

test('on a phone the picked sitting opens in place, and nothing scrolls sideways', async ({ page }) => {
  await serve(page);
  await page.setViewportSize({ width: 360, height: 800 });
  await page.goto('/sessions');
  await expect(page.getByRole('region', { name: /Day at a glance/ })).toContainText('2h 20m');
  const today = page.getByRole('region', { name: 'Sittings' }).getByRole('region', { name: 'Today' });
  await today.getByRole('button', { name: /pantry/ }).click();
  await expect(today.getByRole('link', { name: 'Open pantry' })).toBeVisible();
  await expect(today.getByRole('link', { name: 'Open orchard' })).toHaveCount(0);
  await expect(page.getByRole('region', { name: 'pantry' })).toBeHidden();
  const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
  expect(overflow).toBeLessThanOrEqual(1);
});

test('resizing Sessions swaps the mounted chart at the phone breakpoint without refetching', async ({ page }) => {
  await serve(page);
  let reads = 0;
  page.on('request', (request) => {
    if (new URL(request.url()).pathname === '/api/v1/timeline') reads++;
  });
  await page.setViewportSize({ width: 767, height: 900 });
  await page.goto('/sessions');
  await expect(page.getByRole('region', { name: 'Today' }).getByRole('button')).toHaveCount(3);

  // CSS locators count hidden DOM too: the desktop lane nodes must not just be display:none.
  const compact = page.locator('.sessions-layout .day-squares');
  const desktop = page.locator('.sessions-layout .timeline');
  await expect(compact).toContainText('2h 20m');
  await expect(desktop).toHaveCount(0);
  const initialReads = reads;
  expect(initialReads).toBeGreaterThan(0);

  await page.setViewportSize({ width: 768, height: 900 });
  await expect(desktop.locator('.seg')).toHaveCount(5); // Two human, two shared lane marks, one alone.
  await expect(compact).toHaveCount(0);
  await page.setViewportSize({ width: 360, height: 800 });
  await expect(compact).toContainText('2h 20m');
  await expect(desktop).toHaveCount(0);
  expect(reads).toBe(initialReads);
});

for (const width of [320,390,768,1280]) {
  test('exact sitting rows and keyboard filters at '+width+'px', async ({page}) => {
    await serve(page);
    await page.route('**/api/v1/timeline?**', route => {
      const [from,to] = new URL(route.request().url()).searchParams.get('edges')!.split(',').map(Number);
      const at = (i:number) => from + (840+i)*MIN;
      function segment(start:number,end:number,kind:string,reason?:string) {
        return {start_ms:at(start),end_ms:at(end),project_id:'p1',kind,reason,counted_ms:(end-start)*MIN,
          credit_kind:reason ? reason==='BOUNDED_READ' ? 'inferred':'direct':undefined};
      }
      // A four-minute unknown period between reports. No invented coverage after the last observation.
      const segments = from<=Date.now() && Date.now()<to ? [
        segment(0,19,'you','HUMAN_EDIT'), segment(19,27,'you','BOUNDED_READ'),
        segment(27,48,'with_agent','HUMAN_TEST'), segment(52,80,'agent_alone'),
      ] : [];
      return route.fulfill({json:{policy_id:'strict-v5',revision:'rev_17',provisional:false,cutoff_ms:at(80),segments}});
    });
    await page.setViewportSize({width,height:900});
    await page.goto('/sessions');
    const receipt = page.getByRole('region',{name:'Session details'});
    await expect(receipt.locator('.totals strong')).toHaveText(['48m','49m']);
    await expect(receipt).toContainText('40m direct · 8m estimated');
    await expect(receipt).toContainText('21m overlapped');
    await expect(receipt).toContainText('28m added no human time');
    await expect(receipt).toContainText('1h 16m covered');
    await expect(receipt.locator('summary')).toHaveCount(5);
    if (process.env.TANDEM_TEST_SHOTS) await receipt.screenshot({path:process.env.TANDEM_TEST_SHOTS+'/receipt-'+width+'.png'});
    for (const [label,n] of [['Counted',3],['Not counted',2],['All',5]] as const) {
      const button = receipt.getByRole('button',{name:label,exact:true});
      await button.focus();
      await page.keyboard.press('Enter');
      await expect(button).toHaveAttribute('aria-pressed','true');
      await expect(receipt.locator('summary')).toHaveCount(n);
      await expect(receipt.locator('.totals strong')).toHaveText(['48m','49m']);
    }
    const missing = receipt.locator('summary').filter({hasText:'No project evidence'});
    await missing.focus();
    await page.keyboard.press('Space');
    await expect(receipt.getByRole('link',{name:'Check capture and sync'})).toBeVisible();
    expect(await receipt.evaluate(e=>e.scrollWidth-e.clientWidth)).toBeLessThanOrEqual(1);
    expect(await page.evaluate(()=>document.documentElement.scrollWidth-innerWidth)).toBeLessThanOrEqual(1);
  });
}

test('project recovery retries the failing dependency', async ({page})=>{
  await serve(page);
  let calls=0;
  await page.route('**/api/v1/projects', route => ++calls===1 ?
    route.fulfill({status:400,json:{code:'unavailable',detail:'Projects are unavailable'}}):route.fallback());
  await page.goto('/dashboard');
  const notice = page.getByRole('alert').filter({hasText:'Projects are unavailable'});
  await notice.getByRole('button',{name:'Try again'}).click();
  await expect(notice).toHaveCount(0);
  expect(calls).toBe(2);
});

test('two tasks starting the same check together keep separate reports', async ({ page }) => {
  await serve(page);
  const at = Date.now() - 5000;
  await page.route('**/api/v1/problem-loops?**', route => route.fulfill({ json: {
    your_seconds: 0,
    loops: [true, false].map(solved => ({
      project_id: 'p1', tool: 'npm test', start_ms: at, end_ms: at + 1000, solved, active: !solved,
      your_ms: 0, agent_alone_ms: 0, attempts: 0, your_attempts: 0,
      runs: ['fail', solved ? 'pass' : 'fail'].map((result, i) => ({
        at_ms: at + 1000 * i, result, by: 'unclear', agent: false, prompts: 0, edits: 0,
      })),
    })),
  } }));
  await page.goto('/sessions');
  const rows = page.getByRole('region', { name: 'Observed check activity' }).locator('.loop');
  await expect(rows).toHaveCount(2);
  await expect(rows.first().locator('.pip-mark')).toHaveText(['✕', '✕']);
  await expect(rows.last().locator('.pip-mark')).toHaveText(['✕', '✓']);
});
