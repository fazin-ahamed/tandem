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
  it('distinguishes standard access, approval for extra fields, and an actual read', () => {
    expect(requestBadge({ status: 'ready', extra: [] }).label).toBe('Standard evidence');
    expect(requestBadge({ status: 'ready', extra: ['devices'], approved_until: '2027-01-01T00:00:00Z' }, Date.parse('2026-12-31')).label).toBe('Extra details approved');
    expect(requestBadge({ status: 'ready', extra: ['devices'], approved_until: '2027-01-01T00:00:00Z' }, Date.parse('2027-01-01')).label).toBe('Extra access expired');
    expect(requestBadge({ status: 'ready', extra: ['devices'] }).label).toBe('Status unavailable');
    expect(requestBadge({ status: 'awaiting_owner', extra: ['devices'] }).hint).toContain('small sample of time intervals');
    expect(requestBadge({ status: 'denied', extra: [] }).hint).toContain('Earlier copies are not erased');
    expect(requestBadge({ status: 'expired', extra: [] }).label).toBe('Extra access expired');
    expect(requestBadge({ status: 'something.new', extra: [] }).label).toBe('Status unavailable');
  });

  it('says what is being asked for, from the closed lists only', () => {
    expect(extraLabel([])).toBe('');
    expect(extraLabel(['intervals', 'devices'])).toBe('every stretch of time that counted, which of your computers reported');
    expect(extraLabel(['prompts'])).toBe('more detail');
    expect(purposeLabel('dispute')).toBe('is checking a figure you or it disputed');
    expect(purposeLabel('curiosity')).toBe('wants to see a figure it pinned');
  });

  it('states the figure and that a null figure is no figure, not zero', () => {
    expect(requestLine(base)).toBe('1h 0m, status supported. No extra details requested.');
    expect(requestLine({ ...base, extra: ['findings'] })).toContain('It asks for what the ledger found unusual.');
    const none = { ...base, summary: { ...base.summary, total_seconds: null } };
    expect(requestLine(none)).toContain('no usable figure');
    expect(requestLine(none)).not.toContain('0h');
  });
});

it('shows the exact fixed question and no promise of a sample', () => {
  const r = { ...base, purpose: 'verification', extra: ['answer'], required_direct_ms: 60201 };
  expect(requestLine(r)).toContain('60.201 seconds');
  expect(requestBadge(r).hint).toContain('unresolved');
  expect(requestBadge(r).hint).not.toContain('sample');
  expect(requestBadge({ ...r, status: 'denied' }).label).toBe('Not shared');
  expect(requestBadge({ ...r, status: 'ready', approved_until: '2000-01-01T00:00:00Z' }).label).toBe('Not shared');
});
