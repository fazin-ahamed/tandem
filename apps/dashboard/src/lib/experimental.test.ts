// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from 'vitest';
import { delegatedFigure, experimentalCard } from './experimental.ts';
import type { Schemas } from './api/client.ts';

type Read = Schemas['Experimental'];

const ESTIMATE = {
  method: 'prior-v1',
  calibrated: false,
  counted_milliseconds: 2_700_000,
  quiet_milliseconds: 300_000,
  delegated_milliseconds: 600_000,
  pending_milliseconds: 0,
  human_milliseconds: 3_000_000,
  total_milliseconds: 3_600_000,
  covered_from: '2026-12-04T00:00:00Z',
  partial: false,
} satisfies NonNullable<Read['estimate']>;

const read = (over: Partial<Read> = {}): Read =>
  ({ label: 'experimental', official: false, usable_for_programs: false, estimate: ESTIMATE, ...over }) as Read;

describe('the experimental card', () => {
  it('shows the estimate with its parts', () => {
    expect(experimentalCard(read())).toEqual(ESTIMATE);
  });

  it('stays hidden with nothing to show', () => {
    expect(experimentalCard(null)).toBeNull();
    expect(experimentalCard(read({ estimate: null }))).toBeNull();
    expect(experimentalCard(read({ estimate: { ...ESTIMATE, total_milliseconds: 0 } }))).toBeNull();
  });

  it('refuses a figure that arrives without its labels', () => {
    expect(experimentalCard(read({ official: true }))).toBeNull();
    expect(experimentalCard(read({ usable_for_programs: true }))).toBeNull();
    expect(experimentalCard(read({ label: 'counted' }))).toBeNull();
  });
});

describe('the model figure', () => {
  const figure = { learned_model: true, synthetic_model: true, total_milliseconds: 60_000 } as NonNullable<Read['delegated']>;

  it('shows only what a model decided, under experimental labels', () => {
    expect(delegatedFigure(read({ delegated: figure }))).toEqual(figure);
    expect(delegatedFigure(read({ delegated: null }))).toBeNull();
    expect(delegatedFigure(read({ delegated: { ...figure, learned_model: false } }))).toBeNull();
    expect(delegatedFigure(read({ delegated: figure, official: true }))).toBeNull();
  });
});
