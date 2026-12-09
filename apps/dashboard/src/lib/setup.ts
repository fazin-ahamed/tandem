// SPDX-License-Identifier: AGPL-3.0-only
// What "Add this computer" shows for each system.
import type { Schemas } from './api/client.ts';

/** The release the install steps fetch. GitHub never calls a beta "latest", so it is named here. */
export const RELEASE = 'v3.0.0-beta.2';
const repo = 'fazin-ahamed/tandem';
export const releasePage = `https://github.com/${repo}/releases/tag/${RELEASE}`;
export const download = (file: string) => `https://github.com/${repo}/releases/download/${RELEASE}/${file}`;

export type System = 'linux' | 'windows' | 'mac';
export const systems: { id: System; label: string }[] = [
  { id: 'linux', label: 'Linux' },
  { id: 'windows', label: 'Windows' },
  { id: 'mac', label: 'macOS' },
];

export function detect(agent: string): System {
  if (/windows/i.test(agent)) return 'windows';
  if (/mac os|macintosh/i.test(agent)) return 'mac';
  return 'linux';
}

export const HOSTED = 'https://app.tandem.fazin.surf';

/** One paste that installs the recorder and pairs it. The scripts it fetches are in static/ and pin RELEASE. */
export function installCommand(system: System, origin: string): string {
  // The recorder pairs with the hosted site unless told otherwise.
  const other = origin !== HOSTED;
  if (system === 'windows') return `${other ? `$env:TANDEM_SERVER="${origin}"; ` : ''}irm ${origin}/windows.txt | iex`;
  return `curl -fsSL ${origin}/install.sh | ${other ? `TANDEM_SERVER=${origin} ` : ''}sh`;
}

/** One paste that points every WakaTime plugin at this site, keeping a copy of the old settings. */
export function editorCommand(system: System, apiUrl: string, apiKey: string): string {
  if (system === 'windows')
    return [
      '$c = "$HOME\\.wakatime.cfg"',
      'if (Test-Path $c) { Copy-Item $c "$c.bak" -Force }',
      `Set-Content -Path $c -Value "[settings]\`napi_url = ${apiUrl}\`napi_key = ${apiKey}"`,
    ].join('\n');
  return [
    '[ -f ~/.wakatime.cfg ] && cp ~/.wakatime.cfg ~/.wakatime.cfg.bak',
    "cat > ~/.wakatime.cfg <<'EOF'",
    '[settings]',
    `api_url = ${apiUrl}`,
    `api_key = ${apiKey}`,
    'EOF',
  ].join('\n');
}

export type Attempt = { state: 'waiting' } | { state: 'paired' | 'active'; id: string; label: string };

/** Where this one installation has got to. Only a computer that was not there when the attempt began counts, and only
 *  what that computer itself sent makes it active, so another computer's work never looks like success. */
export function attempt(
  known: ReadonlySet<string> | undefined,
  devices: Schemas['Device'][] | undefined,
  health: Schemas['DeviceHealth'][] | undefined,
): Attempt {
  if (!known) return { state: 'waiting' };
  const added = (devices ?? []).filter((d) => d.platform !== 'wakatime' && !known.has(d.id));
  const reported = new Set((health ?? []).filter((d) => d.last_reported_at).map((d) => d.id));
  const sending = added.find((d) => reported.has(d.id));
  const device = sending ?? added.at(-1);
  if (!device) return { state: 'waiting' };
  return { state: sending ? 'active' : 'paired', id: device.id, label: device.label };
}
