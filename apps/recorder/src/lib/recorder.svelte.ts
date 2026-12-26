// SPDX-License-Identifier: AGPL-3.0-only
// The state a window draws and the commands that change it. Each window is its own webview, so has its own copy.
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWindow } from '@tauri-apps/api/window';
import type { State } from './widget.ts';

// Outside Tauri (a plain browser, for render checks) the state comes from the page and actions do nothing.
export const tauri = '__TAURI_INTERNALS__' in window;
export const mac = navigator.userAgent.includes('Mac');
export const desktop = tauri ? getCurrentWindow().label === 'desktop' : location.search.includes('desktop');
const page = window as unknown as { __widget?: State; __report?: string };

class Recorder {
  st = $state<State | null>(page.__widget ?? null);
  busy = $state(false);
  failed = $state<string | null>(null);
  message = $state('');
  pairing = $state(false);
  /** Resume was pressed with held work, so the question shows even before the tray asks. */
  choosing = $state(false);
  report = $state(page.__report ?? '');
  checking = $state(false);

  view = $derived.by(() => {
    const st = this.st;
    if (!st) return 'loading';
    if (st.error) return 'down';
    if (st.held && (st.ask || this.choosing)) return 'ask';
    return st.paused ? 'paused' : 'recording';
  });

  call = async (command: string, args: Record<string, unknown> = {}) => {
    if (!tauri) return;
    this.busy = true;
    this.message = '';
    this.pairing = false;
    this.failed = null;
    try {
      const next = await invoke<State | null>(command, args);
      if (next) this.st = next;
      if (command === 'pair') this.pairing = true;
      if (command === 'sync_now') this.message = next?.problem ? 'Check your connection.' : 'Sync complete.';
    } catch (e) {
      this.failed = String(e);
    } finally {
      this.busy = false;
    }
  };

  pause = (minutes: number | null) => this.call('pause', { minutes });
  resume = async (choice: 'add' | 'drop' | null) => {
    await this.call('resume', { choice });
    if (!this.failed) this.choosing = false;
  };
  resumeNow = () => {
    if (this.st?.held) this.choosing = true;
    else void this.resume(null);
  };
  keep = async () => {
    this.choosing = false;
    await this.call('keep_paused');
  };
  open = (path = '') => this.call('open_dashboard', { path });

  check = async () => {
    if (!tauri || this.checking) return;
    this.checking = true;
    try {
      this.report = await invoke<string>('doctor');
    } catch (e) {
      this.report = String(e);
    } finally {
      this.checking = false;
    }
  };

  /** Follows the tray's reads for as long as the window is open. */
  watch = () => {
    let off: (() => void) | undefined;
    if (tauri) {
      listen<State>('state', (e) => (this.st = e.payload)).then((stop) => (off = stop));
      void this.call('state');
    }
    return () => off?.();
  };
}

export const recorder = new Recorder();
