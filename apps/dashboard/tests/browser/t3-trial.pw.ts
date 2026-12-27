// SPDX-License-Identifier: AGPL-3.0-only
// Run the actual trial listener with trusted Chromium events and a synthetic local recorder.
import { expect, test, type Locator, type Page } from '@playwright/test';
import { readFileSync } from 'node:fs';
import ts from 'typescript';
import type { Request } from '../../../browser-extension/src/lib/recovery.ts';

const route = '/172fe632-328a-412c-8015-576e3bb02b3e/911e831a-f7f1-4571-8314-b1da0bc6603c';

async function trial(page: Page, holdFirst?: Promise<void>, desktop = true) {
  const sent: Request[] = [];
  await page.exposeFunction('exchange', async (r: Request) => {
    sent.push(r);
    if (sent.length === 1) await holdFirst;
    return r.finish ? {recorded:true} : {binding:'opaque'};
  });
  await page.route('**/fixture/*.js', r=>{
    const name = new URL(r.request().url()).pathname.split('/').pop()!.replace('.js','.ts');
    const source = readFileSync(new URL('../../../browser-extension/src/lib/'+name,import.meta.url),'utf8');
    const body = ts.transpileModule(source,{compilerOptions:{target:ts.ScriptTarget.ES2022,module:ts.ModuleKind.ESNext}}).outputText;
    return r.fulfill({body, contentType:'application/javascript'});
  });
  await page.route('**'+route,r=>r.fulfill({contentType:'text/html',body:
    '<style>article {height:90px;overflow:auto} article div {height:3000px} [contenteditable] {height:40px}</style>' +
    '<section data-chat-column><article id="answer" tabindex="0" data-message-id="a" data-message-role="assistant"><div>First</div></article>' +
    '<article id="other" tabindex="0" data-message-id="b" data-message-role="assistant"><div>Second</div></article>' +
    '<div data-diff id="inline">Inline</div>' +
    '<form data-chat-composer-form><div data-testid="composer-editor" contenteditable="true"></div><button type="submit">Send</button></form></section>' +
    '<input placeholder="Elsewhere"><div data-diff id="outside">Unrelated</div>' +
    '<script type="module">import {trackT3} from "/fixture/t3-interactions.js";const trial=trackT3(window.exchange,' + desktop + ');' +
    (desktop ? '' : 'trial("t3-start");') +
    'window.addEventListener("stop-trial",()=>trial("t3-stop"));' +
    'const f=document.querySelector("form");f.onsubmit=e=>e.preventDefault();f.onkeydown=e=>{if(e.key==="Enter"){e.preventDefault();f.requestSubmit()}};</script>'
  }));
  await page.clock.install({time:new Date('2026-12-27T00:00:00Z')});
  await page.goto(route);
  await page.clock.pauseAt(new Date('2026-12-27T00:01:00Z'));
  return sent;
}

for (const action of ['button','enter','programmatic','shortcut','blur','route','expired','duplicate']) {
  test('private T3 draft after pause · ' + action, async ({page}) => {
    const sent = await trial(page);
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
    if (action==='shortcut') {
      // A desktop shortcut can consume Enter without invoking a form submit.
      await page.evaluate(()=>{ document.querySelector('form')!.onkeydown = e => e.preventDefault(); });
      await composer.press('Enter');
      await page.evaluate(()=>document.querySelector('form')!.requestSubmit());
    } else if (action==='programmatic') await page.evaluate(()=>document.querySelector('form')!.requestSubmit());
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

for (const action of ['composer', 'web composer', 'reply', 'tab', 'draft to reply', 'consumed Enter', 'unrelated mutation', 'inline', 'outside', 'too short']) {
  test('private T3 transition · ' + action, async ({page}) => {
    const sent = await trial(page, undefined, action !== 'web composer');
    const draft = action === 'draft to reply' || action === 'consumed Enter';
    const selector = action === 'inline' || action === 'outside' ? '#' + action : '#answer';
    for (let i=0; i<3; i++) {
      if (i) await page.clock.runFor(action === 'too short' ? 900 : 1050);
      if (draft) await page.getByTestId('composer-editor').press('a');
      else await page.locator(selector).click({force:true});
    }
    await page.clock.runFor(200);
    if (action === 'unrelated mutation')
      await page.locator('#other').evaluate(el => el.setAttribute('data-message-id','fresh'));
    else if (action.endsWith('composer')) await page.getByTestId('composer-editor').click({force:true});
    else if (action === 'tab') await page.keyboard.press('Tab');
    else if (action === 'consumed Enter') {
      await page.evaluate(()=>{ document.querySelector('form')!.onkeydown = e => e.preventDefault(); });
      await page.getByTestId('composer-editor').press('Enter');
    }
    else await page.locator('#other').click({force:true});
    await page.clock.runFor(1500);

    if (action === 'outside' || action === 'too short') {
      expect(sent.filter(r => r.finish)).toHaveLength(0);
      if (action === 'outside') expect(sent.some(r => r.kind === 'diff')).toBe(false);
      return;
    }
    await expect.poll(() => sent.filter(r => r.finish).length).toBe(1);
    const closed = sent.find(r=>r.finish)!;
    expect(closed.kind).toBe(draft ? 'compose' : action === 'inline' ? 'diff' : 'reply');
    expect(closed.target).toEqual(sent[0].target);
    if (action === 'web composer') expect(sent.every(r => !('target' in r))).toBe(true);
    expect(closed.finish).toEqual({token:'opaque', elapsed_ms:2100, active_ms:2100});
    if (action === 'reply') {
      const next = sent.find((r,i)=>i>0 && !r.finish);
      expect(next?.target?.subject).toBeTruthy();
      expect(next?.target?.subject).not.toBe(closed.target?.subject);
    }
  });
}

for (const change of ['none', 'blur', 'stop', 'route', 'remap', 'remove', 'hide', 'ambiguous']) {
  test('private T3 unfinished binding during pane switch · ' + change, async ({page}) => {
    let release!: () => void;
    const sent = await trial(page, new Promise<void>(resolve => { release = resolve; }));
    const row = page.locator('#answer');
    for (let i=0; i<3; i++) {
      if (i) await page.clock.runFor(1050);
      await row.click({force:true});
    }
    await page.locator('#other').click({force:true});
    await expect.poll(() => sent.length).toBe(2);
    if (change === 'blur') await page.getByPlaceholder('Elsewhere').focus();
    if (change === 'stop') await page.evaluate(() => window.dispatchEvent(new Event('stop-trial')));
    if (change === 'route') await page.evaluate(() => history.replaceState(null,'','/new'));
    if (change === 'remap') await row.evaluate(el => el.setAttribute('data-message-id','c'));
    if (change === 'remove') await row.evaluate(el => el.remove());
    if (change === 'hide') await row.evaluate(el => el.setAttribute('inert',''));
    if (change === 'ambiguous') await page.evaluate(() => {
      const second = document.createElement('div');
      second.setAttribute('data-chat-column','');
      document.body.append(second);
    });
    release();
    await page.clock.runFor(1600);
    if (change === 'none') {
      await expect.poll(() => sent.find(r => r.finish)?.finish?.active_ms).toBe(2100);
    } else expect(sent.some(r => r.finish)).toBe(false);
  });
}

// The compositor can update scrollTop before dispatching the DOM event. Wait
// for the actual event before advancing the synthetic clock or switching focus.
async function trackMovement(scroller: Locator) {
  await scroller.evaluate(el => {
    let count = 0;
    el.addEventListener('scrollend', () => el.setAttribute('data-settled', String(++count)));
  });
}

for (const action of ['wheel', 'keyboard', 'edge', 'cancelled', 'script only', 'other scroll']) {
  test('private T3 scroll confirmation · ' + action, async ({page}) => {
    const sent = await trial(page);
    const row = page.locator('#answer');
    await row.focus();
    await row.hover({force:true});
    await trackMovement(row);
    if (action === 'cancelled') await row.evaluate(el => {
      el.addEventListener('wheel', e => {e.preventDefault(); el.scrollTop += 50;}, {passive:false});
    });
    for (let i=0; i<3; i++) {
      if (i) await page.clock.runFor(1050);
      if (action === 'keyboard') await page.keyboard.press('PageDown');
      else if (action === 'script only') await row.evaluate(el => { el.scrollTop += 60; });
      else if (action === 'other scroll') {
        await page.keyboard.press('PageUp');
        await page.locator('#other').evaluate(el => { el.scrollTop += 60; });
      } else await page.mouse.wheel(0,action === 'edge' ? -60 : 60);
      if (!['other scroll','edge'].includes(action))
        await expect(row).toHaveAttribute('data-settled', String(i + 1));
    }
    await page.clock.runFor(1500);
    if (action === 'wheel' || action === 'keyboard') {
      await expect.poll(() => sent.length).toBe(2);
      expect(sent[1].finish).toEqual({token:'opaque', elapsed_ms:2100, active_ms:2100});
      expect(Object.keys(sent[1]).sort()).toEqual(['at','finish','kind','target','type','v']);
    } else expect(sent).toHaveLength(0);
  });
}

for (const ambiguous of [false,true]) {
  test('private T3 keyboard focus on timeline · ' + (ambiguous ? 'multiple visible rows' : 'single reply'), async ({page}) => {
    const sent = await trial(page);
    await page.locator('#answer').evaluate((row, multiple) => {
      const scroll = document.createElement('div');
      scroll.className = 'messages-timeline-scroll';
      scroll.tabIndex = -1;
      scroll.setAttribute('data-workspace-focus-default','');
      scroll.style.cssText = 'height:120px;overflow:auto';
      row.before(scroll);
      if (multiple) {
        const extra = document.createElement('div');
        extra.style.cssText = 'height:30px;position:sticky;top:0';
        extra.setAttribute('data-timeline-row-kind','work');
        scroll.append(extra);
      }
      (row as HTMLElement).style.cssText = 'height:auto;overflow:visible';
      scroll.append(row);
      scroll.focus();
    }, ambiguous);
    const timeline = page.locator('.messages-timeline-scroll');
    await trackMovement(timeline);
    for (let i=0; i<3; i++) {
      if (i) await page.clock.runFor(1050);
      await page.keyboard.press('PageDown');
      await expect(timeline).toHaveAttribute('data-settled', String(i + 1));
    }
    await page.getByTestId('composer-editor').click({force:true});
    await page.clock.runFor(1500);
    if (ambiguous) expect(sent).toHaveLength(0);
    else await expect.poll(() => sent.find(r => r.kind === 'reply' && r.finish)?.finish?.active_ms).toBe(2100);
  });
}
