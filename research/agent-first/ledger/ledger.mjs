// SPDX-License-Identifier: AGPL-3.0-only
// Research only. No registration with production scoring, collector, HTTP, or database.
export const DAY_MS = 86400000;
const KINDS = new Set(['human', 'presence', 'work', 'wait', 'gap', 'grant']);
const RUN = new Set(['work', 'wait', 'gap', 'grant']);
const int = Number.isSafeInteger;
const name = v => typeof v === 'string' && v.length > 0 && v.length <= 512;
const need = (x, m) => { if (!x) throw new RangeError(m); };
function adjust(map, key, delta) {
  const next = (map.get(key) || 0) + delta;
  if (!next) map.delete(key); else map.set(key, next);
}
function only(map) { return map.size === 1 ? map.keys().next().value : null; }
function validate(policy) {
  const {num, den, capMs} = policy;
  need(int(num) && int(den) && den > 0 && den <= 1000000 && num >= 0 && num <= den &&
    int(capMs) && capMs >= 0 && capMs <= DAY_MS, 'invalid experimental policy');
}
function due(candidateMs, policy) {
  // Maximum product DAY_MS * 1e6 below JS integer precision limit.
  return Math.min(policy.capMs, Math.floor(candidateMs * policy.num / policy.den));
}
export function buildLedger(rows, {num = 0, den = 1, capMs = 0} = {}) {
  const policy = Object.freeze({ num, den, capMs }); validate(policy);
  need(Array.isArray(rows), 'expected normalized array');
  need(rows.length <= 1000000, 'one policy bucket limited to one million normalized rows');
  const edges = new Map([[0,[]],[DAY_MS,[]]]);
  const seen = new Map(), conflicts = new Set();
  const edge = (t,row,delta) => {
    if (!edges.has(t)) edges.set(t,[]);
    edges.get(t).push([row,delta]);
  };
  for (const row of rows) {
    need(row !== null && typeof row === 'object' && KINDS.has(row.kind), 'unknown observation');
    need(int(row.start) && int(row.end) && row.start >= 0 && row.end <= DAY_MS &&
      row.start < row.end, 'nonempty half-open span wholly within fixed bucket required');
    need(name(row.project), 'opaque project ID required');
    if (RUN.has(row.kind)) {
      need(name(row.run), 'globally scoped run key required');
      if (!seen.has(row.run)) seen.set(row.run, row.project);
      else if (seen.get(row.run) !== row.project) conflicts.add(row.run);
    }
    edge(row.start,row,1); edge(row.end,row,-1);
  }
  // Default bindings quarantine conflicting run/project claims, even if they arrive late.
  // Upstream must reprocess a bucket on a late event; event identity and provenance have
  // already been normalized. Inputs from different owners must not enter the same call.
  const rs = new Map(), human = new Map(), qualifying = new Map();
  let presence = 0, activeRuns = 0, waitingRuns = 0, gapRuns = 0, modeConflicts = 0, disputed = 0;
  const classification = r => {
    const observedWork = r.work > 0 && r.wait === 0 && r.gap === 0;
    return [Number(observedWork), Number(r.wait > 0 && r.work === 0 && r.gap === 0),
      Number(r.gap > 0), Number(observedWork && r.grant > 0), Number(r.wait > 0 && r.work > 0 && r.gap === 0)];
  };
  const timeline = [];
  let prefix = 0;
  const times = Array.from(edges.keys()).sort((a,b)=>a-b);
  for (let ti = 0; ti < times.length - 1; ++ti) {
    const t = times[ti], end = times[ti+1];
    for (const [row, delta] of edges.get(t)) {
      if (row.kind === 'human') { adjust(human,row.project,delta); continue; }
      if (row.kind === 'presence') { presence += delta; continue; }
      if (conflicts.has(row.run)) { disputed += delta; continue; }
      let r = rs.get(row.run);
      if (!r) {
        r = { work:0, wait:0, gap:0, grant:0 }; rs.set(row.run,r);
      }
      const before = classification(r);
      r[row.kind] += delta;
      const after = classification(r);
      activeRuns += after[0] - before[0];
      waitingRuns += after[1] - before[1]; gapRuns += after[2] - before[2]; modeConflicts += after[4] - before[4];
      adjust(qualifying, row.project, after[3] - before[3]);
      if (!r.work && !r.wait && !r.gap && !r.grant) rs.delete(row.run);
    }
    let reason, owner = null;
    if (human.size > 1) reason = 'human_project_conflict';
    else if (human.size) { reason = 'human_bounded'; owner = only(human); }
    else if (qualifying.size > 1) reason = 'delegation_project_conflict';
    else if (qualifying.size) { reason = 'delegated_candidate'; owner = only(qualifying); }
    else if (activeRuns) reason = 'execution_unlinked';
    else if (presence > 0) reason = 'presence_only';
    else if (waitingRuns) reason = 'waiting';
    else if (gapRuns || modeConflicts || disputed) reason = 'insufficient_evidence';
    else reason = 'unobserved';
    timeline.push(Object.freeze({ start:t, end, owner, reason, activeRuns, waitingRuns, gapRuns, modeConflicts, observedHuman:human.size > 0, observedPresence:presence > 0,
      disputed: disputed > 0, candidateBefore:prefix }));
    if (reason === 'delegated_candidate') prefix += end-t;
  }
  return Object.freeze({ policy, timeline:Object.freeze(timeline), conflictingRunKeys:conflicts.size });
}
export function queryLedger(ledger, start = 0, end = DAY_MS) {
  need(int(start) && int(end) && start >= 0 && end >= start && end <= DAY_MS,
    'range outside canonical bucket');
  const out = { boundedHumanMs:0, delegatedCandidateMs:0, delegatedAllowanceMs:0,
    experimentalTotalMs:0, observedExecWallMs:0, observedRunMs:0, waitOnlyMs:0,
    peakActive:0, explicitGapWallMs:0, conflictedBindingWallMs:0, projectConflictMs:0,
    weakPresenceNoBoundedHumanMs:0, delegatedCandidateWithWeakPresenceMs:0, noBoundedHumanObservationMs:0, observedHumanWallMs:0, humanProjectConflictMs:0, modeConflictWallMs:0, byProject:Object.create(null) };
  let lo=0, hi=ledger.timeline.length;
  while (lo < hi) {
    const mid = Math.floor((lo+hi)/2);
    if (ledger.timeline[mid].end <= start) lo=mid+1; else hi=mid;
  }
  for (let i=lo; i<ledger.timeline.length; ++i) {
    const s=ledger.timeline[i]; if (s.start>=end) break;
    const a = Math.max(start,s.start), b = Math.min(end,s.end);
    if (b <= a) continue;
    const d=b-a; let h=0, g=0;
    if (s.reason==='human_bounded') { h=d; out.boundedHumanMs+=d; }
    if (s.reason==='delegated_candidate') {
      out.delegatedCandidateMs+=d;
      g=due(s.candidateBefore+b-s.start,ledger.policy)-due(s.candidateBefore+a-s.start,ledger.policy);
      out.delegatedAllowanceMs+=g;
    }
    if (h || g) out.byProject[s.owner]=(out.byProject[s.owner] || 0)+h+g;
    out.observedExecWallMs+=s.activeRuns?d:0;
    out.observedRunMs+=s.activeRuns*d;
    out.waitOnlyMs+=(!s.activeRuns&&s.waitingRuns)?d:0;
    out.explicitGapWallMs+=s.gapRuns?d:0; out.conflictedBindingWallMs+=s.disputed?d:0;
    out.peakActive=Math.max(out.peakActive,s.activeRuns);
    out.projectConflictMs+=s.reason.endsWith('_conflict')?d:0;
    out.weakPresenceNoBoundedHumanMs+=s.observedPresence&&!s.observedHuman?d:0;
    out.delegatedCandidateWithWeakPresenceMs+=s.reason==='delegated_candidate'&&s.observedPresence?d:0;
    out.observedHumanWallMs+=s.observedHuman?d:0;
    out.humanProjectConflictMs+=s.reason==='human_project_conflict'?d:0;
    out.noBoundedHumanObservationMs+=s.observedHuman?0:d;
    out.modeConflictWallMs+=s.modeConflicts?d:0;
  }
  out.experimentalTotalMs=out.boundedHumanMs+out.delegatedAllowanceMs;
  return out;
}
