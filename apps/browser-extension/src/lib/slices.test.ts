import { describe, expect, it } from 'vitest';
import { INTERACTION_WINDOW_MS, buildSlice, interactionAge } from './slices';
import { SLICE_MAX_MS, SLICE_MIN_MS } from './contract';

describe('interactionAge (freshness)', () => {
  const end = 1_000_000;

  it('is the gap between the last trusted interaction and the slice end', () => {
    expect(interactionAge(end, end - 4_200)).toBe(4_200);
    expect(interactionAge(end, end)).toBe(0);
  });

  it('is inside the window at exactly the window length and outside one ms later', () => {
    expect(interactionAge(end, end - INTERACTION_WINDOW_MS)).toBe(INTERACTION_WINDOW_MS);
    expect(interactionAge(end, end - INTERACTION_WINDOW_MS - 1)).toBeNull();
  });

  it('has no evidence when there was never an interaction, or it is after the end', () => {
    expect(interactionAge(end, null)).toBeNull();
    expect(interactionAge(end, undefined)).toBeNull();
    expect(interactionAge(end, Number.NaN)).toBeNull();
    expect(interactionAge(end, end + 1)).toBeNull();
  });
});

describe('buildSlice (exact request shape)', () => {
  it('builds the preview request with exactly the contract fields', () => {
    const request = buildSlice({ kind: 'preview', port: 5173 }, 15_000, 4_200);
    expect(request).toEqual({ v: 1, type: 'activity', kind: 'preview', port: 5173, ms: 15_000, interaction_age_ms: 4_200 });
    expect(Object.keys(request ?? {}).sort()).toEqual(['interaction_age_ms', 'kind', 'ms', 'port', 'type', 'v']);
  });

  it('builds the research request with only the category, never a host', () => {
    const request = buildSlice({ kind: 'research', category: 'docs', host: 'docs.rs' }, 15_000, 4_200);
    expect(request).toEqual({ v: 1, type: 'activity', kind: 'research', category: 'docs', ms: 15_000, interaction_age_ms: 4_200 });
    expect(JSON.stringify(request)).not.toContain('docs.rs');
    expect(Object.keys(request ?? {}).sort()).toEqual(['category', 'interaction_age_ms', 'kind', 'ms', 'type', 'v']);
  });

  it('refuses slices shorter than the minimum and slices with no interaction evidence', () => {
    expect(buildSlice({ kind: 'preview', port: 80 }, SLICE_MIN_MS - 1, 0)).toBeNull();
    expect(buildSlice({ kind: 'preview', port: 80 }, 10_000, null)).toBeNull();
  });

  it('caps the slice at the maximum', () => {
    expect(buildSlice({ kind: 'research', category: 'ai_chat', host: 'claude.ai' }, 99_000, 0)?.ms).toBe(SLICE_MAX_MS);
  });
});
