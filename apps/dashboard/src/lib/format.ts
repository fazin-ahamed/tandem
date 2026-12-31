// SPDX-License-Identifier: AGPL-3.0-only
// How Tandem writes durations, dates and tool names.

/** "2h 5m", "12m", "40s". */
export function duration(seconds: number): string {
  const whole = Math.floor(seconds);
  if (whole < 60) return seconds > 0 && !whole ? '<1s' : `${whole}s`;
  const minutes = Math.floor(whole / 60);
  const hours = Math.floor(minutes / 60);
  return hours ? `${hours}h ${minutes % 60}m` : `${minutes}m`;
}

/** The compact form under chart columns and in grid cells: "2h05", "12m", "". */
export function shortDuration(seconds: number): string {
  const minutes = Math.floor(seconds / 60);
  if (!minutes) return seconds > 0 ? '<1m' : '';
  return minutes < 60 ? `${minutes}m` : `${Math.floor(minutes / 60)}h${String(minutes % 60).padStart(2, '0')}`;
}

/** The same, said aloud for screen readers. */
export function spokenDuration(seconds: number): string {
  const whole = Math.floor(seconds);
  const count = (n: number, word: string) => `${n} ${word}${n === 1 ? '' : 's'}`;
  if (whole < 60) return count(whole, 'second');
  const hours = Math.floor(whole / 3600);
  const minutes = Math.floor(whole / 60) % 60;
  return `${hours ? `${count(hours, 'hour')}, ` : ''}${count(minutes, 'minute')}`;
}

export const dayLong = new Intl.DateTimeFormat(undefined, { weekday: 'long', month: 'short', day: 'numeric' });
export const monthDay = new Intl.DateTimeFormat(undefined, { month: 'short', day: 'numeric' });
export const clockTime = new Intl.DateTimeFormat(undefined, { hour: 'numeric', minute: '2-digit' });
export const weekdayShort = new Intl.DateTimeFormat(undefined, { weekday: 'short' });

/** "3:05 PM" today, "Sat" this week, "Nov 2" before that. */
export function when(iso: string | null | undefined, now = new Date()): string {
  if (!iso) return 'never';
  const at = new Date(iso);
  if (at.toDateString() === now.toDateString()) return clockTime.format(at);
  return now.getTime() - at.getTime() < 6 * 86_400_000 ? weekdayShort.format(at) : monthDay.format(at);
}

export function greeting(now = new Date()): string {
  const hour = now.getHours();
  if (hour < 5) return 'Up late';
  if (hour < 12) return 'Good morning';
  return hour < 18 ? 'Good afternoon' : 'Good evening';
}

export const fullDay = new Intl.DateTimeFormat(undefined, { weekday: 'long', month: 'long', day: 'numeric' });

const SOURCES: Record<string, string> = {
  claude: 'Claude Code',
  'claude-code': 'Claude Code',
  codex: 'Codex',
  copilot: 'Copilot CLI',
  'copilot-cli': 'Copilot CLI',
  'vscode-copilot': 'VS Code Copilot',
  qoder: 'Qoder',
  kimi: 'Kimi Code',
  'kimi-code': 'Kimi Code',
  grok: 'Grok Build',
  'grok-build': 'Grok Build',
  devin: 'Devin',
  antigravity: 'Antigravity',
  fx: 'fx',
  dsh: 'DeepSeek Harness',
  coco: 'Snowflake Cortex Code',
  'snowflake-coco': 'Snowflake Cortex Code',
  'deepseek-harness': 'DeepSeek Harness',
  'gemini-cli': 'Gemini CLI',
  'oh-my-pi': 'Oh My Pi',
  omp: 'Oh My Pi',
  pi: 'Pi',
  opencode: 'OpenCode',
  hermes: 'Hermes',
  cursor: 'Cursor',
  gemini: 'Gemini CLI',
  droid: 'Factory Droid',
  qwen: 'Qwen Code',
  kilo: 'Kilo CLI',
  amp: 'Amp',
  mcp: 'MCP tools and sampling',
  'acp-v1': 'ACP v1 turn',
  'acp-v2': 'ACP v2 foreground',
  cline: 'Cline CLI',
  'kiro-agent': 'Kiro CLI',
  'junie': 'JetBrains Junie',
  'trae-agent': 'Trae agent',
  'cascade': 'Windsurf Cascade',
  'crush': 'Crush',
  'vibe': 'Mistral Vibe',
  'commandcode': 'Command Code',
  'augment': 'Augment',
  'roo': 'Roo Code',
  't3code': 'T3 Code',
  'freebuff': 'Freebuff / Codebuff',
  'freebuff-desktop': 'Freebuff Desktop',
  'warp': 'Warp',
  'zed-agent': 'Zed Agent',
  'capy': 'Capy',
  'pi-durable': 'Pi Durable',
  'capy-cloud': 'Capy Cloud',
  'aider': 'Aider',
  'amp-orb': 'Amp Orb',
  'claude-cloud': 'Claude Code Cloud',
  'copilot-cloud': 'GitHub Copilot Cloud',
  'cursor-cloud': 'Cursor Cloud',
  'codex-cloud': 'Codex Cloud (managed)',
  vscode: 'VS Code',
  wakatime: 'WakaTime editors',
  recorder: 'Tandem recorder',
};

export const sourceName = (id: string) => SOURCES[id] ?? id;
