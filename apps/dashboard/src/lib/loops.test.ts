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
  it('says what changed before each run', () => {
    expect(runStory(run(), true)).toBe('Failed first, you ran it');
    expect(runStory(run({ result: 'pass', by: 'agent', prompts: 2, agent: true }), false)).toBe(
      'Passed after 2 of your prompts and agent work, the agent ran it',
    );
    expect(runStory(run({ by: 'unclear' }), false)).toBe('Failed after no change, unclear who ran it');
  });

  it('never calls the agent’s loop yours', () => {
    expect(loopState(loop())).toEqual({ text: 'Solved', tone: 'solved' });
    expect(loopState(loop({ your_attempts: 0 }))).toEqual({ text: 'Solved by the agent alone', tone: 'agent' });
    expect(loopState(loop({ solved: false, active: true }))).toEqual({ text: 'In progress', tone: 'open' });
    expect(loopFacts(loop(), duration)).toEqual(['6m of your time', '2 attempts, 1 yours']);
  });

  it('sums up a week, and a day without a total that could count twice', () => {
    const week = [loop(), loop({ solved: false }), loop({ your_attempts: 0 })];
    expect(loopSummary(week, 360)).toBe(
      '6m of your time on problems you worked · 1 solved with you · 1 still open · 1 without an attempt of yours',
    );
    expect(loopSummary(week, null)).toBe('1 solved with you · 1 still open · 1 without an attempt of yours');
    expect(loopSummary([], 0)).toContain('shows up here');
  });
});
