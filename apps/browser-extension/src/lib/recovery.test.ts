import { describe, expect, it } from 'vitest';
import { Burst, deliberate, selectedThread } from './recovery';

describe('T3 private estimates', () => {
  it('does not count a click, streaming scroll, synthetic input, paste, or a burst of inertia', () => {
    const b = new Burst('reply', 0, 100);
    for (let t = 10; t < 290; t += 10) expect(b.next(t, t + 100)).toBe('ignore');
    expect(b.finish('x')).toBeNull();
    for (const e of [{ type: 'scroll', isTrusted: true }, {type: 'input', inputType:'insertText', isTrusted:false},
      {type:'input', inputType:'insertFromPaste', isTrusted:true}, { type: 'mousemove', isTrusted: true }])
      expect(deliberate(e as Event)).toBe(false);
  });
  it('caps intervening silence and emits no content or identifier', () => {
    const b = new Burst('compose', 0, 1000);
    b.next(3500,4500);
    b.next(7800,8800);
    expect(b.finish('x')).toEqual({v:1,type:'recovery',kind:'compose',at:1000,
      finish:{token:'x',elapsed_ms:7800,active_ms:3000}});
  });
  it('splits at inactivity, sleep, and clock jumps', () => {
    for (const [now, wall] of [[5001,5001],[500,4000],[1000,0]] as const)
      expect(new Burst('diff',0,0).next(now,wall)).toBe('restart');
  });
});

it('rejects ambiguous routes and never uses the project title', () => {
  const id='a1234567-0000-4000-8000-000000000000';
  const env="12345678-0000-4000-8000-000000000000";
  expect(selectedThread('/local/'+id)).toBeUndefined();
  expect(selectedThread('/'+env+'/'+id+'?x=1#focus')).toEqual({environment:env,thread:id});
  expect(selectedThread('/'+env+'/thread%3Aworkflow%3Aab123456789abcde')?.thread).toBe('thread:workflow:ab123456789abcde');
  expect(selectedThread('/'+env+'/'+id)).not.toEqual(selectedThread('/'+id+'/'+id));
  for (const bad of ['/draft/'+id, '/new/'+id, '/a/%Z', '/a/thread:abc%2Fdef12345678901234']) {
    expect(selectedThread(bad)).toBeUndefined();
  }
  for (const path of ['/local/'+id+'/other','/new','/'+id,'/env/a name']) expect(selectedThread(path)).toBeUndefined();
});

it('accepts only deliberate navigation outside the composer', () => {
  const ev = {type:'keydown',isTrusted:true,key:'PageDown'};
  expect(deliberate(ev as KeyboardEvent)).toBe(true);
  for (const change of [{repeat:true},{key:'a'},{ctrlKey:true},{isTrusted:false}])
    expect(deliberate({...ev,...change} as unknown as KeyboardEvent)).toBe(false);
});
