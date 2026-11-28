// SPDX-License-Identifier: AGPL-3.0-only
(function attachPlyModel(root, factory) {
  const api = factory();
  if (typeof module === 'object' && module.exports) module.exports = api;
  else root.PlyModel = api;
}(typeof globalThis !== 'undefined' ? globalThis : this, function createPlyModel() {
  'use strict';

  const MODEL_VERSION = 'phase0-deterministic-v0';
  const STATES = new Set(['solid', 'checker', 'outline', 'off']);
  const LABEL_STATES = new Set(['engaged', 'not_engaged', 'unseen']);
  const STRUGGLES = new Set(['', 'S1', 'S2', 'S3', 'S4', 'S5']);
  const PRIVATE_KEYS = new Set([
    'keyidentity', 'keycontent', 'typedtext', 'sourcecode', 'prompt', 'prompttext',
    'response', 'responsetext', 'modelresponse', 'screenshot', 'screenshots', 'webcam',
    'clipboard', 'clipboardcontents', 'windowtitle', 'windowtitles', 'url', 'urls',
    'screenrecording', 'recording', 'keypress', 'keystroke', 'keytimings', 'keystrokedynamics',
  ]);

  function object(value) {
    return value !== null && typeof value === 'object' && !Array.isArray(value);
  }

  function number(value, name) {
    if (typeof value !== 'number' || !Number.isFinite(value)) {
      throw new Error(`${name} must be a finite number`);
    }
    return value;
  }

  function assertNoPrivateContent(value) {
    if (Array.isArray(value)) {
      value.forEach(assertNoPrivateContent);
      return;
    }
    if (!object(value)) return;
    for (const [key, child] of Object.entries(value)) {
      const normalized = key.toLowerCase().replace(/[^a-z]/g, '');
      if (PRIVATE_KEYS.has(normalized)) throw new Error(`private content field is not allowed: ${key}`);
      assertNoPrivateContent(child);
    }
  }

  function receiptRange(receipt) {
    if (!object(receipt)) throw new Error('receipt must be an object');
    const start = number(receipt.start, 'receipt start');
    const end = number(receipt.end, 'receipt end');
    if (start < 0) throw new Error('receipt start cannot be negative');
    if (end < start) throw new Error('receipt ends before it starts');
    if (end === start) throw new Error('receipt must have positive duration');
    if (!STATES.has(receipt.state)) throw new Error(`unknown receipt state: ${receipt.state}`);
    if (!Array.isArray(receipt.families) || receipt.families.some(family => typeof family !== 'string' || !family)) {
      throw new Error('receipt families must be non-empty strings');
    }
    return end - start;
  }

  function validateSession(session) {
    assertNoPrivateContent(session);
    if (!object(session)) throw new Error('session must be an object');
    if (session.schema_version !== 1) throw new Error('unsupported session schema');
    for (const key of ['session_id', 'participant_id', 'provenance']) {
      if (typeof session[key] !== 'string' || !session[key]) throw new Error(`${key} is required`);
    }
    if (!['synthetic', 'consented_d1'].includes(session.provenance)) {
      throw new Error('provenance must be synthetic or consented_d1');
    }
    const duration = number(session.duration_seconds, 'duration_seconds');
    if (duration <= 0) throw new Error('duration_seconds must be positive');
    if (!object(session.strata)) throw new Error('strata must be an object');
    for (const key of ['heartbeats', 'kairos_events', 'annotations', 'receipts', 'cruxes', 'audit_log']) {
      if (key in session && !Array.isArray(session[key])) throw new Error(`${key} must be an array`);
    }
    let previousEnd = 0;
    for (const receipt of session.receipts || []) {
      receiptRange(receipt);
      if (receipt.start < previousEnd) throw new Error('receipt windows must not overlap');
      if (receipt.end > duration) throw new Error('receipt exceeds the session duration');
      previousEnd = receipt.end;
    }
    return session;
  }

  function totals(receipts) {
    if (!Array.isArray(receipts)) throw new Error('receipts must be an array');
    const result = { tracked: 0, engaged: 0, verified: 0, agent: 0, unseen: 0, contradictions: 0 };
    for (const receipt of receipts) {
      const duration = receiptRange(receipt);
      const independentFamilies = new Set(receipt.families).size;
      result.tracked += duration;
      if (receipt.state === 'solid' || receipt.state === 'checker') result.engaged += duration;
      if (receipt.state === 'solid' && independentFamilies >= 2 && !receipt.flag && receipt.invariant === 'pass') {
        result.verified += duration;
      }
      if (receipt.state === 'outline') result.agent += duration;
      if (receipt.state === 'checker') result.unseen += duration;
      if (receipt.flag) result.contradictions += duration;
    }
    return result;
  }

  function verifyEvidence(receipts) {
    const issues = [];
    receipts.forEach((receipt, index) => {
      receiptRange(receipt);
      const at = `${receipt.start} to ${receipt.end}`;
      if (receipt.state === 'solid' && new Set(receipt.families).size < 2) {
        issues.push(`Window ${at} needs two independent evidence families.`);
      }
      if (receipt.flag) {
        issues.push(`Window ${at} has a contradiction: these records disagree.`);
      } else if (receipt.state === 'solid' && receipt.invariant && receipt.invariant !== 'pass') {
        issues.push(`Window ${at} has not passed its invariant checks.`);
      }
      if (!Number.isInteger(index)) issues.push('Invalid receipt index.');
    });
    return { ok: issues.length === 0, issues };
  }

  function replayReceipts(receipts, expected) {
    if (!object(expected)) throw new Error('expected totals must be an object');
    const actual = totals(receipts);
    const differences = [];
    for (const [key, value] of Object.entries(expected)) {
      if (!(key in actual)) continue;
      number(value, `expected ${key}`);
      if (actual[key] !== value) differences.push(`${key}: expected ${value}, replayed ${actual[key]}`);
    }
    return { ok: differences.length === 0, actual, differences };
  }

  function hashText(text) {
    let hash = 0x811c9dc5;
    for (let index = 0; index < text.length; index += 1) {
      hash ^= text.charCodeAt(index);
      hash = Math.imul(hash, 0x01000193);
    }
    return (hash >>> 0).toString(16).padStart(8, '0');
  }

  function buildAuditRequest(receipt) {
    receiptRange(receipt);
    const identity = JSON.stringify({
      start: receipt.start,
      end: receipt.end,
      state: receipt.state,
      invariant: receipt.invariant || 'unknown',
    });
    return {
      id: `local-${receipt.start}-${receipt.end}-${hashText(identity)}`,
      status: 'local_request',
      reason: 'user_disagrees',
      start: receipt.start,
      end: receipt.end,
      model_version: MODEL_VERSION,
      model_version_hash: `fnv1a32:${hashText(MODEL_VERSION)}`,
    };
  }

  function parseRoute(hash) {
    const value = typeof hash === 'string' ? hash.replace(/^#/, '') : '';
    const [candidate, query = ''] = value.split('?');
    const known = candidate === '' || candidate === 'session' || candidate === 'label';
    const screen = candidate === 'label' ? 'label' : 'session';
    const advanced = known && screen === 'session' && new URLSearchParams(query).get('view') === 'advanced';
    return { screen, advanced };
  }

  function annotationWindows(session, annotator) {
    validateSession(session);
    if (typeof annotator !== 'string' || !annotator.trim()) throw new Error('annotator is required');
    const existing = (session.annotations || []).find(annotation => annotation.annotator === annotator.trim());
    const windows = [];
    for (let start = 0; start < session.duration_seconds; start += 60) {
      const end = Math.min(start + 60, session.duration_seconds);
      const match = existing && (existing.windows || []).find(window => (
        number(window.start, 'annotation start') <= start && number(window.end, 'annotation end') >= end
      ));
      windows.push({
        start,
        end,
        state: match && LABEL_STATES.has(match.state) ? match.state : 'unseen',
        struggle: match && STRUGGLES.has(match.struggle || '') ? (match.struggle || '') : '',
      });
    }
    return windows;
  }

  function annotationDocument(session, annotator, windows) {
    validateSession(session);
    const identity = typeof annotator === 'string' ? annotator.trim() : '';
    if (!identity) throw new Error('annotator is required');
    if (!Array.isArray(windows)) throw new Error('annotation windows must be an array');
    let cursor = 0;
    const cleanWindows = windows.map(window => {
      const start = number(window.start, 'annotation start');
      const end = number(window.end, 'annotation end');
      if (end < start) throw new Error('annotation ends before it starts');
      if (start !== cursor || end <= start || end > session.duration_seconds) {
        throw new Error('annotation windows must cover the session exactly once');
      }
      if (!LABEL_STATES.has(window.state)) throw new Error('invalid annotation state');
      const struggle = window.struggle || '';
      if (!STRUGGLES.has(struggle)) throw new Error('invalid struggle class');
      cursor = end;
      return { start, end, state: window.state, struggle };
    });
    if (cursor !== session.duration_seconds) throw new Error('annotation windows must cover the full session');
    const annotations = (session.annotations || [])
      .filter(annotation => annotation.annotator !== identity)
      .map(annotation => ({
        annotator: annotation.annotator,
        windows: (annotation.windows || []).map(window => ({
          start: window.start,
          end: window.end,
          state: window.state,
          struggle: window.struggle || '',
        })),
      }));
    annotations.push({ annotator: identity, windows: cleanWindows });
    return {
      schema_version: 1,
      session_id: session.session_id,
      participant_id: session.participant_id,
      provenance: session.provenance,
      duration_seconds: session.duration_seconds,
      strata: { ...session.strata },
      annotations,
    };
  }

  function formatDuration(seconds) {
    number(seconds, 'duration');
    if (seconds < 0) throw new Error('duration cannot be negative');
    if (seconds === 0) return '0m';
    if (seconds < 60) return '<1m';
    const minutes = Math.floor(seconds / 60);
    const hours = Math.floor(minutes / 60);
    if (!hours) return `${minutes}m`;
    return `${hours}h ${String(minutes % 60).padStart(2, '0')}m`;
  }

  function formatClock(seconds) {
    number(seconds, 'time');
    if (seconds < 0) throw new Error('time cannot be negative');
    const whole = Math.floor(seconds);
    const hours = Math.floor(whole / 3600);
    const minutes = Math.floor((whole % 3600) / 60);
    return [hours, minutes, whole % 60].map(value => String(value).padStart(2, '0')).join(':');
  }

  return {
    MODEL_VERSION,
    MODEL_VERSION_HASH: `fnv1a32:${hashText(MODEL_VERSION)}`,
    totals,
    verifyEvidence,
    replayReceipts,
    buildAuditRequest,
    parseRoute,
    annotationWindows,
    annotationDocument,
    validateSession,
    formatDuration,
    formatClock,
  };
}));
