// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from 'vitest';
import { contribution, remaining, type Scenario } from './research.ts';

const scenario = (id: string, version = 1): Scenario => ({ id, version, title: id, steps: ['x'] });

describe('research help', () => {
  it('asks again only about what is new', () => {
    const all = [scenario('a'), scenario('b', 2), scenario('c')];
    // An example that changed has a new version, so it counts as new.
    expect(remaining(all, ['a@1', 'b@1'], new Set(['c'])).map((s) => s.id)).toEqual(['b']);
  });

  it('sends four fields and nothing else', () => {
    expect(contribution(scenario('a', 3), 'not_sure')).toEqual({ scenario_id: 'a', scenario_version: 3, response: 'not_sure', schema_version: 1 });
  });
});
