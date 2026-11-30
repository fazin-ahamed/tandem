import { describe, expect, it } from 'vitest';
import {
  NATIVE_HOST,
  STATUS_REQUEST,
  parseActivityReply,
  parseStatusReply,
  previewRequest,
  researchRequest,
} from './contract';
import { buildBeat, parseBeat, isCountedInteraction } from './probe';

describe('native contract', () => {
  it('uses the fixed host name', () => {
    expect(NATIVE_HOST).toBe('surf.fazin.tandem');
  });

  it('status request is exactly {v, type}', () => {
    expect(STATUS_REQUEST).toEqual({ v: 1, type: 'status' });
  });

  it('clamps ms to 1000 to 15000 and rejects bad ports', () => {
    expect(previewRequest(5173, 500, 0)).toBeNull();
    expect(previewRequest(5173, 1_000, 0)?.ms).toBe(1_000);
    expect(previewRequest(5173, 99_999, 0)?.ms).toBe(15_000);
    expect(previewRequest(0, 5_000, 0)).toBeNull();
    expect(previewRequest(65_536, 5_000, 0)).toBeNull();
    expect(previewRequest(5173.5, 5_000, 0)).toBeNull();
    expect(previewRequest(5173, Number.NaN, 0)).toBeNull();
  });

  it('never allows a negative interaction age', () => {
    expect(researchRequest('docs', 5_000, -3)?.interaction_age_ms).toBe(0);
  });

  it('parses a valid activity reply and rejects malformed ones', () => {
    expect(parseActivityReply({ v: 1, ok: true, recorded: true, reason: null })).toEqual({ v: 1, ok: true, recorded: true, reason: null });
    expect(parseActivityReply({ v: 1, ok: true, recorded: false, reason: 'idle' })?.reason).toBe('idle');
    expect(parseActivityReply({ v: 1, ok: false, reason: 'bad_request' })).toEqual({ v: 1, ok: false, reason: 'bad_request' });
    expect(parseActivityReply({ v: 2, ok: true, recorded: true, reason: null })).toBeNull();
    expect(parseActivityReply({ v: 1, ok: true, recorded: true, reason: 'nope' })).toBeNull();
    expect(parseActivityReply({ v: 1, ok: true, recorded: 'yes', reason: null })).toBeNull();
    expect(parseActivityReply(undefined)).toBeNull();
    expect(parseActivityReply('ok')).toBeNull();
  });

  it('parses a status reply', () => {
    expect(parseStatusReply({ v: 1, ok: true, paired: true, paused: false })).toEqual({ v: 1, ok: true, paired: true, paused: false });
    expect(parseStatusReply({ v: 1, ok: true, paired: true })).toBeNull();
    expect(parseStatusReply({ v: 1, ok: false, reason: 'bad_request' })).toBeNull();
  });
});

describe('probe messages carry no page data', () => {
  it('beat has exactly the probe fields and no URL, title or key data', () => {
    const beat = buildBeat({ pageId: 'abc', visible: true, focused: true, lastInteraction: 123 });
    expect(Object.keys(beat).sort()).toEqual(['focused', 'kind', 'lastInteraction', 'pageId', 'visible']);
  });

  it('parseBeat rejects extra or wrong-typed input', () => {
    expect(parseBeat({ kind: 'probe-beat', pageId: 'x', visible: true, focused: true, lastInteraction: null })).not.toBeNull();
    expect(parseBeat({ kind: 'probe-beat', pageId: '', visible: true, focused: true, lastInteraction: null })).toBeNull();
    expect(parseBeat({ kind: 'probe-beat', pageId: 'x', visible: 'yes', focused: true, lastInteraction: null })).toBeNull();
    expect(parseBeat({ kind: 'other', pageId: 'x', visible: true, focused: true, lastInteraction: null })).toBeNull();
  });

  it('counts only trusted pointer, key, wheel, touch and scroll events', () => {
    expect(isCountedInteraction('keydown', true)).toBe(true);
    expect(isCountedInteraction('pointerdown', true)).toBe(true);
    expect(isCountedInteraction('scroll', true)).toBe(true);
    expect(isCountedInteraction('keydown', false)).toBe(false);
    expect(isCountedInteraction('pointermove', true)).toBe(false);
    expect(isCountedInteraction('click', true)).toBe(false);
  });
});
