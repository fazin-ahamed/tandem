// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from 'vitest';
import { dimensionTitle, isMissing, partLabel, producedRows } from './breakdown.ts';

describe('breakdown wording', () => {
  it('says what a missing part is, and never invents a value', () => {
    expect(partLabel({ state: 'reported', value: 'Rust', seconds: 60 })).toBe('Rust');
    expect(partLabel({ state: 'not_reported', value: null, seconds: 60 })).toBe('Not reported');
    expect(partLabel({ state: 'detail_expired', value: null, seconds: 60 })).toBe('Detail no longer kept');
    expect(isMissing({ state: 'not_reported', value: null, seconds: 1 })).toBe(true);
    expect(isMissing({ state: 'reported', value: 'vscode', seconds: 1 })).toBe(false);
  });

  it('titles each dimension', () => {
    expect(dimensionTitle('os')).toBe('Operating system');
    expect(dimensionTitle('harness')).toBe('Agent');
  });
});

describe('agent output', () => {
  it('shows unreported figures as unreported and says when only some runs counted', () => {
    const rows = producedRows({
      agent_lines_added: 0, agent_lines_removed: null, input_tokens: 12_300, output_tokens: null,
      runs_ended: 3, runs_with_tokens: 1, detail_expired: false,
    });
    expect(rows.map((r) => r.value)).toEqual(['0', 'Not reported', '12.3K from 1 of 3 runs', 'Not reported']);
  });
});
