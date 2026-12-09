// SPDX-License-Identifier: AGPL-3.0-only
// Optional research help with made-up examples. Nothing here reads the member's own activity.
import { api, unwrap, type Schemas } from './api/client.ts';
import { keys } from './queries.ts';

export type Scenario = Schemas['Scenario'];
export type Answer = Schemas['Answer'];

/** In the order shown. None is chosen to begin with. */
export const ANSWERS: [Answer, string][] = [
  ['human', 'Meaningful human work'],
  ['delegated', 'Meaningful delegated work'],
  ['both', 'Both'],
  ['insufficient', 'Not enough to tell'],
  ['neither', 'Neither'],
  ['not_sure', 'Not sure'],
];

export const preferences = () => ({
  queryKey: keys.research,
  queryFn: () => unwrap(api.GET('/api/v1/me/research-preferences')),
});

/** The examples still to ask about: not answered before, and not skipped just now. */
export function remaining(all: Scenario[], answered: readonly string[], skipped: ReadonlySet<string>): Scenario[] {
  const done = new Set(answered);
  return all.filter((s) => !done.has(`${s.id}@${s.version}`) && !skipped.has(s.id));
}

/** Exactly what leaves the browser for one answer. */
export const contribution = (scenario: Scenario, response: Answer): Schemas['Contribution'] => ({
  scenario_id: scenario.id,
  scenario_version: scenario.version,
  response,
  schema_version: 1,
});
