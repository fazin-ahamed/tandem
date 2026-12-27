// SPDX-License-Identifier: AGPL-3.0-only
import { Burst, deliberate, selectedThread, type Request, type Surface } from './recovery.js';

type Answer = { binding?: string; reason?: string; recorded?: boolean };
const column = '[data-chat-column]:not([inert],[data-chat-column-maximized-away="true"])';
const editor = '[data-chat-composer-form] [data-testid="composer-editor"][contenteditable="true"]';
const timeline = '.messages-timeline-scroll[data-workspace-focus-default]';
const blocked = '[inert],[hidden],[aria-hidden="true"],[data-chat-column-maximized-away="true"]';
type Pane = { node: Element; kind: Surface };

// A floating diff or a second workspace cannot borrow the active chat's route.
function pane(target: EventTarget | null): Pane | undefined {
  if (!(target instanceof Element) || !target.isConnected || target.closest(blocked) || !target.closest(column)) return;
  const composer = target.closest(editor);
  const reply = target.closest('[data-message-role="assistant"][data-message-id]');
  const diff = target.closest('[data-diff], [data-diffs-code-view-header]');
  if (composer && (reply || diff)) return;
  const node = diff ?? reply ?? composer;
  if (node?.closest(column)) return {node, kind: diff ? 'diff' : reply ? 'reply' : 'compose'};
}

// T3 focuses the scroll container for F6. Only a single visible assistant
// row can own a key press there. Discard the layout measurements immediately.
function keyboardPane(target: EventTarget | null): Pane | undefined {
  if (!(target instanceof Element) || !target.matches(timeline)) return pane(target);
  const viewport = target.getBoundingClientRect();
  let only: Element | undefined;
  for (const row of target.querySelectorAll('[data-timeline-row-kind],[data-message-role]')) {
    const rect = row.getBoundingClientRect();
    if (!rect.width || !rect.height || rect.bottom <= viewport.top || rect.top >= viewport.bottom) continue;
    if (only || !row.matches('[data-message-role="assistant"][data-message-id]')) return;
    only = row;
  }
  if (only?.contains(document.elementFromPoint(viewport.left + viewport.width / 2, viewport.top + viewport.height / 2)))
    return pane(only);
}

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
  let tabUntil = -1;
  let generation = 0;
  let pointerDestination: Element | undefined;
  let navigation: (Pane & {now: number; at: number; target: Element}) | undefined;
  let lastWheel = -Infinity;
  const finishing = new Set<NonNullable<typeof current>>();
  const reset = () => {
    current = undefined;
    pending = undefined;
    submitUntil = -1;
    window.clearTimeout(timer);
  };
  let selected: {node:Element; environment:string; thread:string; subject:string} | undefined;
  const barrier = () => {
    generation++;
    reset();
    tabUntil = -1;
    selected = pointerDestination = navigation = undefined;
    finishing.clear();
  };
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
    if (!sample?.burst.ready()) return;
    finishing.add(sample);
    const token = await sample.token;
    finishing.delete(sample);
    if (!token || epoch !== generation || !focused() || pane(sample.node)?.kind !== sample.burst.kind) return;
    const request = sample.burst.finish(token);
    if (sample.target && !matches(sample.target)) return barrier();
    if (request?.finish) {
      const elapsed = performance.now() - sample.burst.start;
      const age = elapsed - request.finish.elapsed_ms;
      if (age < 0 || age > 2000 || Math.abs(Date.now() - request.at - elapsed) > 250) return;
      if (sample.target) request.target = sample.target;
      if (submit && sample.target) request.finish.submitted_ms = submit;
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
        !focused() || pane(sample.node)?.kind !== 'compose' || submitted - request.at - request.finish.elapsed_ms > 20_000) return;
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
  const record = ({node, kind}: Pane, now: number, at: number, transitionOnly = false) => {
    const route = thread();
    if (selected && !matches(selected)) return barrier();
    const previous = selected ?? current;
    if (previous && previous.node !== node) {
      // Detach the measured prefix while its binding is in flight. The new pane
      // never extends it or inherits its subject or late-submit ticket.
      if (previous.node.closest(column) !== node.closest(column)) return barrier();
      void finish();
      reset();
      selected = undefined;
    }
    if (transitionOnly) {
      if (current?.node !== node) reset();
      return;
    }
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
  const observe = (event: Event) => {
    if (!enabled || !(event.target instanceof Element)) return;
    if (!event.isTrusted) {
      if (event.type === 'input') barrier();
      return;
    }
    const target = event.target;
    pointerDestination = undefined;
    if (event.type === 'pointerup' && (event as PointerEvent).button === 0 && submitControl(target)) {
      submitUntil = performance.now() + 1000;
      return;
    }
    submitUntil = -1;
    const surface = event.type === 'keydown' ? keyboardPane(target) : pane(target);
    if (!surface || !focused() || !deliberate(event) || repeated || event.defaultPrevented) return barrier();
    const now = Math.floor(performance.now());
    const at = Date.now();
    if (event.type === 'wheel' || event.type === 'keydown') {
      if (surface.kind === 'compose') return;
      if (event.type === 'wheel') {
        if (!(event as WheelEvent).deltaX && !(event as WheelEvent).deltaY) return;
        const gap = now - lastWheel;
        lastWheel = now;
        if (gap < 300) return; // Wheel momentum is one gesture.
      }
      const ticket = navigation = {...surface, now, at, target};
      window.setTimeout(() => { if (navigation === ticket) navigation = undefined; }, 250);
      return;
    }
    navigation = undefined;
    if (event.type === 'input' && (surface.kind !== 'compose' || !surface.node.contains(document.activeElement))) return barrier();
    record(surface, now, at, surface.kind === 'compose' && event.type === 'pointerup');
  };
  // A trusted wheel or navigation key only qualifies if its own scroll
  // container moves. Use the gesture's time once, never the animation's.
  window.addEventListener('scroll', e => {
    const move = navigation;
    if (!move || !e.isTrusted || !(e.target instanceof Element) ||
        !e.target.contains(move.target) || !e.target.closest(column)) return;
    navigation = undefined;
    if (performance.now() - move.now > 250 || !focused() || keyboardPane(move.target)?.node !== move.node) return barrier();
    record(move, move.now, move.at);
  }, {capture:true, passive:true});
  window.addEventListener('pointerdown', e => {
    if (!enabled || !e.isTrusted) return;
    tabUntil = -1;
    navigation = undefined;
    pointerDestination = e.button === 0 ? pane(e.target)?.node : undefined;
  }, true);
  window.addEventListener('pointercancel', barrier, true);
  for (const event of ['input','pointerup']) window.addEventListener(event, observe, {capture:true, passive:true});
  window.addEventListener('wheel', observe, {passive:true});
  window.addEventListener('keydown', e => {
    if (!enabled || !e.isTrusted || !(e.target instanceof Element)) return;
    pointerDestination = navigation = undefined;
    repeated = e.repeat;
    if (repeated) return barrier();
    submitUntil = tabUntil = -1;
    if (!e.isComposing && !e.altKey && !e.ctrlKey && !e.metaKey && (e.key === 'Tab' || e.key === 'F6')) {
      tabUntil = performance.now() + 250;
      return;
    }
    if (desktop && !e.isComposing && !e.shiftKey && !e.altKey &&
        ((e.key === 'Enter' && e.target.closest(editor)) ||
         ((e.key === 'Enter' || e.key === ' ') && submitControl(e.target)))) {
      submitUntil = performance.now() + 1000;
      return;
    }
    if (!e.target.closest(editor) && !deliberate(e)) barrier();
  }, true);
  // Only after the application had the chance to consume this shortcut.
  window.addEventListener('keydown', e => {
    if (enabled && deliberate(e) && e.target instanceof Element && e.target === document.activeElement &&
        !e.target.closest('button, a, input, textarea, [contenteditable=true]')) observe(e);
  });
  window.addEventListener('keyup', e => {
    if (!e.isTrusted) return;
    repeated = false;
    tabUntil = -1;
    // T3 can handle Enter without ever submitting the form. Never infer a
    // send from that shortcut or leave it armed for a later scripted submit.
    if (e.key === 'Enter') submitUntil = -1;
  }, true);
  for (const event of ['blur','popstate','hashchange']) window.addEventListener(event, barrier);
  window.addEventListener('pagehide', stop);
  document.addEventListener('visibilitychange', barrier);
  document.addEventListener('focusout', e => {
    if (e.target instanceof Element && e.target.closest(editor) && submitControl(e.relatedTarget)) return;
    if (e.isTrusted && performance.now() <= tabUntil && focused() && keyboardPane(e.target)) {
      tabUntil = -1;
      const next = keyboardPane(e.relatedTarget);
      if (next) return record(next, Math.floor(performance.now()), Date.now(), true);
    }
    if (pointerDestination && keyboardPane(e.target) && (!e.relatedTarget ||
        pane(e.relatedTarget)?.node === pointerDestination || (e.relatedTarget instanceof Element &&
          e.relatedTarget.matches(timeline) && e.relatedTarget.contains(pointerDestination)))) return;
    barrier();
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
  new MutationObserver(changes => {
    if (!current && !selected && !navigation && !finishing.size) return;
    const watched = [current, selected, navigation, ...finishing];
    for (const change of changes) {
      if (change.type === 'attributes' && watched.some(s => s && change.target.contains(s.node))) return barrier();
      for (const removed of change.removedNodes)
        if (watched.some(s => s && removed.contains(s.node))) return barrier();
    }
  }).observe(document, {
    subtree: true, attributes: true, childList: true,
    attributeFilter: ['data-message-id','data-message-role','data-diff','data-diff-file-key','data-chat-column-maximized-away','inert','hidden','aria-hidden'],
  });
  return (message: string) => {
    if (message === 't3-stop') stop();
    else if (message === 't3-start' && supported()) { enabled = true; status = 'Enabled · no observations yet'; }
    else if (message !== 't3-status') return;
    return { enabled, status, supported: supported() };
  };
}
