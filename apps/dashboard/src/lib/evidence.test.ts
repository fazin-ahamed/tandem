// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from 'vitest';
import { extraLabel, purposeLabel, requestBadge, requestLine, type EvidenceRequest } from './evidence.ts';

const base: EvidenceRequest = {
  id: '1',
  app_name: 'Orchard',
  purpose: 'audit',
  extra: [],
  status: 'awaiting_owner',
  created_at: '2026-12-01T10:00:00Z',
  summary: { total_seconds: 3600, status: 'supported', revision: 'rev_12', from: '2026-11-30T00:00:00Z' },
};

describe('evidence request wording', () => {
  it('names each status the server can send, and stays quiet about an unknown one', () => {
    expect(requestBadge('awaiting_owner').label).toBe('Waiting for you');
    expect(requestBadge('ready').label).toBe('Approved');
    expect(requestBadge('denied').label).toBe('Denied');
    expect(requestBadge('expired').label).toBe('Run out');
    expect(requestBadge('something.new').label).toBe('Open');
  });

  it('says what is being asked for, from the closed lists only', () => {
    expect(extraLabel([])).toBe('');
    expect(extraLabel(['intervals', 'devices'])).toBe('every stretch of time that counted, which of your computers reported');
    expect(extraLabel(['prompts'])).toBe('more detail');
    expect(purposeLabel('dispute')).toBe('is checking a figure you or it disputed');
    expect(purposeLabel('curiosity')).toBe('wants to see a figure it pinned');
  });

  it('states the figure and that a null figure is no figure, not zero', () => {
    expect(requestLine(base)).toBe('1h 0m, status supported. It asks for nothing beyond that.');
    expect(requestLine({ ...base, extra: ['findings'] })).toContain('It asks for what the ledger found unusual.');
    const none = { ...base, summary: { ...base.summary, total_seconds: null } };
    expect(requestLine(none)).toContain('no usable figure');
    expect(requestLine(none)).not.toContain('0h');
  });
});
