// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from '@playwright/test';

test('two approvals in other tabs cannot complete a selected installation with unrelated activity', async ({context,page})=>{
  // It waits for several polls four seconds apart, which on a busy machine comes close to the usual 30 seconds.
  test.setTimeout(60_000);
  const at = new Date().toISOString();
  const devices = ['aaaaaaaa-0000-4000-8000-000000000001','bbbbbbbb-0000-4000-8000-000000000002']
    .map(id => ({id,platform:'linux',label:'Linux computer',created_at:at}));
  let attended = false, approvals = 0;
  await context.route('**/api/v1/**',route=>{
    const path = new URL(route.request().url()).pathname.slice(8);
    const send=(json:unknown) => route.fulfill({json});
    if (path==='me') return send({id:'owner',handle:'ada',display_name:'Ada'});
    if (path==='auth/methods') return send({invite_code:true});
    if (path==='stream') return route.fulfill({contentType:'text/event-stream',body:''});
    if (path==='devices/browser-codes') return send({attempt_id:devices[approvals++].id,code:'fixture-secret',expires_in_seconds:120});
    if (path==='devices') return send(devices);
    if (path==='integrations') return send(devices.map((d,i)=>({...d,kind:'computer',last_reported_at:at,
      last_activity_at:i || attended ? at : undefined, sources:[]})));
    return route.fulfill({status:404,json:{}});
  });
  await context.route('http://127.0.0.1:5557/callback?**',r=>r.fulfill({contentType:'text/plain',body:'Paired'}));
  await page.goto('/setup');
  await expect(page.getByText('Waiting for this computer')).toBeVisible();
  for (let i=0;i<2;i++){
    const pair=await context.newPage();
    await pair.goto('/pair?platform=linux&port=5557&state='+'a'.repeat(20)+'&challenge='+(i?'Y':'X').repeat(43));
    await pair.getByRole('button',{name:'Approve',exact:true}).click();
    await expect(pair.getByText('Paired',{exact:true})).toBeVisible();
    await pair.close();
  }
  await expect(page.getByRole('button',{name:/bbbbbbbb/})).toBeVisible();
  await page.getByRole('button',{name:/aaaaaaaa/}).click();
  await expect(page.getByText('Linux computer is paired')).toBeVisible();
  expect(await page.evaluate(()=>JSON.stringify(sessionStorage))).not.toContain('fixture-secret');
  await page.reload();
  await expect(page.getByText('Linux computer is paired')).toBeVisible();
  await expect(page.locator('[data-state=active]')).toHaveCount(0);
  attended=true;
  await expect(page.getByText('You’re connected.')).toBeVisible({timeout:9000});
  await expect(page.getByText(/saved project activity/)).toBeVisible();
});
