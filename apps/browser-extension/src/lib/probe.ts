// Page-side rules. The probe sends only: its page instance id, whether it is visible and focused,
// and the time of the last trusted interaction. No URL, title, key, coordinates or content.

export const BEAT_INTERVAL_MS = 15_000;

/** Only these events count as interaction. Pointer moves alone are hover, not use, so they are excluded. */
export const INTERACTION_EVENTS = ['pointerdown', 'keydown', 'wheel', 'touchstart', 'scroll'] as const;

export function isCountedInteraction(type: string, isTrusted: boolean): boolean {
  return isTrusted && (INTERACTION_EVENTS as readonly string[]).includes(type);
}

export const LOCAL_MATCHES = [
  'http://localhost/*',
  'https://localhost/*',
  'http://127.0.0.1/*',
  'https://127.0.0.1/*',
  'http://[::1]/*',
  'https://[::1]/*',
] as const;

export type Beat = {
  kind: 'probe-beat';
  pageId: string;
  visible: boolean;
  focused: boolean;
  lastInteraction: number | null;
};

export function buildBeat(input: Omit<Beat, 'kind'>): Beat {
  return {
    kind: 'probe-beat',
    pageId: input.pageId,
    visible: input.visible,
    focused: input.focused,
    lastInteraction: input.lastInteraction,
  };
}

export function parseBeat(value: unknown): Beat | null {
  if (typeof value !== 'object' || value === null) return null;
  const v = value as Record<string, unknown>;
  if (v.kind !== 'probe-beat' || typeof v.pageId !== 'string' || v.pageId.length === 0 || v.pageId.length > 64) return null;
  if (typeof v.visible !== 'boolean' || typeof v.focused !== 'boolean') return null;
  const last = v.lastInteraction;
  if (last !== null && (typeof last !== 'number' || !Number.isFinite(last))) return null;
  return { kind: 'probe-beat', pageId: v.pageId, visible: v.visible, focused: v.focused, lastInteraction: last };
}
