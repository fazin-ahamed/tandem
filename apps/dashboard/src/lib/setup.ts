// SPDX-License-Identifier: AGPL-3.0-only
// What "Add this computer" shows for each system.

/** The release the install steps fetch. GitHub never calls a beta "latest", so it is named here. */
export const RELEASE = 'v3.0.0-beta.2';
const repo = 'fazin-ahamed/tandem';
export const releasePage = `https://github.com/${repo}/releases/tag/${RELEASE}`;
export const download = (file: string) => `https://github.com/${repo}/releases/download/${RELEASE}/${file}`;
const script = (name: string) => `https://raw.githubusercontent.com/${repo}/${RELEASE}/packaging/${name}`;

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

/** One paste that installs the recorder and pairs it with this site. */
export function installCommand(system: System, origin: string): string {
  if (system === 'windows')
    return `$env:TANDEM_VERSION="${RELEASE}"; irm ${script('install.ps1')} | iex; & "$env:LOCALAPPDATA\\Programs\\Tandem\\bin\\tandem.exe" setup --server ${origin}`;
  return `curl -fsSL ${script('install.sh')} | TANDEM_VERSION=${RELEASE} sh && ~/.local/bin/tandem setup --server ${origin}`;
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
