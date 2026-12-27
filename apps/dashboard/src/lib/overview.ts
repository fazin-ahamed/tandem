// SPDX-License-Identifier: AGPL-3.0-only
// Turns the API's per-day, per-project rows into what the week page draws.
import type { Schemas } from './api/client.ts';

export type DayTotals = { counted: number; withAgent: number; alone: number | null };
export type ProjectWeek = { id: string; name: string; tone: number; counted: number[]; withAgent: number[]; alone: number[] };

// Older servers provide only whole seconds for each row.
export function countedSeconds(row: Schemas['ProjectDay']) {
  return (row.counted_ms ?? row.seconds * 1000) / 1000;
}

export function withAgentSeconds(row: Schemas['ProjectDay']) {
  return (row.with_agent_ms ?? row.with_agent_seconds * 1000) / 1000;
}

export function summarise(rows: Schemas['ProjectDay'][], projects: Schemas['Project'][], length = 7, activity?: Schemas['DayActivity'][]) {
  const days: (DayTotals & { direct: number; inferred: number; delegatedMs: number })[] = Array.from({ length }, (_, i) => ({
    counted: 0,
    withAgent: 0,
    alone: activity?.[i] ? (activity[i].agent_wall_ms - activity[i].overlap_ms) / 1000 : null,
    direct: 0,
    inferred: 0,
    delegatedMs: 0,
  }));
  const blank = () => ({ counted: Array<number>(length).fill(0), withAgent: Array<number>(length).fill(0), alone: Array<number>(length).fill(0) });
  const byProject = new Map<string, Pick<ProjectWeek, 'counted' | 'withAgent' | 'alone'>>();
  for (const row of rows) {
    const day = days[row.day];
    if (!day) continue;
    day.counted += countedSeconds(row);
    day.withAgent += withAgentSeconds(row);
    day.direct += row.direct_seconds;
    day.inferred += (row.inferred_ms ?? row.inferred_seconds * 1000) / 1000;
    day.delegatedMs += row.delegated_ms ?? 0;
    let entry = byProject.get(row.project_id);
    if (!entry) byProject.set(row.project_id, (entry = blank()));
    entry.counted[row.day] += countedSeconds(row);
    entry.withAgent[row.day] += withAgentSeconds(row);
    entry.alone[row.day] += row.agent_alone_seconds;
  }
  const total = (values: number[]) => values.reduce((a, b) => a + b, 0);
  // Colours follow the project's place in the full list, so a project keeps its colour from week to week.
  const week: ProjectWeek[] = projects
    .map((p, i) => ({ id: p.id, name: p.name, tone: i % 5, ...(byProject.get(p.id) ?? blank()) }))
    .filter((row, i) => !projects[i].archived || total(row.counted) + total(row.alone) > 0)
    .sort((a, b) => total(b.counted) - total(a.counted) || total(b.alone) - total(a.alone) || a.name.localeCompare(b.name));
  return { days, projects: week };
}

export const reasonNames = new Map([
  ['HUMAN_PROMPT_COMPOSE', 'Writing prompts'],
  ['BOUNDED_READ', 'Estimated reply review'],
  ['TASK_REFLECTION', 'Task reflection'],
  ['CHECK_ITERATION', 'Checked follow-up'],
  ['HUMAN_EDIT', 'Editing'],
  ['HUMAN_PREVIEW', 'Checking a preview'],
  ['HUMAN_TEST', 'Testing and builds'],
  ['HUMAN_TERMINAL', 'Terminal work'],
  ['RESEARCH_LINKED', 'Project research'],
  ['TWO_SIDED_BRIDGE', 'Short gaps between actions'],
  ['PRIOR_ESTIMATE', 'Estimates kept from earlier rules'],
  ['LEGACY_HEARTBEAT', 'Editor estimates'],
]);

/** Every credited millisecond belongs to one reason, even on a mixed-version rollout. */
export function creditBreakdown(days: Schemas['DayActivity'][]) {
  const amounts = new Map<string, number>();
  for (const day of days) {
    if (!day.credit_by_reason_ms) return [];
    for (const [reason, ms] of Object.entries(day.credit_by_reason_ms)) {
      if (ms <= 0) continue;
      const label = reasonNames.get(reason) ?? 'Other project work';
      amounts.set(label, (amounts.get(label) ?? 0) + ms);
    }
  }
  return [...amounts].sort((a, b) => b[1] - a[1]);
}
