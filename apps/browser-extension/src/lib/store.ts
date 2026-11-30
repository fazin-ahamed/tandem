import { browser } from 'wxt/browser';
import type { LocalReason } from './settle';
import type { TabRecords } from './settle';
import type { RecorderReason } from './contract';

/** Per-tab accounting. Session storage survives service worker suspension, not browser restarts. */
const TABS_KEY = 'tabs';
const HOST_KEY = 'host';
const OUTCOMES_KEY = 'outcomes';
/** Pause is a user choice, so it lives in local storage and survives restarts. */
const SETTINGS_KEY = 'settings';

export interface HostState {
  /** Consecutive failed native exchanges. Reset by any valid reply. */
  failures: number;
  /** Earliest time the next native exchange may start. */
  nextAttemptAt: number;
  /** Last exchange result: null until one has happened. */
  connected: boolean | null;
  paired: boolean | null;
  recorderPaused: boolean | null;
  checkedAt: number;
}

export interface Outcome {
  at: number;
  recorded: boolean;
  reason: RecorderReason | LocalReason | null;
}

export const EMPTY_HOST: HostState = {
  failures: 0,
  nextAttemptAt: 0,
  connected: null,
  paired: null,
  recorderPaused: null,
  checkedAt: 0,
};

export async function loadRecords(): Promise<TabRecords> {
  return ((await browser.storage.session.get(TABS_KEY))[TABS_KEY] as TabRecords | undefined) ?? {};
}

export async function saveRecords(records: TabRecords): Promise<void> {
  await browser.storage.session.set({ [TABS_KEY]: records });
}

export async function loadHost(): Promise<HostState> {
  return ((await browser.storage.session.get(HOST_KEY))[HOST_KEY] as HostState | undefined) ?? EMPTY_HOST;
}

export async function saveHost(host: HostState): Promise<void> {
  await browser.storage.session.set({ [HOST_KEY]: host });
}

export async function loadOutcomes(): Promise<Record<string, Outcome>> {
  return ((await browser.storage.session.get(OUTCOMES_KEY))[OUTCOMES_KEY] as Record<string, Outcome> | undefined) ?? {};
}

export async function saveOutcomes(outcomes: Record<string, Outcome>): Promise<void> {
  await browser.storage.session.set({ [OUTCOMES_KEY]: outcomes });
}

export async function isPaused(): Promise<boolean> {
  const stored = (await browser.storage.local.get(SETTINGS_KEY))[SETTINGS_KEY] as { paused?: unknown } | undefined;
  return stored?.paused === true;
}

export async function setPaused(paused: boolean): Promise<void> {
  await browser.storage.local.set({ [SETTINGS_KEY]: { paused } });
}
