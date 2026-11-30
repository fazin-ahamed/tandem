// SPDX-License-Identifier: AGPL-3.0-only
// How a problem loop is put into words, as the recorder's dashboard does it.
import type { Schemas } from '#lib/api/client.ts';
import { duration } from '#lib/format.ts';

type Loop = Schemas['ProblemLoop'];
type Run = Loop['runs'][number];

/** A run's changes are what happened since the run before it. */
export function runStory(run: Run, first: boolean): string {
  const result = { fail: 'Failed', pass: 'Passed', ran: 'Ran, result unknown' }[run.result];
  const by = { you: 'you ran it', agent: 'the agent ran it', unclear: 'unclear who ran it' }[run.by];
  if (first) return `${result} first, ${by}`;
  const changes = [
    run.edits > 0 && 'your hand edits',
    run.prompts > 0 && (run.prompts === 1 ? 'your prompt' : `${run.prompts} of your prompts`),
    run.agent && 'agent work',
  ].filter(Boolean);
  return `${result} after ${changes.join(' and ') || 'no change'}, ${by}`;
}

export function loopState(loop: Loop): { text: string; tone: 'solved' | 'open' | 'agent' } {
  const state = loop.solved ? 'Solved' : loop.active ? 'In progress' : 'Left open';
  if (!loop.your_attempts && loop.attempts) return { text: `${state} by the agent alone`, tone: 'agent' };
  return { text: state, tone: loop.solved ? 'solved' : 'open' };
}

export function loopFacts(loop: Loop, duration: (seconds: number) => string): string[] {
  return [
    loop.your_ms > 0 && `${duration(loop.your_ms / 1000)} of your time`,
    loop.agent_alone_ms > 0 && `${duration(loop.agent_alone_ms / 1000)} agent alone`,
    `${loop.attempts} ${loop.attempts === 1 ? 'attempt' : 'attempts'}, ${loop.your_attempts} yours`,
  ].filter((fact) => typeof fact === 'string');
}

/** `seconds` counts overlapping problems once. It is null when the list is narrowed to one day. */
export function loopSummary(loops: Loop[], seconds: number | null): string {
  if (!loops.length) return 'When a test, build or lint check fails, the way you work it through shows up here.';
  const yours = loops.filter((loop) => loop.your_attempts > 0);
  const without = loops.length - yours.length;
  return [
    seconds !== null && `${duration(seconds)} of your time on problems you worked`,
    `${yours.filter((loop) => loop.solved).length} solved with you`,
    `${yours.filter((loop) => !loop.solved).length} still open`,
    without > 0 && `${without} without an attempt of yours`,
  ]
    .filter(Boolean)
    .join(' · ');
}
