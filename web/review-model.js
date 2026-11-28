// SPDX-License-Identifier: AGPL-3.0-only
(function attachPlyReviewModel(root, factory) {
  const api = factory();
  if (typeof module === 'object' && module.exports) module.exports = api;
  else root.PlyReviewModel = api;
}(typeof globalThis !== 'undefined' ? globalThis : this, function createPlyReviewModel() {
  'use strict';

  const OUTCOMES = new Set(['passed', 'failed', 'declined']);
  const PRIVATE_KEYS = new Set([
    'keyidentity', 'keycontent', 'typedtext', 'sourcecode', 'codecontent',
    'prompt', 'prompttext', 'rawprompt', 'response', 'responsetext',
    'modelresponse', 'screenshot', 'screenshots', 'webcam', 'clipboard',
    'clipboardcontents', 'windowtitle', 'windowtitles', 'url', 'urls',
    'screenrecording', 'recording', 'keypress', 'keystroke', 'keytimings',
    'keystrokedynamics',
  ]);

  class ValidationError extends Error {
    constructor(message) {
      super(message);
      this.name = 'ValidationError';
    }
  }

  function isObject(value) {
    return value !== null && typeof value === 'object' && !Array.isArray(value);
  }

  function isLoopback(hostname) {
    const host = hostname.toLowerCase();
    return host === 'localhost' || host === '::1' || host === '[::1]' || /^127(?:\.\d{1,3}){3}$/.test(host);
  }

  function validateBaseUrl(value) {
    if (typeof value !== 'string' || !value.trim()) throw new ValidationError('Enter the audit service base URL.');
    let url;
    try {
      url = new URL(value.trim());
    } catch {
      throw new ValidationError('Enter a valid audit service base URL.');
    }
    const secure = url.protocol === 'https:';
    const local = url.protocol === 'http:' && isLoopback(url.hostname);
    if (!secure && !local) throw new ValidationError('Use HTTPS, or HTTP only on a loopback address.');
    if (url.username || url.password) throw new ValidationError('The base URL cannot contain credentials.');
    if (url.search || url.hash) throw new ValidationError('The base URL cannot contain a query or fragment.');
    return url.href.replace(/\/+$/, '');
  }

  function safeText(value, fallback) {
    const backup = fallback === undefined ? 'Not available' : fallback;
    if (typeof value !== 'string' && typeof value !== 'number') return backup;
    const cleaned = String(value)
      .replace(/\b(?:https?|wss?):\/\/[^\s<>]+/gi, '[removed]')
      .replace(/\bwww\.[^\s<>]+/gi, '[removed]')
      .replace(/[<>]/g, '')
      .replace(/[\u0000-\u001f\u007f]+/g, ' ')
      .replace(/\s+/g, ' ')
      .trim();
    if (!cleaned) return backup;
    return cleaned.slice(0, 240);
  }

  function formatError(error) {
    const status = error && Number.isInteger(error.status) && error.status >= 100 && error.status <= 599
      ? error.status
      : null;
    const message = error && (error.expose === true || error instanceof ValidationError)
      ? safeText(error.safeMessage || error.message, 'The request could not be completed.')
      : status
        ? 'The server could not complete the request.'
        : 'The service could not be reached. Check the base URL and your connection.';
    return status ? `HTTP ${status}. ${message}` : message;
  }

  function normalizedKey(key) {
    return key.toLowerCase().replace(/[^a-z]/g, '');
  }

  function assertSafeOpening(value, seen, depth) {
    if (depth > 64) throw new ValidationError('Opening JSON is nested too deeply.');
    if (typeof value === 'number' && !Number.isFinite(value)) {
      throw new ValidationError('Opening JSON numbers must be finite.');
    }
    if (typeof value === 'string' && /(?:\b(?:https?|wss?):\/\/|\bwww\.)/i.test(value)) {
      throw new ValidationError('Opening JSON cannot contain URLs.');
    }
    if (!value || typeof value !== 'object') return;
    if (seen.has(value)) throw new ValidationError('Opening JSON cannot contain cycles.');
    seen.add(value);
    if (Array.isArray(value)) {
      value.forEach(item => assertSafeOpening(item, seen, depth + 1));
    } else {
      for (const [key, child] of Object.entries(value)) {
        if (PRIVATE_KEYS.has(normalizedKey(key))) {
          throw new ValidationError(`Opening JSON contains a prohibited private field: ${safeText(key, 'field')}`);
        }
        assertSafeOpening(child, seen, depth + 1);
      }
    }
    seen.delete(value);
  }

  function validateOpening(value) {
    if (!isObject(value)) throw new ValidationError('Opening JSON must be an object.');
    if (value.schema_version !== 1) throw new ValidationError('Opening JSON schema_version must be 1.');
    if (typeof value.segment_id !== 'string' || !value.segment_id.trim()) {
      throw new ValidationError('Opening JSON segment_id must be a non-empty string.');
    }
    if (!Array.isArray(value.leaves) || value.leaves.length === 0 || value.leaves.some(leaf => !isObject(leaf))) {
      throw new ValidationError('Opening JSON leaves must be a non-empty array of Window objects.');
    }
    if (!Array.isArray(value.proofs) || value.proofs.length !== value.leaves.length) {
      throw new ValidationError('Opening JSON proofs must parallel the leaves array.');
    }
    const indexes = new Set();
    for (const proof of value.proofs) {
      if (!isObject(proof) || !Number.isSafeInteger(proof.leaf_index) || proof.leaf_index < 0 || proof.leaf_index >= value.leaves.length) {
        throw new ValidationError('Each opening proof must have a valid leaf_index.');
      }
      if (indexes.has(proof.leaf_index)) throw new ValidationError('Opening proof leaf_index values must be unique.');
      indexes.add(proof.leaf_index);
      for (const key of ['leaf_hash', 'root']) {
        if (typeof proof[key] !== 'string' || !proof[key].trim()) {
          throw new ValidationError(`Each opening proof ${key} must be a non-empty string.`);
        }
      }
      if (!Array.isArray(proof.siblings) || proof.siblings.some(hash => typeof hash !== 'string' || !hash.trim())) {
        throw new ValidationError('Each opening proof siblings field must be an array of non-empty strings.');
      }
    }
    assertSafeOpening(value, new WeakSet(), 0);
    return value;
  }

  function validateAuditCreation(value) {
    if (!isObject(value)) throw new ValidationError('Audit request must be an object.');
    const reason = typeof value.reason === 'string' ? value.reason.trim() : '';
    if (!reason) throw new ValidationError('Enter a reason for the audit.');
    if (reason.length > 1000) throw new ValidationError('Audit reason must be 1000 characters or fewer.');
    if (typeof value.claimed_hours !== 'number' || !Number.isFinite(value.claimed_hours) || value.claimed_hours <= 0 || value.claimed_hours > 100000) {
      throw new ValidationError('Claimed hours must be a positive finite number no greater than 100000.');
    }
    if (!Array.isArray(value.uncertain_segments) || value.uncertain_segments.length > 10000) {
      throw new ValidationError('Uncertain segments must be an array with at most 10000 entries.');
    }
    const uncertainSegments = value.uncertain_segments.map(segment => {
      if (typeof segment !== 'string' || !segment.trim() || segment.length > 256) {
        throw new ValidationError('Each uncertain segment must be a non-empty ID of at most 256 characters.');
      }
      return segment.trim();
    });
    return { reason, claimed_hours: value.claimed_hours, uncertain_segments: uncertainSegments };
  }

  function validateDecision(value) {
    if (!isObject(value) || !OUTCOMES.has(value.outcome)) {
      throw new ValidationError('Decision outcome must be passed, failed or declined.');
    }
    const reason = typeof value.reason === 'string' ? value.reason.trim() : '';
    if (!reason) throw new ValidationError('Enter a reason for the decision.');
    if (reason.length > 1000) throw new ValidationError('Decision reason must be 1000 characters or fewer.');
    return { outcome: value.outcome, reason };
  }

  function summarizeSelection(selection) {
    if (!isObject(selection)) return [];
    const rows = [];
    for (const [key, raw] of Object.entries(selection)) {
      if (PRIVATE_KEYS.has(normalizedKey(key))) continue;
      let value;
      if (Array.isArray(raw)) value = `${raw.length} ${raw.length === 1 ? 'item' : 'items'}`;
      else if (isObject(raw)) value = `${Object.keys(raw).length} ${Object.keys(raw).length === 1 ? 'field' : 'fields'}`;
      else if (typeof raw === 'boolean') value = raw ? 'yes' : 'no';
      else if (typeof raw === 'number' && Number.isFinite(raw)) value = String(raw);
      else if (typeof raw === 'string') value = safeText(raw, '[removed]');
      else continue;
      rows.push({ key, label: safeText(key.replace(/[_-]+/g, ' '), 'field'), value });
    }
    return rows;
  }

  return {
    validateBaseUrl,
    safeText,
    formatError,
    validateOpening,
    validateAuditCreation,
    validateDecision,
    summarizeSelection,
  };
}));
