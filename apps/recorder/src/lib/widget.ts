// SPDX-License-Identifier: AGPL-3.0-only
// What `tandem widget` reports, and the small pieces the panel draws from it. Every figure is this computer's alone.

export type Kind = 'you' | 'with_agent' | 'agent_alone';
export type Segment = { start_ms: number; end_ms: number; kind: Kind; origin_ms?: number; weight_ppm?: number; counted_ms?: number };

export type Held = { from_ms: number; to_ms: number; counted_ms: number; project: string | null; agent: string | null };

export type State = {
  v: 1;
  /** Set by the tray when `tandem widget` failed. Nothing else is then. */
  error?: string;
  /** Set by the tray: held work it should ask about now. */
  ask?: boolean;
  now_ms: number;
  version: string;
  computer: string | null;
  paired: boolean;
  dashboard: string;
  sent_ms: number | null;
  problem: string | null;
  paused: { since_ms: number | null; until_ms: number | null } | null;
  held: Held | null;
  day: { start_ms: number; end_ms: number; counted_ms: number; with_agent_ms: number; you_ms: number; agent_alone_ms: number };
  segments: Segment[];
  current: { since_ms: number; counted_ms: number; project: string | null; agent: string | null } | null;
};

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;

/** 22 min under an hour, 4h 05m from there. */
export function dur(ms: number): string {
  const minutes = Math.floor(Math.max(0, ms) / MINUTE);
  if (minutes < 60) return `${minutes} min`;
  return `${Math.floor(minutes / 60)}h ${String(minutes % 60).padStart(2, '0')}m`;
}

/** A length said in words: 30 min, 1 hour, 2 hours. */
export function span(ms: number): string {
  const minutes = Math.round(ms / MINUTE);
  if (minutes < 60 || minutes % 60) return dur(ms);
  const hours = minutes / 60;
  return hours === 1 ? '1 hour' : `${hours} hours`;
}

export const clock = (ms: number) => new Date(ms).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' });

export function ago(then: number, now: number): string {
  const seconds = Math.max(0, Math.round((now - then) / 1000));
  if (seconds < 60) return `${seconds}s ago`;
  if (seconds < 3600) return `${Math.floor(seconds / 60)} min ago`;
  if (seconds < 86_400) return `${Math.floor(seconds / 3600)} h ago`;
  return `${Math.floor(seconds / 86_400)} days ago`;
}

export const CELLS = 24;

/**
 * The part of today the strip shows: 9:00 to 21:00, widened to take in earlier work and the time now, cut at midnight.
 * Always 24 cells, so a longer day gets longer cells.
 */
export function stripWindow(state: Pick<State, 'day' | 'segments' | 'now_ms'>): [number, number] {
  const { start_ms: dayStart, end_ms: dayEnd } = state.day;
  const first = Math.min(...state.segments.map((s) => s.start_ms), Infinity);
  const last = Math.max(...state.segments.map((s) => s.end_ms), state.now_ms);
  const floorHour = (t: number) => dayStart + Math.floor((t - dayStart) / HOUR) * HOUR;
  const ceilHour = (t: number) => dayStart + Math.ceil((t - dayStart) / HOUR) * HOUR;
  const start = Math.max(dayStart, Math.min(dayStart + 9 * HOUR, floorHour(first)));
  let end = Math.max(start + 12 * HOUR, ceilHour(last));
  // Cells of whole half hours.
  end = start + Math.ceil((end - start) / (CELLS * 30 * MINUTE)) * CELLS * 30 * MINUTE;
  if (end > dayEnd) return [Math.max(dayStart, dayEnd - (end - start)), dayEnd];
  return [start, end];
}

export type Cell = '' | 'you' | 'ag' | 'later' | 'paused' | 'found';

const overlap = (a: number, b: number, from: number, to: number) => Math.max(0, Math.min(b, to) - Math.max(a, from));

/**
 * Two lanes of cells. A cell is filled once a third of it was that kind of time: you (alone or with your agent) in
 * the top lane, your agent working with you in the bottom. Held work shows as found, a pause as stripes, and the time
 * still to come as hollow.
 */
export function cells(state: Pick<State, 'segments' | 'now_ms' | 'paused' | 'held'>, [start, end]: [number, number]) {
  const size = (end - start) / CELLS;
  const you: Cell[] = [];
  const agent: Cell[] = [];
  const pausedFrom = state.paused?.since_ms ?? null;
  for (let i = 0; i < CELLS; i++) {
    const a = start + i * size;
    const b = a + size;
    const share = (kinds: Kind[]) =>
      state.segments.filter((s) => kinds.includes(s.kind)).reduce((sum, s) => sum + overlap(a, b, s.start_ms, s.end_ms), 0) / size;
    const held = state.held && overlap(a, b, state.held.from_ms, Math.max(state.held.to_ms, state.held.from_ms + MINUTE)) > 0;
    const paused = pausedFrom !== null && overlap(a, b, pausedFrom, state.now_ms) > 0;
    const later = a >= state.now_ms;
    const lane = (filled: boolean, kind: Cell, heldHere: boolean): Cell =>
      filled ? kind : heldHere ? 'found' : paused ? 'paused' : later ? 'later' : '';
    you.push(lane(share(['you', 'with_agent']) >= 1 / 3, 'you', !!held));
    agent.push(lane(share(['with_agent']) >= 1 / 3, 'ag', !!held && !!state.held?.agent));
  }
  return { you, agent };
}

/** Five hour labels along the strip. */
export function ticks([start, end]: [number, number]): string[] {
  return [0, 1, 2, 3, 4].map((i) => {
    const at = new Date(start + ((end - start) * i) / 4);
    return at.getMinutes() ? `${at.getHours()}:${String(at.getMinutes()).padStart(2, '0')}` : String(at.getHours());
  });
}

/** Where now falls along the strip, from 0 to 1, or null outside it. */
export function nowAt([start, end]: [number, number], now: number): number | null {
  return now < start || now > end ? null : (now - start) / (end - start);
}

const AGENTS: Record<string, string> = {
  claude: 'Claude Code',
  'claude-code': 'Claude Code',
  codex: 'Codex',
  cursor: 'Cursor',
  gemini: 'Gemini CLI',
  'gemini-cli': 'Gemini CLI',
  opencode: 'OpenCode',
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
  droid: 'Factory Droid',
  qwen: 'Qwen Code',
  kimi: 'Kimi Code',
  'kimi-code': 'Kimi Code',
  kilo: 'Kilo CLI',
  copilot: 'GitHub Copilot',
  'copilot-cli': 'Copilot CLI',
  'vscode-copilot': 'VS Code Copilot',
  grok: 'Grok Build',
  'grok-build': 'Grok Build',
  dsh: 'DeepSeek Harness',
  coco: 'Snowflake Cortex Code',
  qoder: 'Qoder',
  devin: 'Devin',
  antigravity: 'Antigravity',
  omp: 'Oh My Pi',
  'oh-my-pi': 'Oh My Pi',
  pi: 'Pi',
  hermes: 'Hermes',
};

export const agentName = (id: string) => AGENTS[id] ?? id;

/** A source reported on this computer, not proof of an active run or participation in this project. */
export function recentAgentReport(id: string | null) {
  if (!id) return null;
  const name = agentName(id);
  return {
    visible: `${name} reported recently on this computer`,
    accessible: `${name} reported activity on this computer within the last five minutes. An active run on this project is not confirmed.`,
  };
}

export type Mark = 'claude' | 'codex' | 'cursor' | 'gemini';

export function markOf(id: string): Mark | null {
  const name = agentName(id);
  if (name === 'Claude Code') return 'claude';
  if (name === 'Codex') return 'codex';
  if (name === 'Cursor') return 'cursor';
  if (name === 'Gemini CLI') return 'gemini';
  return null;
}

/** Agent marks, Simple Icons (CC0), each drawn in its own colour. */
export const MARKS: Record<Mark, { color: string; path: string }> = {
  claude: {
    color: '#d97757',
    path: 'm4.714 15.956l4.718-2.648l.079-.23l-.08-.128h-.23l-.79-.048l-2.695-.073l-2.337-.097l-2.265-.122l-.57-.121l-.535-.704l.055-.353l.48-.321l.685.06l1.518.104l2.277.157l1.651.098l2.447.255h.389l.054-.158l-.133-.097l-.103-.098l-2.356-1.596l-2.55-1.688l-1.336-.972l-.722-.491L2 6.223l-.158-1.008l.656-.722l.88.06l.224.061l.893.686l1.906 1.476l2.49 1.833l.364.304l.146-.104l.018-.072l-.164-.274l-1.354-2.446l-1.445-2.49l-.644-1.032l-.17-.619a3 3 0 0 1-.103-.729L6.287.133L6.7 0l.995.134l.42.364l.619 1.415L9.735 4.14l1.555 3.03l.455.898l.243.832l.09.255h.159V9.01l.127-1.706l.237-2.095l.23-2.695l.08-.76l.376-.91l.747-.492l.583.28l.48.685l-.067.444l-.286 1.851l-.558 2.903l-.365 1.942h.213l.243-.242l.983-1.306l1.652-2.064l.728-.82l.85-.904l.547-.431h1.032l.759 1.129l-.34 1.166l-1.063 1.347l-.88 1.142l-1.263 1.7l-.79 1.36l.074.11l.188-.02l2.853-.606l1.542-.28l1.84-.315l.832.388l.09.395l-.327.807l-1.967.486l-2.307.462l-3.436.813l-.043.03l.049.061l1.548.146l.662.036h1.62l3.018.225l.79.522l.473.638l-.08.485l-1.213.62l-1.64-.389l-3.825-.91l-1.31-.329h-.183v.11l1.093 1.068l2.003 1.81l2.508 2.33l.127.578l-.321.455l-.34-.049l-2.204-1.657l-.85-.747l-1.925-1.62h-.127v.17l.443.649l2.343 3.521l.122 1.08l-.17.353l-.607.213l-.668-.122l-1.372-1.924l-1.415-2.168l-1.141-1.943l-.14.08l-.674 7.254l-.316.37l-.728.28l-.607-.461l-.322-.747l.322-1.476l.388-1.924l.316-1.53l.285-1.9l.17-.632l-.012-.042l-.14.018l-1.432 1.967l-2.18 2.945l-1.724 1.845l-.413.164l-.716-.37l.066-.662l.401-.589l2.386-3.036l1.439-1.882l.929-1.086l-.006-.158h-.055L4.138 18.56l-1.13.146l-.485-.456l.06-.746l.231-.243l1.907-1.312Z',
  },
  codex: {
    color: '#e7e7e4',
    path: 'M22.282 9.821a6 6 0 0 0-.516-4.91a6.05 6.05 0 0 0-6.51-2.9A6.065 6.065 0 0 0 4.981 4.18a6 6 0 0 0-3.998 2.9a6.05 6.05 0 0 0 .743 7.097a5.98 5.98 0 0 0 .51 4.911a6.05 6.05 0 0 0 6.515 2.9A6 6 0 0 0 13.26 24a6.06 6.06 0 0 0 5.772-4.206a6 6 0 0 0 3.997-2.9a6.06 6.06 0 0 0-.747-7.073M13.26 22.43a4.48 4.48 0 0 1-2.876-1.04l.141-.081l4.779-2.758a.8.8 0 0 0 .392-.681v-6.737l2.02 1.168a.07.07 0 0 1 .038.052v5.583a4.504 4.504 0 0 1-4.494 4.494M3.6 18.304a4.47 4.47 0 0 1-.535-3.014l.142.085l4.783 2.759a.77.77 0 0 0 .78 0l5.843-3.369v2.332a.08.08 0 0 1-.033.062L9.74 19.95a4.5 4.5 0 0 1-6.14-1.646M2.34 7.896a4.5 4.5 0 0 1 2.366-1.973V11.6a.77.77 0 0 0 .388.677l5.815 3.354l-2.02 1.168a.08.08 0 0 1-.071 0l-4.83-2.786A4.504 4.504 0 0 1 2.34 7.872zm16.597 3.855l-5.833-3.387L15.119 7.2a.08.08 0 0 1 .071 0l4.83 2.791a4.494 4.494 0 0 1-.676 8.105v-5.678a.79.79 0 0 0-.407-.667m2.01-3.023l-.141-.085l-4.774-2.782a.78.78 0 0 0-.785 0L9.409 9.23V6.897a.07.07 0 0 1 .028-.061l4.83-2.787a4.5 4.5 0 0 1 6.68 4.66zm-12.64 4.135l-2.02-1.164a.08.08 0 0 1-.038-.057V6.075a4.5 4.5 0 0 1 7.375-3.453l-.142.08L8.704 5.46a.8.8 0 0 0-.393.681zm1.097-2.365l2.602-1.5l2.607 1.5v2.999l-2.597 1.5l-2.607-1.5Z',
  },
  cursor: {
    color: '#e7e7e4',
    path: 'M11.503.131L1.891 5.678a.84.84 0 0 0-.42.726v11.188c0 .3.162.575.42.724l9.609 5.55a1 1 0 0 0 .998 0l9.61-5.55a.84.84 0 0 0 .42-.724V6.404a.84.84 0 0 0-.42-.726L12.497.131a1.01 1.01 0 0 0-.996 0M2.657 6.338h18.55c.263 0 .43.287.297.515L12.23 22.918c-.062.107-.229.064-.229-.06V12.335a.59.59 0 0 0-.295-.51l-9.11-5.257c-.109-.063-.064-.23.061-.23',
  },
  gemini: {
    color: '#4c8df6',
    path: 'M11.04 19.32Q12 21.51 12 24q0-2.49.93-4.68q.96-2.19 2.58-3.81t3.81-2.55Q21.51 12 24 12q-2.49 0-4.68-.93a12.3 12.3 0 0 1-3.81-2.58a12.3 12.3 0 0 1-2.58-3.81Q12 2.49 12 0q0 2.49-.96 4.68q-.93 2.19-2.55 3.81a12.3 12.3 0 0 1-3.81 2.58Q2.49 12 0 12q2.49 0 4.68.96q2.19.93 3.81 2.55t2.55 3.81',
  },
};

/** The Tandem mark, two linked rounded halves. */
export const TANDEM_MARK =
  'M14.5 2h3a5.5 5.5 0 0 1 0 11H16a1 1 0 0 0-1 1v2.5a5.5 5.5 0 0 1-5.5 5.5h-3a5.5 5.5 0 0 1 0-11H8a1 1 0 0 0 1-1V7.5A5.5 5.5 0 0 1 14.5 2Zm.7 5.5a2.3 2.3 0 1 0 4.6 0a2.3 2.3 0 1 0-4.6 0Zm-11 9a2.3 2.3 0 1 0 4.6 0a2.3 2.3 0 1 0-4.6 0Z';

/** What the recorder is doing, in a word, for the pill beside the mark. */
export function status(state: Pick<State, 'paused' | 'problem' | 'current'>): { label: string; tone: 'on' | 'idle' | 'warn' } {
  if (state.paused) return { label: 'Paused', tone: 'warn' };
  if (state.problem) return { label: 'Sync issue', tone: 'warn' };
  return state.current ? { label: 'Recording', tone: 'on' } : { label: 'Waiting', tone: 'idle' };
}

export function synced(state: Pick<State, 'paired' | 'problem' | 'sent_ms' | 'now_ms'>): string {
  if (!state.paired) return 'Not paired';
  if (state.problem) return 'Sending paused';
  return state.sent_ms ? `Synced ${ago(state.sent_ms, state.now_ms)}` : 'Nothing sent yet';
}

/** Where a stretch of time sits along the strip, in percent, or null when none of it is inside. */
export function place(from: number, to: number, [start, end]: [number, number]) {
  const left = Math.max(from, start);
  const right = Math.min(to, end);
  if (right <= left) return null;
  return { left: (100 * (left - start)) / (end - start), width: (100 * (right - left)) / (end - start) };
}

/** Whole hours to label along the strip, about six of them. */
export function hourMarks([start, end]: [number, number]) {
  const step = Math.max(1, Math.ceil((end - start) / HOUR / 6));
  const marks: { at: number; left: number; label: string }[] = [];
  for (let at = start; at <= end; at += step * HOUR) {
    marks.push({ at, left: (100 * (at - start)) / (end - start), label: String(new Date(at).getHours()).padStart(2, '0') });
  }
  return marks;
}

const REPORT_KEYS =
  /^ {2}(recorder|today|projects|server|waiting|warning|held|journal|hooks|capture|device key|screen lock|repo links|windows|idle check|prompt timing|T3 Desktop|thread scope)\s+(.+)$/;
const REPORT_TOOL = /^ {2}(.+?)\s+(auto-connected|not connected|connected)\s+(\S.*)$/;

/** `tandem doctor`'s text as rows to lay out. A line it doesn't know is kept as a note, so nothing is dropped. */
export function parseReport(text: string) {
  const facts: { key: string; value: string }[] = [];
  const tools: { name: string; connected: boolean; detail: string }[] = [];
  const notes: string[] = [];
  for (const line of text.split(/\r?\n/)) {
    if (!line.trim() || line.trim() === 'Tandem doctor') continue;
    const tool = line.match(REPORT_TOOL);
    const fact = tool ? null : line.match(REPORT_KEYS);
    if (tool) tools.push({ name: tool[1].trim(), connected: tool[2] !== 'not connected', detail: tool[3] });
    else if (fact) facts.push({ key: fact[1], value: fact[2] });
    else notes.push(line.trim());
  }
  return { facts, tools, notes };
}

/** Elapsed hours, including the extra or missing hour when clocks change. */
export function hourly({ day, segments }: Pick<State, 'day' | 'segments'>) {
  return Array.from({ length: Math.ceil((day.end_ms - day.start_ms) / HOUR) }, (_, i) => {
    const start = day.start_ms + i * HOUR;
    const end = Math.min(start + HOUR, day.end_ms);
    const ms = { you: 0, with_agent: 0, agent_alone: 0 };
    // Older recorders return per-project walls. Union them before classifying
    // each interval, even if a different project supplied its agent runtime.
    const edges = new Map<number, [number, Segment][]>();
    for (const s of segments) {
      const a = Math.max(start, s.start_ms), b = Math.min(end, s.end_ms);
      if (a >= b) continue;
      for (const at of [a,b]) {
        const list = edges.get(at) ?? [];
        list.push([at === a ? 1 : -1, s]);
        edges.set(at, list);
      }
    }
    const active = new Set<Segment>();
    let agents = 0, from = start;
    for (const [at, changes] of [...edges].sort(([a],[b]) => a-b)) {
      const s = active.values().next().value;
      if (s) {
        const origin = s.origin_ms ?? s.start_ms;
        const prefix = (t: number) => s.weight_ppm != null
          ? Math.floor((t-origin)*s.weight_ppm/1e6)
          : Math.floor((t-s.start_ms)*(s.counted_ms ?? s.end_ms-s.start_ms)/(s.end_ms-s.start_ms));
        ms[agents ? 'with_agent' : 'you'] += prefix(at) - prefix(from);
      } else if (agents) ms.agent_alone += at-from;
      for (const [delta, piece] of changes) {
        if (piece.kind !== 'you') agents += delta;
        if (piece.kind !== 'agent_alone') {
          if (delta > 0) active.add(piece);
          else active.delete(piece);
        }
      }
      from = at;
    }
    return { start, end, ...ms };
  });
}
