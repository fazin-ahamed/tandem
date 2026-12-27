// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from 'vitest';
import { hourly, agentName, cells, dur, markOf, parseReport, place, recentAgentReport, span, status, stripWindow, synced, ticks } from './widget.ts';

const H = 3_600_000;
const M = 60_000;
// A local midnight, so hour labels read the same in any time zone.
const day0 = new Date(2026, 11, 19).getTime();
const day = { start_ms: day0, end_ms: day0 + 24 * H, counted_ms: 0, with_agent_ms: 0, you_ms: 0, agent_alone_ms: 0 };

describe('figures', () => {
  it('reads like the design', () => {
    expect(dur(22 * M + 30_000)).toBe('22 min');
    expect(dur(4 * H + 5 * M)).toBe('4h 05m');
    expect(span(30 * M)).toBe('30 min');
    expect(span(H)).toBe('1 hour');
    expect(span(2 * H)).toBe('2 hours');
    expect(agentName('claude-code')).toBe('Claude Code');
    expect(markOf('gemini')).toBe('gemini');
    expect(markOf('amp')).toBeNull();
  });
});

describe('recent agent reports', () => {
  it('names the reporting source without claiming it is working on this project', () => {
    expect(recentAgentReport('claude-code')).toEqual({
      visible: 'Claude Code reported recently on this computer',
      accessible: 'Claude Code reported activity on this computer within the last five minutes. An active run on this project is not confirmed.',
    });
    expect(recentAgentReport('custom-tool')?.visible).toBe('custom-tool reported recently on this computer');
    expect(recentAgentReport(null)).toBeNull();
  });
});

describe('the day strip', () => {
  it('shows 9 to 21 on an ordinary day, and widens for early work', () => {
    const plain = stripWindow({ day, segments: [], now_ms: day0 + 15 * H });
    expect(plain).toEqual([day0 + 9 * H, day0 + 21 * H]);
    expect(ticks(plain)).toEqual(['9', '12', '15', '18', '21']);
    const early = stripWindow({ day, segments: [{ start_ms: day0 + 6 * H + 20 * M, end_ms: day0 + 7 * H, kind: 'you' }], now_ms: day0 + 15 * H });
    expect(early).toEqual([day0 + 6 * H, day0 + 18 * H]);
    const late = stripWindow({ day, segments: [], now_ms: day0 + 23 * H + 30 * M });
    expect(late[1]).toBe(day0 + 24 * H);
    expect(late[1] - late[0]).toBe(24 * H);
  });

  it('fills a cell once a third of it counted, and marks pauses, held work and the time to come', () => {
    const window: [number, number] = [day0 + 9 * H, day0 + 21 * H];
    const lanes = cells(
      {
        segments: [
          { start_ms: day0 + 9 * H, end_ms: day0 + 9 * H + 10 * M, kind: 'you' },
          { start_ms: day0 + 9 * H + 30 * M, end_ms: day0 + 9 * H + 35 * M, kind: 'with_agent' },
          { start_ms: day0 + 10 * H, end_ms: day0 + 10 * H + 30 * M, kind: 'with_agent' },
          { start_ms: day0 + 10 * H + 30 * M, end_ms: day0 + 11 * H, kind: 'agent_alone' },
        ],
        now_ms: day0 + 13 * H,
        paused: { since_ms: day0 + 12 * H, until_ms: null },
        held: { from_ms: day0 + 12 * H + 10 * M, to_ms: day0 + 12 * H + 20 * M, counted_ms: 10 * M, project: 'tandem', agent: null },
      },
      window,
    );
    expect(lanes.you.slice(0, 4)).toEqual(['you', '', 'you', '']);
    expect(lanes.agent.slice(0, 4)).toEqual(['', '', 'ag', '']);
    // 12:00 to 12:30 holds the found work; the agent lane has none, so it shows the pause.
    expect(lanes.you[6]).toBe('found');
    expect(lanes.agent[6]).toBe('paused');
    expect(lanes.you[7]).toBe('paused');
    expect(lanes.you[8]).toBe('later');
  });
});

it('splits work across hours without counting unattended runs as collaboration', () => {
  const hours = hourly({ day: { ...day, end_ms: day0 + 25 * H }, segments: [
    { start_ms: day0 + 45 * M, end_ms: day0 + 70 * M, kind: 'with_agent' },
    { start_ms: day0 + 70 * M, end_ms: day0 + 80 * M, kind: 'agent_alone' },
  ] });
  expect(hours).toHaveLength(25);
  expect(hours[0].with_agent).toBe(15 * M);
  expect(hours[1]).toMatchObject({ with_agent: 10 * M, agent_alone: 10 * M, you: 0 });
});

describe('the desktop window', () => {
  it('names what the recorder is doing and when it last sent', () => {
    const quiet = { paused: null, problem: null, current: null };
    expect(status(quiet).label).toBe('Waiting');
    expect(status({ ...quiet, problem: 'offline', paused: { since_ms: null, until_ms: null } }).label).toBe('Paused');
    expect(synced({ paired: true, problem: null, sent_ms: day0, now_ms: day0 + 2 * M })).toBe('Synced 2 min ago');
    expect(synced({ paired: false, problem: null, sent_ms: null, now_ms: day0 })).toBe('Not paired');
  });

  it('places a stretch inside the strip and drops one outside it', () => {
    const window: [number, number] = [day0 + 9 * H, day0 + 21 * H];
    expect(place(day0 + 6 * H, day0 + 12 * H, window)).toEqual({ left: 0, width: 25 });
    expect(place(day0 + 6 * H, day0 + 9 * H, window)).toBeNull();
  });

  it('lays out the connection report and keeps lines it does not know', () => {
    const report = parseReport(
      'Tandem doctor\n\n  recorder   running\n  device key kept in the system keychain\n  something new here\n\n' +
        `  ${'Claude Code'.padEnd(40)} ${'auto-connected'.padEnd(14)} last report 2 min ago\n` +
        `  ${'Codex'.padEnd(40)} ${'not connected'.padEnd(14)} no reports yet\n`,
    );
    expect(report.facts).toEqual([
      { key: 'recorder', value: 'running' },
      { key: 'device key', value: 'kept in the system keychain' },
    ]);
    expect(report.tools).toEqual([
      { name: 'Claude Code', connected: true, detail: 'last report 2 min ago' },
      { name: 'Codex', connected: false, detail: 'no reports yet' },
    ]);
    expect(report.notes).toEqual(['something new here']);
  });
});

it('unions parallel agents and keeps actual credit across hour boundaries', () => {
  const run = {start_ms:day0,end_ms:day0+2*H,kind:'agent_alone' as const};
  const result=hourly({day,segments:[run,{...run},{...run,kind:'you',end_ms:day0+H,weight_ppm:500000}]});
  expect(result[0]).toMatchObject({with_agent:H/2,agent_alone:0,you:0});
  expect(result[1].agent_alone).toBe(H);
});
