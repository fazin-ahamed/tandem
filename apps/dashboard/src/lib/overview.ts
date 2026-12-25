// SPDX-License-Identifier: AGPL-3.0-only
// Turns the API's per-day, per-project rows into what the week page draws.
import type { Schemas } from './api/client.ts';

export type DayTotals = { counted: number; withAgent: number; alone: number };
export type ProjectWeek = { id: string; name: string; tone: number; counted: number[]; withAgent: number[]; alone: number[] };

// Older servers provide only whole seconds for each row.
export function countedSeconds(row: Schemas['ProjectDay']) {
  return (row.counted_ms ?? row.seconds * 1000) / 1000;
}

export function summarise(rows: Schemas['ProjectDay'][], projects: Schemas['Project'][], length = 7) {
  const days: (DayTotals & { direct: number; inferred: number; delegatedMs: number })[] = Array.from({ length }, () => ({
    counted: 0,
    withAgent: 0,
    alone: 0,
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
    day.withAgent += row.with_agent_seconds;
    day.alone += row.agent_alone_seconds;
    day.direct += row.direct_seconds;
    day.inferred += row.inferred_seconds;
    day.delegatedMs += row.delegated_ms ?? 0;
    let entry = byProject.get(row.project_id);
    if (!entry) byProject.set(row.project_id, (entry = blank()));
    entry.counted[row.day] += countedSeconds(row);
    entry.withAgent[row.day] += row.with_agent_seconds;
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
