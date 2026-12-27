// SPDX-License-Identifier: AGPL-3.0-only
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { Tandem, TandemError } from '../../src/index.js';
import { scriptedFetch, json, problem, ORIGIN, TOKEN, type Reply } from '../helpers.js';

const project = 'e1000000-0000-4000-8000-000000000001';
const before = {projectId: project, measurementId: 'e1000000-0000-4000-8000-000000000002', revision:'before'};
const after = {projectId: project, measurementId: 'e1000000-0000-4000-8000-000000000003', revision:'after'};
const start = Date.parse('2026-01-01T00:00:00Z');
function row(pin: typeof before, milliseconds: number) {
  return {id:pin.measurementId, project_id:pin.projectId, revision:pin.revision, status:'supported', provisional:false,
    from:'2026-01-01T00:00:00Z', to:'2026-01-01T00:01:00Z', from_ms:start+100, to_ms:start+60_000,
    policy_id:'strict', policy_digest:'policy-1', metric_definition:'actual', estimator_version:'1.0.0',
    total_milliseconds:milliseconds, total_seconds:Math.floor(milliseconds/1000),
    expires_at:'9999-01-01T00:00:00Z', input_digest:'PRIVATE-INPUT', details:{findings:['PRIVATE']}};
}
const left = row(before, 1999), right = row(after, 2001);
const none = (state: string) => ({state, changeMilliseconds:null, displayedChangeSeconds:null});
function setup(answers: Reply[]) {
  const {fetch,calls}=scriptedFetch(answers);
  return {t:new Tandem({baseUrl:ORIGIN, accessToken:TOKEN, fetch, retryBaseDelayMs:0}), calls};
}
const ok=(body:unknown)=>json(200,body);

test('reads exactly two current, scoped aggregate pins, distinguishing displayed seconds from exact time', async()=>{
  const {t,calls}=setup([ok(left),ok(right)]);
  assert.deepEqual(await t.measurements.compare(before,after),
    {state:'comparable', coverage:'supported', changeMilliseconds:2, displayedChangeSeconds:1});
  assert.deepEqual(calls.map(c=>[c.method,c.url.pathname,c.headers.get('authorization')]), [before,after].map(p=>
    ['GET','/api/v1/measurements/'+p.measurementId,'Bearer '+TOKEN]));
});

test('exact stored millisecond windows and all policy identities must match',async()=>{
  for(const diff of [{from_ms:start+900},{to_ms:start+60_001},{metric_definition:'other'},{policy_id:'other'},
    {policy_digest:'other'},{estimator_version:'other'}]){
    const {t}=setup([ok(left),ok({...right,...diff})]);
    assert.deepEqual(await t.measurements.compare(before,after),none('scope_mismatch'));
  }
  const other={...after,projectId:'e1000000-0000-4000-8000-000000000004'};
  const {t}=setup([ok(left),ok(row(other,1200))]);
  assert.deepEqual(await t.measurements.compare(before,other),none('scope_mismatch'));
});

test('old server, incomplete identity, unknown coverage, expired, and null do not become a delta',async()=>{
  for(const diff of [{from_ms:undefined},{to_ms:undefined},{from_ms:'100'},{to_ms:start-1},
    {metric_definition:''},{policy_digest:undefined},{estimator_version:null},{status:'unavailable'},
    {status:'future'},{status:'inconsistent'},{provisional:true},{provisional:undefined},{total_seconds:null},{total_milliseconds:-1},
    {total_milliseconds:Number.MAX_SAFE_INTEGER+1},{expires_at:'invalid'},{expires_at:'2000-01-01T00:00:00Z'}]){
    const {t}=setup([ok(left),ok({...right,...diff})]);
    assert.deepEqual(await t.measurements.compare(before,after),none('unavailable'));
  }
});

test('mismatched coverage or contradictory totals do not produce a numeric result',async()=>{
  let {t}=setup([ok(left),ok({...right,status:'limited'})]);
  assert.deepEqual(await t.measurements.compare(before,after),none('inconsistent'));
  t=setup([ok(left),ok({...right,total_seconds:97})]).t;
  assert.deepEqual(await t.measurements.compare(before,after),none('inconsistent'));
  const sameRevision={...after,revision:before.revision};
  t=setup([ok(left),ok(row(sameRevision,1998))]).t; // same displayed seconds
  assert.deepEqual(await t.measurements.compare(before,sameRevision),none('inconsistent'));
});

test('a real zero and a negative delta stay numeric; limited coverage stays visible',async()=>{
  const {t}=setup([ok({...right,status:'limited'}),ok({...row(before,0),status:'limited'})]);
  assert.deepEqual(await t.measurements.compare(after,before),
    {state:'comparable', coverage:'limited',changeMilliseconds:-2001,displayedChangeSeconds:-2});
});

test('failed authorization has no fallback, cache, partial result or extra evidence read',async()=>{
  const {t,calls}=setup([ok(left),ok(right),ok(left),problem(404,'not_found','Not found')]);
  await t.measurements.compare(before,after);
  await assert.rejects(t.measurements.compare(before,after),(e:unknown)=>e instanceof TandemError&&e.code==='not_found');
  assert.equal(calls.length,4);
});

test('a swapped pin is an invalid response, never a comparison or raw detail',async()=>{
  for(const change of [{id:before.measurementId},{project_id:before.measurementId},{revision:before.revision}]){
    const {t}=setup([ok(left),ok({...right,...change})]);
    await assert.rejects(t.measurements.compare(before,after),(e:unknown)=>
      e instanceof TandemError&&e.code==='invalid_response'&&!e.message.includes('PRIVATE'));
  }
});

test('an account switch and switch-back, even during a retry, requires a new comparison',async()=>{
  let t: Tandem;
  const f=setup([ok(left),()=>{t.setAccessToken('second-test-user');t.setAccessToken(TOKEN);
    return problem(503,'unavailable','Retry.');},ok(right)]);
  t=f.t;
  await assert.rejects(t.measurements.compare(before,after),(e:unknown)=>e instanceof TandemError&&e.code==='authorization_changed');
  assert.equal(f.calls.length,2);
});

test('an account change after both reads start cannot publish a result',async()=>{
  let release!:()=>void;
  const pending=new Promise<void>(r=>{release=r;});
  const {t}=setup([ok(left),async()=>{await pending;return ok(right);}]);
  const result=t.measurements.compare(before,after);
  t.setAccessToken(undefined);release();
  await assert.rejects(result,(e:unknown)=>e instanceof TandemError&&e.code==='authorization_changed');
});

test('pins are captured before awaiting the reads; edits cannot move their identities',async()=>{
  const tmp={...after};
  const {t}=setup([ok(left),ok({...right,revision:'wrong'})]);
  const result=t.measurements.compare(before,tmp);
  tmp.revision='wrong';
  await assert.rejects(result,(e:unknown)=>e instanceof TandemError&&e.code==='invalid_response');
});

test('identifier objects are rejected before fetch without coercion', async()=>{
  let coercions=0;
  const {t,calls}=setup([]);
  const bad={...before,measurementId:{toString(){coercions++;return before.measurementId;}} as unknown as string};
  await assert.rejects(t.measurements.compare(bad,after),(e:unknown)=>e instanceof TandemError&&e.code==='invalid_argument');
  assert.equal(coercions,0);
  assert.equal(calls.length,0);
});

test('comparison bypasses fetch caching and omits browser cookies on both reads',async()=>{
  const inits:(RequestInit & {cache?: string})[]=[];
  const replies=[left,right];
  const t=new Tandem({baseUrl:ORIGIN,accessToken:TOKEN,fetch:async(_,init)=>{
    inits.push(init??{});
    return ok(replies.shift());
  }});
  await t.measurements.compare(before,after);
  assert.equal(inits.length,2);
  assert.ok(inits.every(x=>x.cache==='no-store'&&x.credentials==='omit'));
});

test('two authorized same-revision pins bound common mass without fetching a timeline',async()=>{
  const later={...after,revision:before.revision};
  const a={...row(before,50000),metric_definition:"human_productive_time_estimate",input_cutoff_ms:start+90000,from_ms:start,to_ms:start+60000};
  const b={...row(later,45000),metric_definition:"human_productive_time_estimate",input_cutoff_ms:start+90000,from_ms:start+30000,to_ms:start+90000};
  const {t,calls}=setup([ok(a),ok(b)]);
  assert.deepEqual(await t.measurements.overlap(before,later),{state:'bounded',sharedMinMs:20000,sharedMaxMs:30000,additionalMinMs:15000,additionalMaxMs:25000});
  assert.equal(calls.length,2);
  for(const patch of [{status:'limited'},{input_cutoff_ms:start},{policy_digest:'other'},{input_digest:null},{provisional:true}]) {
    const {t}=setup([ok(a),ok({...b,...patch})]);
    assert.deepEqual(await t.measurements.overlap(before,later),{state:'unresolved'});
  }
});

test('the same credited minute can supply two disjoint half-minute allocations',async()=>{
  const a={...row(before,60000),metric_definition:'human_productive_time_estimate',input_cutoff_ms:start+60000,from_ms:start};
  for (const ms of [30000,40000,60001,-1,4.5]) {
    const {t}=setup([ok(a),ok(a)]);
    const result=await t.measurements.overlap(before,before,{allocated:{beforeMs:30000,afterMs:ms}});
    if(ms===30000 || ms===40000) assert.deepEqual(result,{state:'bounded', sharedMinMs:ms-30000,
      sharedMaxMs:30000,additionalMinMs:ms-30000,additionalMaxMs:30000});
    else assert.deepEqual(result,{state:'unresolved'});
  }
  const b={...a,metric_definition:'human_directed_development_time'};
  assert.deepEqual(await setup([ok(b),ok(b)]).t.measurements.overlap(before,before),{state:'unresolved'});
});
