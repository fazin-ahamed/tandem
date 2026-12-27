// SPDX-License-Identifier: AGPL-3.0-only
// What "Add this computer" shows for each system.
import configure from './setup-editor.py?raw';
import feed from '../../static/recorder-update.txt?raw';
import type { Schemas } from './api/client.ts';

/** The release the install steps fetch. GitHub never calls a beta "latest", so it is named here. */
export const RELEASE = feed.split('\n')[1].trim();
if (!/^v3\.\d+\.\d+(?:-beta\.\d+)?$/.test(RELEASE)) throw new Error('Invalid recorder release');
const repo = 'fazin-ahamed/tandem';
export const releasePage = `https://github.com/${repo}/releases/tag/${RELEASE}`;
export const download = (file: string) => `https://github.com/${repo}/releases/download/${RELEASE}/${file}`;

export type System = 'linux' | 'windows' | 'mac';
export const systems: { id: System; label: string }[] = [
  { id: 'linux', label: 'Linux' },
  { id: 'windows', label: 'Windows' },
  { id: 'mac', label: 'macOS' },
];

export function detect(agent: string, touchPoints = 0): System | null {
  if (/android|iphone|ipad|ipod|mobile|cros/i.test(agent) || (/macintosh/i.test(agent) && touchPoints > 1)) return null;
  if (/windows/i.test(agent)) return 'windows';
  if (/mac os|macintosh/i.test(agent)) return 'mac';
  return /linux/i.test(agent) ? 'linux' : null;
}

export const HOSTED = ['https://tandem.fazin.surf', 'https://app.tandem.fazin.surf'];

/** Prompt separately so the one-time key never enters shell history. */
export function editorCommand(system: System, apiUrl: string): string {
  const url = new URL(apiUrl);
  if (!['https:', 'http:'].includes(url.protocol) || url.username || url.password) throw new Error('Invalid editor endpoint');
  const script = configure.trim().replace('__TANDEM_URL__', () => JSON.stringify(url.href));
  return system === 'windows'
    ? "@'\n" + script + "\n'@ | py -3 -I -"
    : "python3 -I - <<'TANDEM_EDITOR'\n" + script + "\nTANDEM_EDITOR";
}

export type Approval = { account: string; id: string; label: string; issued: number; expires: number };
export const approvalChannel = 'tandem.setup.approved';
export const current = (a: Approval, account: string, now: number) =>
  a.account === account && a.issued <= now && now < a.issued + 30 * 60_000;

export type Attempt = { state: 'waiting' | 'expired' | 'approved' } | { state: 'paired' | 'active'; id: string; label: string };

/** Only the device reserved by the selected browser approval can complete setup. */
export function attempt(
  approval: Approval | undefined, account: string, now: number,
  devices: Schemas['Device'][] | undefined,
  health: Schemas['DeviceHealth'][] | undefined,
): Attempt {
  if (!approval || approval.account !== account) return { state: 'waiting' };
  if (!current(approval, account, now)) return { state: 'expired' };
  const device = devices?.find(d => d.id === approval.id && d.platform !== 'wakatime');
  if (!device) return { state: now >= approval.expires ? 'expired' : 'approved' };
  const at = health?.find(d => d.id === device.id && d.kind === 'computer')?.last_activity_at;
  const active = at && Date.parse(at) >= Date.parse(device.created_at);
  return { state: active ? 'active' : 'paired', id: device.id, label: device.label };
}
