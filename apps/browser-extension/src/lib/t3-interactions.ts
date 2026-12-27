// SPDX-License-Identifier: AGPL-3.0-only
import { Burst, deliberate, selectedThread, type Request, type Surface } from './recovery.js';

type Answer = { binding?: string; reason?: string; recorded?: boolean };
const column = '[data-chat-column]:not([inert])';
const editor = '[data-chat-composer-form] [data-testid="composer-editor"][contenteditable="true"]';

export function trackT3(exchange: (request: Request) => Promise<Answer | null>, desktop = false) {
  let enabled = desktop;
  let status = 'Off';
  let current: { node: Element; target: Request["target"]; burst: Burst; token: Promise<string | null> } | undefined;
  // A completed burst may be linked once to a later submit. It is
  // never extended, even when the user spends time rereading the draft.
  let pending: {sample: NonNullable<typeof current>; closed: Promise<void>} | undefined;
  let timer: number | undefined;
  let repeated = false;
  let submitUntil = -1;
  let generation = 0;
  const reset = () => {
    current = undefined;
    pending = undefined;
    submitUntil = -1;
    generation++;
    window.clearTimeout(timer);
  };
  let selected: {node:Element; environment:string; thread:string; subject:string} | undefined;
  const barrier = () => { reset(); selected = undefined; };
  const thread = () => desktop ? selectedThread(location.hash.startsWith('#/') ? location.hash.slice(1).split('?')[0]! : location.pathname) : undefined;
  const matches = (target: Request['target']) => {
    const route = thread();
    return !!target && route?.thread === target.thread && route.environment === target.environment;
  };
  const stop = () => { barrier(); enabled = false; repeated = false; status = 'Off'; };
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
  const finish = async (submit?: number) => {
    const sample = current;
    current = undefined;
    const epoch = generation;
    if (!sample) return;
    const token = await sample.token;
    if (!token || epoch !== generation || !sample.node.isConnected || !focused()) return;
    const request = sample.burst.finish(token);
    if (sample.target && !matches(sample.target)) return barrier();
    if (request) {
      if (sample.target) request.target = sample.target;
      if (submit && request.finish && sample.target) request.finish.submitted_ms = submit;
      await send(request, epoch);
    }
  };
  const close = () => {
    const sample = current;
    const closed = finish();
    if (sample?.target && sample.burst.kind === 'compose') pending = { sample, closed };
  };
  const link = async (ticket: NonNullable<typeof pending>, submitted: number) => {
    const epoch = generation;
    const {sample} = ticket;
    const elapsed = performance.now() - sample.burst.start;
    if (elapsed < 0 || Math.abs(submitted - sample.burst.at - elapsed) > 250) return;
    await ticket.closed;
    const token = await sample.token;
    const request = token && sample.burst.finish(token);
    if (!request || !request.finish || !matches(sample.target) || generation !== epoch ||
        !focused() || !sample.node.isConnected || submitted - request.at - request.finish.elapsed_ms > 20_000) return;
    request.target = sample.target;
    request.finish.submitted_ms = submitted;
    request.finish.link_only = true;
    await send(request,epoch);
  };
  // A click moves focus from the editor to its submit button before the
  // submit event. Preserve only that transition, on the very same form.
  const submitControl = (element: EventTarget | null) => {
    const sample = current ?? pending?.sample;
    if (!desktop || sample?.burst.kind !== 'compose' || !(element instanceof Element)) return false;
    const control = element.closest('button,input');
    return (control instanceof HTMLButtonElement || control instanceof HTMLInputElement) &&
      control.type === 'submit' && !!control.form && !control.disabled &&
      control.form === sample.node.closest('[data-chat-composer-form]');
  };
  const observe = (event: Event) => {
    if (!enabled || !(event.target instanceof Element)) return;
    if (!event.isTrusted) {
      if (event.type === 'input') barrier();
      return;
    }
    const target = event.target;
    if (event.type === 'pointerup' && (event as PointerEvent).button === 0 && submitControl(target)) {
      submitUntil = performance.now() + 1000;
      return;
    }
    submitUntil = -1;
    if (!focused() || !deliberate(event) || repeated || target.closest('[inert]')) return barrier();
    const composer = target.closest(editor);
    const reply = target.closest('[data-message-role="assistant"][data-message-id]');
    const diff = target.closest('[data-diff], [data-diffs-code-view-header]');
    const node = diff ?? reply ?? composer;
    if (composer && (reply || diff)) return barrier();
    if (!node || (!diff && !node.closest(column)) ||
        (composer ? event.type !== 'input' || !composer.contains(document.activeElement) : event.type === 'input'))
      return barrier();
    const kind: Surface = diff ? 'diff' : reply ? 'reply' : 'compose';
    const now = Math.floor(performance.now());
    const at = Date.now();
    const route = thread();
    if (selected && (selected.node !== node || !matches(selected))) barrier();
    if (route && !selected) selected = {node, ...route, subject:crypto.randomUUID()};
    const targetScope = selected ? {environment:selected.environment, thread:selected.thread, subject:selected.subject} : undefined;
    const step = current?.node === node ? current.burst.next(now, at) : 'restart';
    if (step === 'ignore') return;
    if (step === 'restart') {
      reset();
      current = { node, target:targetScope, burst: new Burst(kind, now, at), token: send({v:1,type:'recovery',kind,at,...(targetScope ? {target:targetScope} : {})},generation) };
    }
    window.clearTimeout(timer);
    if (step === 'close') close();
    else if (current?.burst.ready()) timer = window.setTimeout(close, 1200);
    else timer = window.setTimeout(reset, 5000);
  };
  for (const event of ['input','pointerup','wheel']) window.addEventListener(event, observe, {capture:true, passive:true});
  window.addEventListener('keydown', e => {
    if (!enabled || !e.isTrusted || !(e.target instanceof Element)) return;
    repeated = e.repeat;
    if (repeated) return barrier();
    submitUntil = -1;
    if (desktop && !e.isComposing && !e.shiftKey && !e.altKey &&
        ((e.key === 'Enter' && e.target.closest(editor)) ||
         ((e.key === 'Enter' || e.key === ' ') && submitControl(e.target)))) {
      submitUntil = performance.now() + 1000;
      return;
    }
    if (!e.target.closest(editor)) {
      if (deliberate(e) && e.target === document.activeElement &&
          !e.target.closest('button, a, input, textarea, [contenteditable=true]')) observe(e);
      else barrier();
    }
  }, true);
  window.addEventListener('keyup', () => { repeated = false; }, true);
  for (const event of ['blur','popstate','hashchange']) window.addEventListener(event, barrier);
  window.addEventListener('pagehide', stop);
  document.addEventListener('visibilitychange', barrier);
  document.addEventListener('focusout', e => {
    if (!(e.target instanceof Element && e.target.closest(editor) && submitControl(e.relatedTarget))) barrier();
  });
  document.addEventListener('submit', e => {
    if (performance.now() > submitUntil) return barrier();
    submitUntil = -1;
    if (desktop && e.isTrusted && current?.burst.kind === 'compose' &&
        e.target === current.node.closest('[data-chat-composer-form]')) {
      void finish(Date.now());
      selected = undefined;
    } else if (desktop && e.isTrusted && pending && e.target === pending.sample.node.closest('[data-chat-composer-form]')) {
      const ticket = pending;
      pending = undefined;
      selected = undefined;
      void link(ticket, Date.now());
    } else barrier();
  }, true);
  window.navigation?.addEventListener('navigate', barrier);
  new MutationObserver(() => { if (current || selected) barrier(); }).observe(document, {
    subtree: true, attributes: true, attributeFilter: ['data-message-id', 'data-chat-column-maximized-away','inert'],
  });
  return (message: string) => {
    if (message === 't3-stop') stop();
    else if (message === 't3-start' && supported()) { enabled = true; status = 'Enabled · no observations yet'; }
    else if (message !== 't3-status') return;
    return { enabled, status, supported: supported() };
  };
}
