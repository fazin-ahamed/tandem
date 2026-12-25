// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from 'vitest';
import type { Schemas } from '#lib/api/client.ts';
import { duration } from '#lib/format.ts';
import { loopFacts, loopState, loopSummary, runStory } from '#lib/loops.ts';

const run = (patch: Partial<Schemas['Run']> = {}): Schemas['Run'] => ({
  at_ms: 0, result: 'fail', by: 'you', edits: 0, prompts: 0, agent: false, ...patch,
});
const loop = (patch: Partial<Schemas['ProblemLoop']> = {}): Schemas['ProblemLoop'] => ({
  project_id: 'p', tool: 'npm test', start_ms: 0, end_ms: 1, solved: true, active: false, runs: [run()],
  attempts: 2, your_attempts: 1, your_ms: 360_000, agent_alone_ms: 0, ...patch,
});

describe('problem loops', () => {
  it('describes observations without claiming they changed the outcome', () => {
    expect(runStory(run(), true)).toBe('Failed first, run attributed to you');
    expect(runStory(run({ result: 'pass', by: 'agent', prompts: 2, agent: true }), false)).toBe(
      'Passed, the agent ran it. Seen since the last run: 2 of your prompts and agent work',
    );
    expect(runStory(run({ by: 'unclear' }), false)).toBe('Failed, unclear who ran it. No change observed since the last run');
  });

  it('does not turn missing human evidence into proof of agent-only work', () => {
    expect(loopState(loop())).toEqual({ text: 'Check passed', tone: 'solved' });
    expect(loopState(loop({ your_attempts: 0 }))).toEqual({ text: 'Check passed · no human attempt observed', tone: 'solved' });
    expect(loopState(loop({ solved: false, active: true }))).toEqual({ text: 'Awaiting another check', tone: 'open' });
    expect(loopState(loop({ solved: false, active: false, your_attempts: 0, attempts: 0 }))).toEqual({ text: 'No recorded pass', tone: 'open' });
    expect(loopFacts(loop(), duration)).toEqual(['6m counted during these checks', '2 attempts, 1 with human activity observed']);
  });

  it('sums up a week, and a day without a total that could count twice', () => {
    const week = [loop(), loop({ solved: false }), loop({ your_attempts: 0 })];
    expect(loopSummary(week, 360)).toBe(
      '6m counted during loops with human activity observed · 2 passed · 1 unresolved · 1 with no human attempt observed',
    );
    expect(loopSummary(week, null)).toBe('2 passed · 1 unresolved · 1 with no human attempt observed');
    expect(loopSummary([week[2]], null)).toBe('1 passed · 0 unresolved · 1 with no human attempt observed');
    expect(loopSummary([], 0)).toContain('No check loops to show');
    expect(loopSummary([], 0)).toContain('unknown result');
  });
});
