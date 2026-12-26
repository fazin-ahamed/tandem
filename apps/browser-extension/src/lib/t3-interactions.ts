// SPDX-License-Identifier: AGPL-3.0-only
import { Burst, deliberate, type Request, type Surface } from './recovery.js';

type Answer = { binding?: string; reason?: string; recorded?: boolean };
const column = '[data-chat-column]:not([inert])';
const editor = '[data-chat-composer-form] [data-testid="composer-editor"][contenteditable="true"]';

export function trackT3(exchange: (request: Request) => Promise<Answer | null>, desktop = false) {
  let enabled = desktop;
  let status = 'Off';
  let current: { node: Element; burst: Burst; token: Promise<string | null> } | undefined;
  let timer: number | undefined;
  let repeated = false;
  let generation = 0;
  const reset = () => {
    current = undefined;
    generation++;
    window.clearTimeout(timer);
  };
  const stop = () => { reset(); enabled = false; repeated = false; status = 'Off'; };
  const supported = () => document.querySelectorAll(column).length === 1 &&
    document.querySelectorAll(column + ' ' + editor).length === 1;
  const focused = () => enabled && document.visibilityState === 'visible' && document.hasFocus() && supported();
  async function send(request: Request, epoch: number): Promise<string | null> {
    const answer = await exchange(request).catch(() => null);
    if (generation !== epoch || !enabled) return null;
    if (typeof answer?.binding === 'string') {
      if (status !== 'Recorded privately') status = 'Connected · waiting for a complete interaction';
      return answer.binding;
    }
    status = answer?.recorded ? 'Recorded privately' :
      answer?.reason === 'disabled' ? 'Recorder disabled, paused or locked' :
      answer?.reason === 'idle' ? 'No independent desktop input' : 'Unavailable or expired';
    return null;
  }
  const finish = async () => {
    const sample = current;
    current = undefined;
    const epoch = generation;
    if (!sample) return;
    const token = await sample.token;
    if (!token || epoch !== generation || !sample.node.isConnected || !focused()) return;
    const request = sample.burst.finish(token);
    if (request) await send(request, epoch);
  };
  const observe = (event: Event) => {
    if (!enabled || !event.isTrusted || !(event.target instanceof Element)) return;
    const target = event.target;
    if (!focused() || !deliberate(event) || repeated || target.closest('[inert]')) return reset();
    const composer = target.closest(editor);
    const reply = target.closest('[data-message-role="assistant"][data-message-id]');
    const diff = target.closest('[data-diff], [data-diffs-code-view-header]');
    const node = diff ?? reply ?? composer;
    if (composer && (reply || diff)) return reset();
    if (!node || (!diff && !node.closest(column)) ||
        (composer ? event.type !== 'input' || !composer.contains(document.activeElement) : event.type === 'input'))
      return reset();
    const kind: Surface = diff ? 'diff' : reply ? 'reply' : 'compose';
    const now = Math.floor(performance.now());
    const at = Date.now();
    const step = current?.node === node ? current.burst.next(now, at) : 'restart';
    if (step === 'ignore') return;
    if (step === 'restart') {
      reset();
      current = { node, burst: new Burst(kind, now, at), token: send({v:1,type:'recovery',kind,at},generation) };
    }
    window.clearTimeout(timer);
    if (step === 'close') void finish();
    else if (current?.burst.ready()) timer = window.setTimeout(() => void finish(), 1200);
    else timer = window.setTimeout(reset, 5000);
  };
  for (const event of ['input','pointerup','wheel']) window.addEventListener(event, observe, {capture:true, passive:true});
  window.addEventListener('keydown', e => {
    if (!enabled || !e.isTrusted || !(e.target instanceof Element)) return;
    repeated = e.repeat;
    if (repeated || !current?.node.contains(e.target) || current.burst.kind !== 'compose') reset();
  }, true);
  window.addEventListener('keyup', () => { repeated = false; }, true);
  for (const event of ['blur','popstate','hashchange']) window.addEventListener(event, reset);
  window.addEventListener('pagehide', stop);
  document.addEventListener('visibilitychange', reset);
  document.addEventListener('focusout', reset);
  document.addEventListener('submit', reset, true);
  window.navigation?.addEventListener('navigate', reset);
  new MutationObserver(() => { if (current) reset(); }).observe(document, {
    subtree: true, attributes: true, attributeFilter: ['data-message-id', 'data-chat-column-maximized-away','inert'],
  });
  return (message: string) => {
    if (message === 't3-stop') stop();
    else if (message === 't3-start' && supported()) { enabled = true; status = 'Enabled · no observations yet'; }
    else if (message !== 't3-status') return;
    return { enabled, status, supported: supported() };
  };
}
