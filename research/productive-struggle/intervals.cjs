'use strict';

function increment(counts, project, change) {
  const count = (counts.get(project) ?? 0) + change;
  if (count === 0) counts.delete(project);
  else counts.set(project, count);
}

/**
 * Project half-open [startMs, endMs) spans for one person on one common,
 * attested relative clock. The caller must already check consent, ownership,
 * scope, provenance and clock domain; this function authenticates nothing.
 * 'interaction' denotes explicitly observed interaction, not a timer between
 * actions, inferred attention, productive minutes, or official credit.
 * 'gap' is explicitly unavailable human evidence (null project means global);
 * report only the gap union not covered by another eligible interaction.
 * 'agent' is an independent elapsed-time union, not CPU or human time.
 * No source for a lane yields null, not a measurement of zero.
 */
function projectIntervals(spans) {
  if (!Array.isArray(spans)) throw new TypeError('expected an array of spans');

  const endpoints = [];
  const credits = new Map();
  let interactionMs = null;
  let unknownMs = null;
  let agentWallMs = null;
  let sharedMs = null;

  for (const span of spans) {
    if (!span || typeof span !== 'object' || Array.isArray(span)) {
      throw new TypeError('expected a span record');
    }
    const { startMs, endMs, project, kind } = span;
    if (kind !== 'interaction' && kind !== 'gap' && kind !== 'agent') {
      throw new TypeError('unknown span kind');
    }
    if (!Number.isSafeInteger(startMs) || !Number.isSafeInteger(endMs) ||
        startMs < 0 || endMs <= startMs) {
      throw new RangeError('expected nonnegative safe-integer bounds with startMs < endMs');
    }
    if (!(kind === 'gap' && project === null) &&
        (typeof project !== 'string' || project.trim() === '')) {
      throw new TypeError('expected a project key (null only for global gaps)');
    }
    endpoints.push({ at: startMs, kind, project, change: 1 },
                   { at: endMs, kind, project, change: -1 });
    if (kind === 'interaction') {
      credits.set(project, 0);
      interactionMs = 0;
      sharedMs = 0;
    } else if (kind === 'gap') {
      unknownMs = 0;
    } else {
      agentWallMs = 0;
    }
  }

  endpoints.sort((a, b) => a.at - b.at);
  const positive = new Map();
  const scopedGaps = new Map();
  const eligible = new Set();
  let activeGapCount = 0;
  let globalGapCount = 0;
  let agentCount = 0;
  let previous = 0;

  for (const { at, kind, project, change } of endpoints) {
    const duration = at - previous;
    if (duration > 0) {
      if (agentCount > 0) agentWallMs += duration;
      if (globalGapCount === 0 && eligible.size > 0) {
        interactionMs += duration;
        if (eligible.size > 1) sharedMs += duration;
        else {
          const exclusive = eligible.values().next().value;
          credits.set(exclusive, credits.get(exclusive) + duration);
        }
      } else if (activeGapCount > 0) {
        unknownMs += duration;
      }
      previous = at;
    }

    if (kind === 'agent') {
      agentCount += change;
      continue;
    }
    if (kind === 'gap') {
      activeGapCount += change;
      if (project === null) {
        globalGapCount += change;
        continue;
      }
      increment(scopedGaps, project, change);
    } else {
      increment(positive, project, change);
    }
    if (positive.has(project) && !scopedGaps.has(project)) eligible.add(project);
    else eligible.delete(project);
  }

  const byProject = Object.fromEntries([...credits.keys()].sort().map((p) => [p, credits.get(p)]));
  return { interactionMs, unknownMs, agentWallMs, sharedMs, byProject };
}

module.exports = { projectIntervals };
