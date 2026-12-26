// Native messaging contract with the Tandem recorder. Fixed: the recorder implements exactly this.
// Requests carry only the fields below. Nothing else (no URL, title, host name, key codes, coordinates, content).

export const NATIVE_HOST = 'surf.fazin.tandem';
export const PROTOCOL_VERSION = 1;

export const SLICE_MIN_MS = 1_000;
export const SLICE_MAX_MS = 15_000;

export type ResearchCategory = 'docs' | 'ai_chat';
export type RecorderReason = 'no_project' | 'idle' | 'paused' | 'unsupported';

export type PreviewActivity = {
  v: 1;
  type: 'activity';
  kind: 'preview';
  port: number;
  ms: number;
  interaction_age_ms: number;
  end_ms?: number;
};

export type ResearchActivity = {
  v: 1;
  type: 'activity';
  kind: 'research';
  category: ResearchCategory;
  ms: number;
  interaction_age_ms: number;
  end_ms?: number;
};

export type ActivityRequest = PreviewActivity | ResearchActivity;
export type StatusRequest = { v: 1; type: 'status' };
export type NativeRequest = ActivityRequest | StatusRequest;

export type ActivityReply = { v: 1; ok: true; recorded: boolean; reason: RecorderReason | null };
export type StatusReply = { v: 1; ok: true; paired: boolean; paused: boolean };
export type ErrorReply = { v: 1; ok: false; reason: 'bad_request' };

const REASONS: ReadonlySet<string> = new Set(['no_project', 'idle', 'paused', 'unsupported']);

/** Slice request for a localhost preview. `ms` and `interactionAgeMs` are clamped to the contract. */
export function previewRequest(port: number, ms: number, interactionAgeMs: number): PreviewActivity | null {
  if (!Number.isInteger(port) || port < 1 || port > 65_535) return null;
  const slice = clampSlice(ms);
  if (slice === null) return null;
  return {
    v: 1,
    type: 'activity',
    kind: 'preview',
    port,
    ms: slice,
    interaction_age_ms: clampAge(interactionAgeMs),
  };
}

/** Slice request for a documentation or AI chat site. Carries only the coarse category. */
export function researchRequest(category: ResearchCategory, ms: number, interactionAgeMs: number): ResearchActivity | null {
  const slice = clampSlice(ms);
  if (slice === null) return null;
  return {
    v: 1,
    type: 'activity',
    kind: 'research',
    category,
    ms: slice,
    interaction_age_ms: clampAge(interactionAgeMs),
  };
}

export const STATUS_REQUEST: StatusRequest = { v: 1, type: 'status' };

function clampSlice(ms: number): number | null {
  if (!Number.isFinite(ms)) return null;
  const whole = Math.round(ms);
  if (whole < SLICE_MIN_MS) return null;
  return Math.min(whole, SLICE_MAX_MS);
}

function clampAge(ms: number): number {
  if (!Number.isFinite(ms) || ms < 0) return 0;
  return Math.min(Math.round(ms), SLICE_MAX_MS * 4);
}

/** Parses a reply from the recorder. Anything unexpected returns null (treated as unavailable). */
export function parseActivityReply(value: unknown): ActivityReply | ErrorReply | null {
  if (!isRecord(value) || value.v !== 1 || typeof value.ok !== 'boolean') return null;
  if (value.ok === false) return value.reason === 'bad_request' ? { v: 1, ok: false, reason: 'bad_request' } : null;
  if (typeof value.recorded !== 'boolean') return null;
  if (value.reason !== null && (typeof value.reason !== 'string' || !REASONS.has(value.reason))) return null;
  return { v: 1, ok: true, recorded: value.recorded, reason: value.reason as RecorderReason | null };
}

export function parseStatusReply(value: unknown): StatusReply | null {
  if (!isRecord(value) || value.v !== 1 || value.ok !== true) return null;
  if (typeof value.paired !== 'boolean' || typeof value.paused !== 'boolean') return null;
  return { v: 1, ok: true, paired: value.paired, paused: value.paused };
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}
