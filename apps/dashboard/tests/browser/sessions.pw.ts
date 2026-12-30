// SPDX-License-Identifier: AGPL-3.0-only
// Sessions is a diary: a stream for each day, filtered by who was working, and pressing a session opens it under its
// day. The old Activity address lands here.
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

test('each day shows its sessions, a filter fades the rest, and a pressed one opens under its day', async ({ page }) => {
  await serve(page);
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/sessions');
  const today = page.getByRole('region', { name: 'Today' });
  await expect(today.getByRole('button')).toHaveCount(3);
  await expect(today).toContainText('2h 20m counted');
  const hours = await page.locator('.ruler .hours span').evaluateAll((nodes) => nodes.map((n) => n.getBoundingClientRect()));
  expect(hours.length).toBeGreaterThan(1);
  for (let i = 1; i < hours.length; i++) expect(hours[i].left).toBeGreaterThan(hours[i - 1].right);

  // Nothing is open until it's pressed.
  await expect(page.getByRole('region', { name: /^orchard,/ })).toHaveCount(0);
  await today.getByRole('button', { name: /orchard.*Only agent activity observed/ }).click();
  const opened = today.getByRole('region', { name: /^orchard,/ });
  await expect(opened).toContainText('agent alone, not counted');
  await expect(opened).toContainText('Claude Code');

  // A filter never leaves a hidden session open, or changes what the day counted.
  await page.getByRole('button', { name: 'Just you 1', exact: true }).click();
  await expect(opened).toHaveCount(0);
  await expect(today.getByRole('button')).toHaveCount(1);
  await expect(today).toContainText('2h 20m counted');
  const pantry = today.getByRole('button', { name: /pantry/ });
  await pantry.click();
  await expect(pantry).toHaveAttribute('aria-expanded', 'true');
  const mine = today.getByRole('region', { name: /^pantry,/ });
  await expect(mine).toContainText('40m counted, just you');
  await expect(mine).not.toContainText('Agent figures');
  await mine.getByRole('button', { name: 'Close' }).click();
  await expect(mine).toHaveCount(0);

  // The stream opens the same sessions as the names under it.
  await page.getByRole('button', { name: 'All 3', exact: true }).click();
  await today.locator('.reach').nth(1).click();
  await expect(opened).toContainText('In tandem');
});

test('the old Activity address lands on Sessions with its week', async ({ page }) => {
  await serve(page);
  await page.goto('/activity?week=2026-12-07');
  await expect(page).toHaveURL(/\/sessions\?week=2026-12-07$/);
  await expect(page.getByRole('heading', { name: 'Sessions', level: 1 })).toBeVisible();
});

test('on a phone a session opens under its day, nothing scrolls sideways, and resizing reads nothing again', async ({ page }) => {
  await serve(page);
  let reads = 0;
  page.on('request', (request) => {
    if (new URL(request.url()).pathname === '/api/v1/timeline') reads++;
  });
  await page.setViewportSize({ width: 360, height: 800 });
  await page.goto('/sessions');
  const today = page.getByRole('region', { name: 'Today' });
  await expect(today).toContainText('2h 20m');
  await today.getByRole('button', { name: /pantry/ }).click();
  await expect(today.getByRole('region', { name: /^pantry,/ })).toBeVisible();
  await expect(page.getByRole('region', { name: /^orchard,/ })).toHaveCount(0);
  expect(await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth)).toBeLessThanOrEqual(1);
  const before = reads;
  expect(before).toBeGreaterThan(0);
  await page.setViewportSize({ width: 1280, height: 900 });
  await expect(today.getByRole('region', { name: /^pantry,/ })).toBeVisible();
  expect(reads).toBe(before);
});

for (const width of [320,390,768,1280]) {
  test('exact interval rows at '+width+'px', async ({page}) => {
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
    await page.getByRole('region',{name:'Today'}).getByRole('button').click();
    const receipt = page.getByRole('region',{name:/^orchard,/});
    await expect(receipt.locator('.sum')).toHaveText('48m counted');
    await receipt.getByText('How this was counted').click();
    await expect(receipt).toContainText('40m seen directly, 8m estimated.');
    await expect(receipt).toContainText('The agent ran 49m: 21m alongside you and 28m alone, which isn’t counted.');
    await expect(receipt.locator('.intervals li')).toHaveCount(5);
    await expect(receipt.locator('.intervals li').nth(3)).toContainText('Nothing recorded');
    await expect(receipt.getByRole('link',{name:'Check your computers'})).toBeVisible();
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
