// SPDX-License-Identifier: AGPL-3.0-only
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { Tandem, TandemError, reviewDecision, type DecisionInterval, type ReviewSummary } from '../../src/index.js';
import { scriptedFetch, json, problem, ORIGIN, TOKEN } from '../helpers.js';

const pin = { requestId:'10000000-0000-4000-8000-000000000001', measurementId:'10000000-0000-4000-8000-000000000002', projectId:'10000000-0000-4000-8000-000000000003', revision:'rev_17' };
const row = {id:pin.requestId, measurement_id:pin.measurementId, project_id:pin.projectId,
  summary:{revision:pin.revision,total_seconds:null,status:'unavailable',superseded:false},status:'awaiting_owner',extra:['findings'],
  coverage:{intervals_total:10,intervals_sampled:4,random:3,risk:1,seconds_total:0},
  details:{findings:[{explanation:'PRIVATE',count:99}]}};

function client(rows: Parameters<typeof scriptedFetch>[0]) {
  const {fetch,calls}=scriptedFetch(rows);
  return {t:new Tandem({baseUrl:ORIGIN, accessToken:TOKEN, fetch}), calls};
}

test('fresh authorized read uses the exact pin, keeps missing distinct from zero, and never equates selection with a finding', async () => {
  const {t,calls}=client([json(200,row)]);
  const out=await t.evidence.requests.review(pin);
  assert.equal(calls.length,1); assert.equal(calls[0]?.method,'GET');
  assert.equal(calls[0]?.url.pathname,`/api/v1/evidence-requests/${pin.requestId}`);
  assert.equal(calls[0]?.headers.get('authorization'),`Bearer ${TOKEN}`);
  assert.equal(out.pinnedSeconds,null);
  assert.equal(out.disclosedFindingRows,null);
  assert.deepEqual(out.sample,{totalIntervals:10,selectedIntervals:4,random:3,selectedForReview:1});
  assert.doesNotMatch(JSON.stringify(out),/PRIVATE/);
});

test('baseline, declined, expired, and future response types never disclose finding counts from stale details', async () => {
 const future='9999-01-01T00:00:00Z', past='2000-01-01T00:00:00Z';
 for(const [status,decision,until,extra,sampleAllowed] of [
  ['ready',null,null,[],true],['denied','denied',future,['findings'],false],
  ['expired','approved',past,['findings'],true],['ready','approved',past,['findings'],true],
  ['ready','approved',future,['devices'],true],['future-state','approved',future,['findings'],false]
 ] as const) {
  const {t}=client([json(200,{...row,status,decision,approved_until:until,extra})]);
  const view=await t.evidence.requests.review(pin);
  assert.equal(view.disclosedFindingRows,null);
  assert.equal(view.sample!==null,sampleAllowed);
 }
});

test('count approved finding rows, not occurrences; an empty disclosed list means zero only for this pin', async () => {
 const packet={...row,status:'ready',decision:'approved',approved_until:'9999-01-01T00:00:00Z',summary:{...row.summary,total_seconds:0,status:'supported'}};
 const {t}=client([json(200,packet),json(200,{...packet,details:{findings:[]}})]);
 const one=await t.evidence.requests.review(pin); assert.equal(one.disclosedFindingRows,1);assert.equal(one.pinnedSeconds,0);
 const zero=await t.evidence.requests.review(pin); assert.equal(zero.disclosedFindingRows,0);
});

test('changed pin, project, request or revision fails closed with a fixed error and no fallback',async()=>{
 for(const different of [{id:pin.projectId},{measurement_id:pin.projectId},{project_id:pin.requestId},{summary:{...row.summary,revision:'rev_18'}}]){
  const {t,calls}=client([json(200,{...row,...different})]);
  await assert.rejects(t.evidence.requests.review(pin),(e:unknown)=>e instanceof TandemError && e.code==='invalid_response');
  assert.equal(calls.length,1);
 }
});
test('unknown or inconsistent coverage is not a zero count, and a denied server read propagates', async()=>{
 const {t}=client([json(200,{...row,coverage:{...row.coverage,risk:9}}),problem(404,'not_found','Not your request.')]);
 assert.equal((await t.evidence.requests.review(pin)).sample,null);
 await assert.rejects(t.evidence.requests.review(pin),(e:unknown)=>e instanceof TandemError&&e.code==='not_found');
});

test('measurement status stays visible and unavailable evidence cannot present a numeric total', async()=>{
  const {t}=client([json(200,{...row,summary:{...row.summary,total_seconds:0}}),
    json(200,{...row,summary:{...row.summary,total_seconds:15,status:'limited'}})]);
  const no=await t.evidence.requests.review(pin);
  assert.equal(no.evidenceStatus,'unavailable');assert.equal(no.pinnedSeconds,null);
  const limited=await t.evidence.requests.review(pin);
  assert.equal(limited.evidenceStatus,'limited');assert.equal(limited.pinnedSeconds,15);
});

test('a routine longest sample stays separate from risk selections', async () => {
  const coverage = { ...row.coverage, risk: 0, longest: 1, seconds_total: null };
  const {t} = client([json(200, { ...row, coverage }), json(200, { ...row, coverage: { ...coverage, longest: 2 } })]);
  const out = await t.evidence.requests.review(pin);
  assert.equal(out.sample?.routineLongest, 1);
  assert.equal(out.sample?.selectedForReview, 0);
  assert.equal((await t.evidence.requests.review(pin)).sample, null);
});

test('use exact independent support and limit review to one decisive authorized interval on the same pin', () => {
  const review: ReviewSummary = { pin, state: 'ready', pinnedSeconds: 10, evidenceStatus: 'limited',
    superseded: true, sample: null, disclosedFindingRows: null };
  const measurement = { id: pin.measurementId, project_id: pin.projectId, revision: pin.revision, from_ms: 0, to_ms: 20000,
    total_milliseconds: 10001, expires_at: new Date(Date.now() + 60000).toISOString(), provisional: false };
  const first: DecisionInterval = { pin, startMs: 0, endMs: 1000, weightedMs: 501, basis: 'supported', authorized: true };
  const second = { ...first, startMs: 1000, endMs: 2000, weightedMs: 499 };
  const disputed: DecisionInterval = { ...first, startMs: 2000, endMs: 3000, basis: 'independent_contradiction' };
  const longer = { ...disputed, startMs: 3000, endMs: 6000 };
  const rows = [second, longer, first, disputed];
  assert.deepEqual(reviewDecision(review, measurement, 1000, rows), { action: 'satisfied', source:'program_evidence', supportedMs: 1000 });
  assert.deepEqual(reviewDecision(review, measurement, 1501, rows), { action: 'inspect', source:'program_evidence', supportedMs: 1000, startMs: 2000, endMs: 3000 });
  assert.equal(reviewDecision(review, measurement, 1502, rows).action, 'abstain');
  for (const basis of ['routine_sample', 'limited'] as const) {
    assert.equal(reviewDecision(review, measurement, 1001, [first, second, { ...disputed, basis }]).action, 'abstain');
  }
  assert.equal(reviewDecision(review, measurement, 1001, [first, second, { ...disputed, authorized: false }]).action, 'abstain');
  assert.equal(reviewDecision(review, { ...measurement, from_ms: 1 }, 1000, rows).action, 'abstain');
  assert.equal(reviewDecision({ ...review, pinnedSeconds: 0 }, { ...measurement, total_milliseconds: 500 }, 501, [first]).action, 'abstain');
  assert.equal(reviewDecision(review, measurement, 1000, [first, first]).action, 'abstain');
  assert.equal(reviewDecision(review, measurement, 1000, [first, { ...second, pin: { ...pin, projectId: 'parallel' } }]).action, 'abstain');
  assert.equal(reviewDecision({ ...review, state: 'expired' }, measurement, 1000, rows).action, 'abstain');
});

test('the fixed answer requires the authorized pin, exact requirement and a fresh approval', async () => {
  const packet = { id: pin.requestId, project_id: pin.projectId, measurement_id: pin.measurementId, summary: row.summary,
    purpose: 'verification', extra: ['answer'], required_direct_ms: 120001, answer: 'established', status: 'ready',
    decision: 'approved', approved_until: '9999-01-01T00:00:00Z' };
  const { t, calls } = client([json(201, packet), json(200, packet), json(200,{...packet, decision: 'denied'}),
    json(200, {...packet, approved_until:'2000-01-01T00:00:00Z'}), json(200, packet), json(200, {...packet, sample: []})]);
  const r = t.evidence.requests;
  const input = { requestKey:'fixed', purpose:'verification' as const, requiredDirectMs:120001 };
  await assert.rejects(r.create(pin.measurementId, {...input, extra:['devices']}));
  await assert.rejects(r.create(pin.measurementId, {...input, requiredDirectMs: 1.5}));
  assert.equal(calls.length,0);
  await r.create(pin.measurementId,input);
  assert.equal(await r.answer(pin,120001),'established');
  assert.equal(await r.answer(pin,120001),'unresolved');
  assert.equal(await r.answer(pin,120001),'unresolved');
  await assert.rejects(r.answer(pin,120000));
  await assert.rejects(r.answer(pin,120001));
});
