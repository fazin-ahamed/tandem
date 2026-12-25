// SPDX-License-Identifier: AGPL-3.0-only
// How a problem loop is put into words, as the recorder's dashboard does it.
import type { Schemas } from '#lib/api/client.ts';
import { duration } from '#lib/format.ts';

type Loop = Schemas['ProblemLoop'];
type Run = Loop['runs'][number];

/** A run's changes are what happened since the run before it. */
export function runStory(run: Run, first: boolean): string {
  const result = { fail: 'Failed', pass: 'Passed', ran: 'Ran, result unknown' }[run.result];
  const by = { you: 'run attributed to you', agent: 'the agent ran it', unclear: 'unclear who ran it' }[run.by];
  if (first) return `${result} first, ${by}`;
  const changes = [
    run.edits > 0 && 'reported hand edits',
    run.prompts > 0 && (run.prompts === 1 ? 'your prompt' : `${run.prompts} of your prompts`),
    run.agent && 'agent work',
  ].filter(Boolean);
  const observed = changes.length
    ? `Seen since the last run: ${changes.join(' and ')}`
    : 'No change observed since the last run';
  return `${result}, ${by}. ${observed}`;
}

export function loopState(loop: Loop): { text: string; tone: 'solved' | 'open' } {
  const state = loop.solved ? 'Check passed' : loop.active ? 'Awaiting another check' : 'No recorded pass';
  const evidence = !loop.your_attempts && loop.attempts ? ' · no human attempt observed' : '';
  return { text: state + evidence, tone: loop.solved ? 'solved' : 'open' };
}

export function loopFacts(loop: Loop, duration: (seconds: number) => string): string[] {
  return [
    loop.your_ms > 0 && `${duration(loop.your_ms / 1000)} counted during these checks`,
    loop.agent_alone_ms > 0 && `${duration(loop.agent_alone_ms / 1000)} of agent activity without observed human overlap`,
    `${loop.attempts} ${loop.attempts === 1 ? 'attempt' : 'attempts'}, ${loop.your_attempts} with human activity observed`,
  ].filter((fact) => typeof fact === 'string');
}

/** `seconds` counts overlapping problems once. It is null when the list is narrowed to one day. */
export function loopSummary(loops: Loop[], seconds: number | null): string {
  if (!loops.length) return 'No check loops to show for this period. A loop starts with a recorded failure. Checks with an unknown result can’t start one, even if you spent time debugging.';
  const passed = loops.filter((loop) => loop.solved).length;
  const without = loops.filter((loop) => !loop.your_attempts).length;
  return [
    seconds !== null && `${duration(seconds)} counted during loops with human activity observed`,
    `${passed} passed`,
    `${loops.length - passed} unresolved`,
    without > 0 && `${without} with no human attempt observed`,
  ]
    .filter(Boolean)
    .join(' · ');
}
