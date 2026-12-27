// SPDX-License-Identifier: AGPL-3.0-only
// Run the actual trial listener with trusted Chromium events and a synthetic local recorder.
import { expect, test } from '@playwright/test';
import { readFileSync } from 'node:fs';
import ts from 'typescript';
import type { Request } from '../../../browser-extension/src/lib/recovery.ts';

const route = '/172fe632-328a-412c-8015-576e3bb02b3e/911e831a-f7f1-4571-8314-b1da0bc6603c';
for (const action of ['button','enter','programmatic','blur','route','expired','duplicate']) {
  test('private T3 draft after pause · ' + action, async ({page}) => {
    const sent: Request[] = [];
    await page.exposeFunction('exchange', (r: Request) => {
      sent.push(r);
      return r.finish ? {recorded:true} : {binding:'opaque'};
    });
    await page.route('**/fixture/*.js', r=>{
      const name = new URL(r.request().url()).pathname.split('/').pop()!.replace('.js','.ts');
      const source = readFileSync(new URL('../../../browser-extension/src/lib/'+name,import.meta.url),'utf8');
      const body = ts.transpileModule(source,{compilerOptions:{target:ts.ScriptTarget.ES2022,module:ts.ModuleKind.ESNext}}).outputText;
      return r.fulfill({body, contentType:'application/javascript'});
    });
    await page.route('**'+route,r=>r.fulfill({contentType:'text/html',body:
      '<section data-chat-column><form data-chat-composer-form><div data-testid="composer-editor" contenteditable="true"></div><button type="submit">Send</button></form></section><input placeholder="Elsewhere">' +
      '<script type="module">import {trackT3} from "/fixture/t3-interactions.js";trackT3(window.exchange,true);' +
      'const f=document.querySelector("form");f.onsubmit=e=>e.preventDefault();f.onkeydown=e=>{if(e.key==="Enter"){e.preventDefault();f.requestSubmit()}};</script>'
    }));
    await page.clock.install({time:new Date('2026-12-27T00:00:00Z')});
    await page.goto(route);
    await page.clock.pauseAt(new Date('2026-12-27T00:01:00Z'));
    const composer = page.getByTestId('composer-editor');
    for (const key of ['w','y','z']) {
      await composer.press(key);
      await page.clock.runFor(1050);
    }
    await page.clock.runFor(2000);
    await expect.poll(()=>sent.length).toBe(2);
    expect(sent[1].finish).toMatchObject({elapsed_ms:2100, active_ms:2100});
    if (action==='blur') await page.getByPlaceholder('Elsewhere').focus();
    if (action==='route') await page.evaluate(()=>history.replaceState(null,'','/new'));
    if (action==='expired') await page.clock.runFor(21000);
    if (action==='programmatic') await page.evaluate(()=>document.querySelector('form')!.requestSubmit());
    else if (action==='enter') await composer.press('Enter');
    else await page.getByRole('button').click();
    if (action==='duplicate') await page.getByRole('button').click();
    await page.clock.runFor(50);
    if (['button','enter','duplicate'].includes(action)) {
      await expect.poll(()=>sent.length).toBe(3);
      expect(sent[2].target).toEqual(sent[0].target);
      expect(sent[2].finish).toMatchObject({link_only:true,elapsed_ms:2100,active_ms:2100,token:'opaque'});
    } else expect(sent).toHaveLength(2);
    expect(JSON.stringify(sent)).not.toContain('wyz');
    for (const row of sent) {
      expect(Object.keys(row).sort()).toEqual(row.finish ? ['at','finish','kind','target','type','v'] : ['at','kind','target','type','v']);
      expect(Object.keys(row.target!).sort()).toEqual(['environment','subject','thread']);
      if (row.finish) expect(Object.keys(row.finish).every(k =>
        ['token','active_ms','elapsed_ms','submitted_ms','link_only'].includes(k))).toBe(true);
    }
  });
}
