import { browser } from 'wxt/browser';
import { RESEARCH_SITES, originPattern, type ResearchSite } from '../../lib/sites';
import type { LocalReason } from '../../lib/settle';
import type { RecorderReason } from '../../lib/contract';

type TabKind = { kind: 'preview'; port: number } | { kind: 'research'; label: string } | null;
interface PopupState {
  connected: boolean | null;
  paired: boolean | null;
  recorderPaused: boolean | null;
  paused: boolean;
  missed?: {count:number; at:number};
  retryInSeconds: number;
  outcome: { at: number; recorded: boolean; reason: RecorderReason | LocalReason | null } | null;
  tabKind: TabKind;
}

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

const REASON_TEXT: Record<RecorderReason | LocalReason, string> = {
  no_project: 'Not counted: no Tandem project matches this page yet.',
  idle: 'Not counted: no recent input in this tab.',
  paused: 'Not counted: paused.',
  unsupported: 'Not counted: the recorder does not support this page.',
  not_matched: 'Not counted: not a localhost page or a site you turned on.',
  incognito: 'Never counted in private windows.',
  not_focused: 'Not counted: this tab is not the focused tab.',
  no_interaction: 'Not counted yet: click, type, scroll or tap here to count.',
  recorder_unavailable: 'The recorder did not confirm this interval. Check the connection.',
};

function render(state: PopupState) {
  $('conn').textContent =
    state.connected === true
      ? state.recorderPaused
        ? 'Connected to the recorder (recorder paused)'
        : 'Connected to the Tandem recorder'
      : state.connected === false
        ? state.retryInSeconds > 0
          ? `Not connected. Retrying in ${state.retryInSeconds}s`
          : 'Not connected. Is the Tandem recorder installed and running?'
        : 'Recorder status unknown';
  $('conn').dataset.state = state.connected === true ? 'ok' : 'off';

  $('coverage').textContent = state.missed
    ? `${state.missed.count} intervals unconfirmed this browser session. Last at ${new Date(state.missed.at).toLocaleTimeString()}.` : '';
  const kind = state.tabKind;
  $('tab-state').textContent =
    kind?.kind === 'preview'
      ? `Local preview on port ${kind.port}`
      : kind?.kind === 'research'
        ? `${kind.label} (documentation or AI chat)`
        : 'Not a page Tandem counts';

  const why = $('tab-why');
  if (state.paused) why.textContent = 'Not counted: paused in this browser.';
  else if (state.outcome?.recorded) why.textContent = 'Counting: the recorder accepted the latest slice.';
  else if (state.outcome?.reason) why.textContent = REASON_TEXT[state.outcome.reason];
  else why.textContent = kind ? 'Waiting for focus and input on this tab.' : 'Open a localhost page or a site you turned on.';

  const pause = $<HTMLInputElement>('pause');
  pause.checked = state.paused;
  $('pause-note').textContent = state.paused
    ? 'Paused: nothing is sent from this browser.'
    : 'Nothing is sent while paused.';
}

function siteRow(site: ResearchSite, granted: boolean): HTMLLIElement {
  const item = document.createElement('li');
  item.className = 'site';
  const text = document.createElement('div');
  text.className = 'site-text';
  const name = document.createElement('span');
  name.className = 'site-name';
  name.textContent = site.label;
  const host = document.createElement('span');
  host.className = 'host';
  host.textContent = site.host;
  const note = document.createElement('p');
  note.className = 'rule';
  note.id = `note-${site.host}`;
  note.textContent =
    site.category === 'docs'
      ? 'When on: sends "docs" and time, only while focused after recent input.'
      : 'When on: sends "AI chat" and time, only while focused after recent input.';
  text.append(name, host, note);

  const label = document.createElement('label');
  label.className = 'switch';
  const input = document.createElement('input');
  input.type = 'checkbox';
  input.setAttribute('role', 'switch');
  input.checked = granted;
  input.setAttribute('aria-label', `Count ${site.label} (${site.host})`);
  input.setAttribute('aria-describedby', note.id);
  input.dataset.origin = originPattern(site.host);
  input.addEventListener('change', () => void toggleSite(input, site));
  const track = document.createElement('span');
  track.className = 'track';
  track.setAttribute('aria-hidden', 'true');
  label.append(input, track);

  item.append(text, label);
  return item;
}

async function toggleSite(input: HTMLInputElement, site: ResearchSite) {
  const origins = [originPattern(site.host)];
  const error = $('site-error');
  error.hidden = true;
  try {
    // A user gesture (the change event) is required for permissions.request.
    const changed = input.checked
      ? await browser.permissions.request({ origins })
      : await browser.permissions.remove({ origins });
    if (!changed) input.checked = !input.checked;
  } catch {
    input.checked = !input.checked;
    error.textContent = `Could not change access to ${site.host}. Try again.`;
    error.hidden = false;
  }
}

async function currentTabId(): Promise<number | undefined> {
  const [tab] = await browser.tabs.query({ active: true, currentWindow: true });
  return tab?.id;
}

async function loadState(): Promise<PopupState> {
  const tabId = await currentTabId();
  return (await browser.runtime.sendMessage({ kind: 'popup-state', tabId })) as PopupState;
}

async function trial(action = 't3-status') {
  const id = await currentTabId();
  if (id === undefined) return;
  const result = await browser.tabs.sendMessage(id, action, {frameId:0}).catch(() => null);
  $('trial').hidden = !result?.supported && !result?.enabled;
  if (!result) return;
  $('trial-state').textContent = result.status;
  const button = $<HTMLButtonElement>('trial-switch');
  button.disabled = $<HTMLInputElement>('pause').checked;
  button.textContent = result.enabled ? 'Stop on this tab' : 'Start on this tab';
  button.onclick = () => void trial(result.enabled ? 't3-stop' : 't3-start');
}

async function init() {
  const docs = $('docs-sites');
  const ai = $('ai-sites');
  const grants = await Promise.all(
    RESEARCH_SITES.map((site) => browser.permissions.contains({ origins: [originPattern(site.host)] })),
  );
  RESEARCH_SITES.forEach((site, index) => {
    (site.category === 'docs' ? docs : ai).append(siteRow(site, grants[index] === true));
  });

  $<HTMLInputElement>('pause').addEventListener('change', async (event) => {
    const paused = (event.target as HTMLInputElement).checked;
    await browser.storage.local.set({ settings: { paused } });
    render(await loadState());
    await trial();
  });

  render(await loadState());
  await trial();
}

void init();
