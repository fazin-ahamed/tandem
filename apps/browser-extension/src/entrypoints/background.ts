import { browser } from 'wxt/browser';
import { defineBackground } from 'wxt/utils/define-background';
import { backoffDelayMs } from '../lib/backoff';
import { STATUS_REQUEST, parseActivityReply, parseStatusReply, type ActivityRequest, type RecorderReason } from '../lib/contract';
import { exchange } from '../lib/native';
import { parseBeat, type Beat } from '../lib/probe';
import { matchPage, RESEARCH_SITES, type PageMatch } from '../lib/sites';
import { syncSiteScripts } from '../lib/sites-sync';
import { endFocus, isCountableWindow, observeFocus, resetForPage, sendBlock, settleSlice, type LocalReason, type TabRecord } from '../lib/settle';
import { interactionAge } from '../lib/slices';
import {
  EMPTY_HOST,
  isPaused,
  loadHost,
  loadOutcomes,
  loadRecords,
  saveHost,
  saveOutcomes,
  saveRecords,
  type HostState,
  type Outcome,
} from '../lib/store';

const STATUS_CACHE_MS = 5_000;

export default defineBackground(() => {
  // Every event runs through one queue. Storage reads and writes never interleave, so a slice is written
  // before it is sent and cannot be counted twice, even when several tabs report at once.
  let queue: Promise<unknown> = Promise.resolve();
  const serial = <T>(task: () => Promise<T>): Promise<T> => {
    const run = queue.then(task, task);
    queue = run.catch(() => undefined);
    return run;
  };
  const later = (task: () => Promise<unknown>) => {
    void serial(task).catch((error: unknown) => console.warn('tandem: background task failed', error));
  };

  async function focusedTab(): Promise<{ tabId: number | null }> {
    const windows = await browser.windows.getAll({ populate: false });
    // A private focused window counts as no focus: nothing about its tabs is recorded.
    const focused = windows.find((win) => win.focused && win.incognito !== true);
    if (!focused || focused.id === undefined) return { tabId: null };
    const [tab] = await browser.tabs.query({ windowId: focused.id, active: true });
    return { tabId: tab?.id ?? null };
  }

  async function onFocusChange(): Promise<void> {
    const focus = await focusedTab();
    const records = await loadRecords();
    observeFocus(records, focus.tabId, Date.now());
    await saveRecords(records);
  }

  async function deliver(request: ActivityRequest): Promise<Outcome> {
    const now = Date.now();
    const host = await loadHost();
    if (host.nextAttemptAt > now) return { at: now, recorded: false, reason: 'recorder_unavailable' };
    let reply = parseActivityReply(await exchange(request));
    // Never relabel a stale slice as present activity. A retry has the
    // original end time and must still pass both input checks.
    if (!reply && request.end_ms && Date.now() - request.end_ms < 1500) {
      await new Promise(resolve => setTimeout(resolve, 150));
      if (!await isPaused() && Date.now() - request.end_ms <= 2000)
        reply = parseActivityReply(await exchange(request));
    }
    if (reply?.ok === true) {
      await saveHost({ ...host, failures: 0, nextAttemptAt: 0, connected: true, checkedAt: now });
      return { at: now, recorded: reply.recorded, reason: reply.reason };
    }
    // Surface the uncovered interval even after a later exchange succeeds.
    const failures = host.failures + 1;
    await saveHost({ ...host, failures, nextAttemptAt: now + backoffDelayMs(failures), connected: false, checkedAt: now });
    return { at: now, recorded: false, reason: 'recorder_unavailable' };
  }

  async function handleBeat(beat: Beat, tabId: number, windowId: number, url: string | undefined): Promise<void> {
    const now = Date.now();
    const win = await browser.windows.get(windowId).catch(() => undefined);
    if (!isCountableWindow(win)) {
      // Private or unknown window: nothing is stored or sent. Only the outcome label is kept.
      const outcomes = await loadOutcomes();
      outcomes[String(tabId)] = { at: now, recorded: false, reason: 'incognito' };
      await saveOutcomes(outcomes);
      return;
    }
    const focus = await focusedTab();
    const records = await loadRecords();
    observeFocus(records, focus.tabId, now);
    const key = String(tabId);
    const record: TabRecord = (records[key] ??= { pageId: null, settled: now, focusFrom: null, focusTo: null, focusing: false });
    const match: PageMatch | null = url ? matchPage(url) : null;
    const tabFocused = focus.tabId === tabId;
    const pageFocused = beat.visible && beat.focused;
    if (!tabFocused || !pageFocused) endFocus(record, now);
    resetForPage(record, beat.pageId, now);

    const slice = match ? settleSlice(record, now, beat.lastInteraction, match) : null;
    const block: LocalReason | null = sendBlock({ match, paused: await isPaused() });
    await saveRecords(records);

    let outcome: Outcome | null = null;
    if (slice && !block) outcome = await deliver(slice);
    else if (block) outcome = { at: now, recorded: false, reason: block };
    else if (!tabFocused || !pageFocused) outcome = { at: now, recorded: false, reason: 'not_focused' };
    else if (interactionAge(now, beat.lastInteraction) === null) outcome = { at: now, recorded: false, reason: 'no_interaction' };

    if (slice && outcome?.reason === 'recorder_unavailable') {
      const {missed} = await browser.storage.session.get('missed') as {missed?: {count: number}};
      await browser.storage.session.set({missed: {count: (missed?.count ?? 0) + 1, at: now}});
    }
    if (outcome) {
      const outcomes = await loadOutcomes();
      outcomes[key] = outcome;
      await saveOutcomes(outcomes);
    }
  }

  async function recorderStatus(): Promise<HostState> {
    const host = await loadHost();
    const now = Date.now();
    if (host.nextAttemptAt > now || now - host.checkedAt < STATUS_CACHE_MS) return host;
    const reply = parseStatusReply(await exchange(STATUS_REQUEST));
    if (reply) {
      const next = { ...host, failures: 0, nextAttemptAt: 0, connected: true, paired: reply.paired, recorderPaused: reply.paused, checkedAt: now };
      await saveHost(next);
      return next;
    }
    const failures = host.failures + 1;
    const next = { ...EMPTY_HOST, ...host, failures, nextAttemptAt: now + backoffDelayMs(failures), connected: false, checkedAt: now };
    await saveHost(next);
    return next;
  }

  async function popupState(tabId: number | undefined) {
    const host = await recorderStatus();
    const outcomes = await loadOutcomes();
    const outcome = tabId === undefined ? null : (outcomes[String(tabId)] ?? null);
    const tab = tabId === undefined ? undefined : await browser.tabs.get(tabId).catch(() => undefined);
    const match = tab?.url ? matchPage(tab.url) : null;
    const tabKind: { kind: 'preview'; port: number } | { kind: 'research'; label: string } | null = !match
      ? null
      : match.kind === 'preview'
        ? { kind: 'preview', port: match.port }
        : { kind: 'research', label: RESEARCH_SITES.find((site) => site.host === match.host)?.label ?? match.host };
    return {
      connected: host.connected,
      paired: host.paired,
      recorderPaused: host.recorderPaused,
      paused: await isPaused(),
      missed: (await browser.storage.session.get('missed')).missed,
      retryInSeconds: Math.max(0, Math.ceil((host.nextAttemptAt - Date.now()) / 1000)),
      outcome: outcome as (Outcome & { reason: RecorderReason | LocalReason | null }) | null,
      tabKind,
    };
  }

  browser.runtime.onMessage.addListener((message: unknown, sender) => {
    if (typeof message === 'object' && message !== null && (message as { kind?: unknown }).kind === 'popup-state') {
      const tabId = (message as { tabId?: unknown }).tabId;
      return serial(() => popupState(typeof tabId === 'number' ? tabId : undefined));
    }
    if (typeof message === 'object' && message !== null && (message as {kind?:unknown}).kind === 't3-private') {
      const id = sender.tab?.id;
      if (sender.frameId !== 0 || id === undefined || sender.tab?.incognito ||
          !sender.url || matchPage(sender.url)?.kind !== 'preview') return undefined;
      return serial(async () => {
        if (await isPaused() || (await focusedTab()).tabId !== id) return undefined;
        const request = (message as {request: import('../lib/recovery').Request}).request;
        if (request?.type !== 'recovery') return undefined;
        return exchange(request);
      });
    }
    const beat = parseBeat(message);
    // Only the top frame of a matched page can report. Everything else is ignored.
    if (!beat || sender.frameId !== 0 || sender.tab?.id === undefined || sender.tab.windowId === undefined) return undefined;
    const { id: tabId, windowId } = sender.tab;
    return serial(() => handleBeat(beat, tabId, windowId, sender.url)).then(() => undefined);
  });

  browser.tabs.onActivated.addListener(() => later(onFocusChange));
  browser.windows.onFocusChanged.addListener(() => later(onFocusChange));
  browser.tabs.onRemoved.addListener((tabId) =>
    later(async () => {
      const key = String(tabId);
      const records = await loadRecords();
      delete records[key];
      await saveRecords(records);
      const outcomes = await loadOutcomes();
      delete outcomes[key];
      await saveOutcomes(outcomes);
    }),
  );
  browser.permissions.onAdded.addListener(() => later(syncSiteScripts));
  browser.permissions.onRemoved.addListener(() => later(syncSiteScripts));

  // Service worker start: re-read focus and re-align site registrations with the granted permissions.
  later(onFocusChange);
  later(syncSiteScripts);
});
