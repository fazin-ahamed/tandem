// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from 'vitest';
import { experimentalCard, gapWords, releaseWords } from './experimental.ts';
import type { Schemas } from './api/client.ts';

type Read = Schemas['Experimental'];
type Shadow = NonNullable<Read['learned']>;

const FIGURE = {
  policy_id: 'learned-human-v1',
  metric_definition: 'experimental_learned_human_time_estimate',
  revision: 'rev_9',
  status: 'supported',
  as_of: '2026-12-06T00:00:00Z',
  total_milliseconds: 2_700_000,
  total_seconds: 2_700,
  human_milliseconds: 2_700_000,
  delegated_milliseconds: 0,
  owned_milliseconds: 2_700_000,
  credited_ppm: 1_000_000,
  frozen_before_ms: 1_700_000_000_000,
  graph_confidence_pm: null,
  release: {
    engine_digest: 'e'.repeat(64),
    feature_digest: 'f'.repeat(64),
    model_digest: 'm'.repeat(64),
    calibration_digest: 'c'.repeat(64),
    policy_digest: 'p'.repeat(64),
    release_digest: 'd'.repeat(64),
    learned_model: false,
    fallback_reason: 'no_release',
  },
} satisfies Shadow;

const STRICT = { total_milliseconds: 2_700_000 } as Read['strict'];

const read = (over: Partial<Read> = {}, figure: Shadow | null = FIGURE): Read =>
  ({
    label: 'experimental',
    official: false,
    usable_for_programs: false,
    notice: 'not Tandem’s official metric',
    from: '2026-12-04T00:00:00Z',
    to: '2026-12-06T00:00:00Z',
    strict: STRICT,
    learned: figure,
    ...over,
  }) as Read;

describe('the experimental card', () => {
  it('stays hidden when there is no shadow figure to show', () => {
    expect(experimentalCard(null)).toBeNull();
    expect(experimentalCard(undefined)).toBeNull();
    expect(experimentalCard(read({}, null))).toBeNull();
  });

  it('refuses a figure that arrives without its labels', () => {
    expect(experimentalCard(read({ official: true }))).toBeNull();
    expect(experimentalCard(read({ usable_for_programs: true }))).toBeNull();
    expect(experimentalCard(read({ label: 'counted' }))).toBeNull();
  });

  it('measures the experiment against the counted figure instead of replacing it', () => {
    expect(experimentalCard(read())?.gap).toBe(0);
    expect(experimentalCard(read())?.credited).toBe(100);
    expect(experimentalCard(read({ strict: { total_milliseconds: 2_000_000 } as Read['strict'] }))?.gap).toBe(700_000);
  });

  it('says the counted rule decided while no trained release exists', () => {
    const card = experimentalCard(read())!;
    expect(releaseWords(card)).toContain('No trained release');
    expect(releaseWords(card)).toContain('no_release');
    expect(releaseWords({ ...card, learned: true })).toContain('A trained release');
  });

  it('describes an equal figure as equal rather than as a second total', () => {
    expect(gapWords(0)).toBe('the same number as the figure above');
    expect(gapWords(700_000)).toBe('11m more than the figure above');
    expect(gapWords(-700_000)).toBe('11m less than the figure above');
  });
});
