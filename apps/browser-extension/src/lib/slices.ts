import { previewRequest, researchRequest, type ActivityRequest } from './contract';
import type { PageMatch } from './sites';

/** A real input in this tab within this window counts as interaction. Matches the PRD idle warning (60 s). */
export const INTERACTION_WINDOW_MS = 60_000;

/**
 * Milliseconds since the last trusted interaction at `end`, or null when there is no usable evidence:
 * never seen, after `end`, or older than the window.
 */
export function interactionAge(end: number, lastInteraction: number | null | undefined): number | null {
  if (typeof lastInteraction !== 'number' || !Number.isFinite(lastInteraction)) return null;
  const age = end - lastInteraction;
  if (age < 0 || age > INTERACTION_WINDOW_MS) return null;
  return age;
}

/** Builds the exact native request for one slice. Null when the slice is too short or evidence is stale. */
export function buildSlice(match: PageMatch, ms: number, ageMs: number | null): ActivityRequest | null {
  if (ageMs === null) return null;
  if (match.kind === 'preview') return previewRequest(match.port, ms, ageMs);
  return researchRequest(match.category, ms, ageMs);
}
