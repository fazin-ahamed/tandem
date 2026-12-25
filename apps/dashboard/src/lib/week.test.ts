// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from 'vitest';
import { creditBreakdown, summarise } from './overview.ts';
import { period, ymd, recentEdges, selection, selectionQuery, streak } from './week.ts';

describe('recent weeks', () => {
  it('gives one ascending edge per day plus the closing Monday', () => {
    const edges = recentEdges(8, new Date(2026, 11, 5, 15));
    expect(edges).toHaveLength(57);
    expect(edges.every((e, i) => i === 0 || e > edges[i - 1])).toBe(true);
    expect(edges[0].getDay()).toBe(1);
    expect(edges[56]).toEqual(new Date(2026, 11, 7));
  });
});

describe('streak', () => {
  it('counts the days in a row up to today, and waits for a today that has nothing yet', () => {
    expect(streak([5, 0, 5, 5, 5, 0, 0], 4)).toBe(3);
    expect(streak([5, 0, 5, 5, 0, 0, 0], 4)).toBe(2);
    expect(streak([0, 0, 0], 2)).toBe(0);
    expect(streak([1, 1], 1)).toBe(2);
  });
});

describe('the week an address names', () => {
  const now = new Date(2026, 11, 9, 15);

  it('round-trips a week and a day', () => {
    for (const chosen of [{ week: 0, day: -1 }, { week: 3, day: -1 }, { week: 0, day: 2 }, { week: 40, day: 6 }]) {
      expect(selection(new URLSearchParams(selectionQuery(chosen, now)), now)).toEqual(chosen);
    }
  });

  it('falls back to this week on anything it cannot show', () => {
    for (const query of ['?week=2027-06-01', '?day=2026-13-40', '?week=yesterday', '?day=']) {
      expect(selection(new URLSearchParams(query), now)).toEqual({ week: 0, day: -1 });
    }
  });
});

it('uses inclusive calendar days and a final local midnight for each range', () => {
  const read = (query: string) => period(new URLSearchParams('range=' + query), '2026-02-28T12:00:00', new Date(2026, 2, 10, 12))?.dates.map(ymd);
  expect(read('today')).toEqual(['2026-03-10', '2026-03-11']);
  expect(read('yesterday')).toEqual(['2026-03-09', '2026-03-10']);
  for (const days of [7, 30, 90]) expect(read(String(days))).toHaveLength(days + 1);
  expect(read('all')?.[0]).toBe('2026-02-28');
  expect(read('custom&from=2026-03-08&to=2026-03-09')).toEqual(['2026-03-08','2026-03-09','2026-03-10']);
  expect(read('custom&from=2026-02-30&to=2026-03-08')).toBeUndefined();
  expect(read('custom&from=2026-03-09&to=2026-03-08')).toBeUndefined();
  expect(read('custom&from=2026-03-09&to=2026-03-11')).toBeUndefined();
});

it('never reconstructs an account clock from parallel project rows', () => {
  const rows = ['a', 'b'].map(project_id => ({ day: 0, project_id, seconds: 0, direct_seconds: 0, inferred_seconds: 0, with_agent_seconds: 0, agent_alone_seconds: 60 }));
  const clock = { human_supported_ms: 0, agent_wall_ms: 60000, overlap_ms: 0, combined_activity_ms: 60000 };
  expect(summarise(rows, [], 1).days[0].alone).toBeNull();
  expect(summarise(rows, [], 1, [clock]).days[0].alone).toBe(60);
  expect(creditBreakdown([{ ...clock, credit_by_reason_ms: { TASK_REFLECTION: 501, CHECK_ITERATION: 499 } }]))
    .toEqual([['Task reflection', 501], ['Checked follow-up', 499]]);
});

it('sums private delegated milliseconds separately within the selected days', () => {
  const row = { day: 0, project_id: 'a', seconds: 20, direct_seconds: 20, inferred_seconds: 0, with_agent_seconds: 0, agent_alone_seconds: 80 };
  const { days } = summarise([row, { ...row, delegated_ms: 900 }, { ...row, project_id: 'b', delegated_ms: 700 }, { ...row, day: -1, delegated_ms: 9000 }], [], 7);
  expect(days[0].counted).toBe(60);
  expect(days[0].delegatedMs).toBe(1600);
  expect(days[1].delegatedMs).toBe(0);
});

it('keeps subsecond human work across projects until the total is displayed', () => {
  const row = { day: 0, project_id: 'a', seconds: 0, counted_ms: 750, direct_seconds: 0, inferred_seconds: 0, with_agent_seconds: 0, agent_alone_seconds: 0 };
  const { days } = summarise([row, { ...row, project_id: 'b' }], []);
  expect(days[0].counted).toBe(1.5);
});

it('keeps parallel project runtimes separate from the one account clock', () => {
  const row = { day: 0, project_id: 'a', seconds: 1, direct_seconds: 0, inferred_seconds: 1, inferred_ms: 1400, with_agent_seconds: 0, with_agent_ms: 600, agent_alone_seconds: 8 };
  const rows = [row, { ...row, project_id: 'b' }];
  const clock = { human_supported_ms: 4000, agent_wall_ms: 10000, overlap_ms: 3500, combined_activity_ms: 10500 };
  expect(summarise(rows, [], 1, [clock]).days[0]).toMatchObject({ alone: 6.5, withAgent: 1.2, inferred: 2.8 });
  expect(summarise(rows, [], 1, [{ ...clock, overlap_ms: 10000 }]).days[0].alone).toBe(0);
  expect(summarise(rows, [], 1).days[0].alone).toBeNull();
});

it('accounts for retained estimates and groups new reasons without losing time', () => {
  const clock = { human_supported_ms: 1234, agent_wall_ms: 0, overlap_ms: 0, combined_activity_ms: 1234 };
  const day = { ...clock, credit_by_reason_ms: { PRIOR_ESTIMATE: 1000, BOUNDED_READ: 200, NEW: 30, WORK: 4 } };
  expect(creditBreakdown([day, day])).toEqual([
    ['Estimates kept from earlier rules', 2000], ['Estimated reply review', 400], ['Other project work', 68],
  ]);
  expect(creditBreakdown([day, clock])).toEqual([]);
});
