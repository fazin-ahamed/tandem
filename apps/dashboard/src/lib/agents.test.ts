// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from 'vitest';
import { agentRows, material } from './agents.ts';
import type { Schemas } from './api/client.ts';

const part = (value: string | null, seconds: number, state = 'reported') => ({ state, value, seconds });

function breakdown(ran: Schemas['Part'][], counted: Schemas['Part'][]): Schemas['Breakdown'] {
  return {
    agent: { total_seconds: ran.reduce((a, p) => a + p.seconds, 0), dimensions: [{ name: 'harness', parts: ran }] },
    counted: [{ name: 'harness', parts: counted }],
    from: '',
    to: '',
    policy_id: 'strict-v1',
    revision: '1',
    produced: { detail_expired: false, runs_ended: 0, runs_with_tokens: 0 },
  };
}

describe('agentRows', () => {
  it('pairs each agent runtime with the counted time it shared, largest first', () => {
    const rows = agentRows(
      breakdown([part('codex', 3600), part('claude-code', 7200), part(null, 50, 'not_reported')], [part('claude-code', 5400), part(null, 900, 'not_reported')]),
      [{ source_id: 'claude-code', last_at: '2026-12-19T10:00:00Z' }],
    );
    expect(rows.map((r) => [r.id, r.ran, r.withYou, r.share])).toEqual([
      ['claude-code', 7200, 5400, 0.75],
      ['codex', 3600, 0, 0],
    ]);
    expect(rows[0]).toMatchObject({ name: 'Claude Code', material: 'claude', lastAt: '2026-12-19T10:00:00Z' });
    expect(rows[1].lastAt).toBeNull();
  });

  it('never claims more than all of an agent run, and has no share for an agent that did not run', () => {
    const rows = agentRows(breakdown([part('cursor', 100)], [part('cursor', 160), part('gemini-cli', 60)]));
    expect(rows.find((r) => r.id === 'cursor')?.share).toBe(1);
    expect(rows.find((r) => r.id === 'gemini-cli')?.share).toBeNull();
  });

  it('gives unknown agents the plain look', () => {
    expect(material('qoder')).toBe('plain');
    expect(material('gemini')).toBe('gemini');
  });
});
