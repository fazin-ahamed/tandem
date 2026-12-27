// SPDX-License-Identifier: AGPL-3.0-only
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { Tandem, TandemError, type FullClaimPin, type Measurement } from '../../src/index.js';
import { jointBounds } from '../../src/joint.js';
import { overlapAuthorizedMeasurements } from '../../src/compare.js';
import { scriptedFetch, json, problem, ORIGIN, TOKEN } from '../helpers.js';

const amount = (from_ms: number, to_ms: number, total_milliseconds: number) =>
  ({from_ms, to_ms, total_milliseconds});
const projectId = 'd1000000-0000-4000-8000-000000000001';
const pin = (id: number, allocatedMs: number): FullClaimPin =>
  ({measurementId: 'd1000000-0000-4000-8000-00000000000'+id, projectId, revision:'rev_1', allocatedMs});
function read(p: FullClaimPin, a:number, b:number):Measurement {
  return {...amount(a,b,p.allocatedMs),total_seconds:Math.floor(p.allocatedMs/1000),project_id:p.projectId,
    id:p.measurementId, revision:p.revision, expires_at:'9999-01-01T00:00:00Z', status:'supported',
    superseded:false, provisional:false, metric_definition:'human_productive_time_estimate',
    input_digest:'sha256:inputs', input_cutoff_ms:30000, estimator_version:'v1', policy_id:'strict',
    policy_digest:'sha256:policy'} as Measurement;
}

function windows(n: number) {
  const out = [];
  for (let a=0;a<n;a++) for (let b=a+1;b<=n;b++) out.push({a,b,mask:(1<<b)-(1<<a)});
  return out;
}
function count(x:number) {
  let sum=0;
  while (x) { x &= x-1; sum++; }
  return sum;
}

test('all 16,000 three-window worlds, all absent tuple controls and repeated windows', () => {
  const choices=windows(4);
  let worlds=0, feasible=0;
  for (const a of choices) for (const b of choices) for (const c of choices) {
    const oracle=new Map<string,number[]>();
    for (let clock=0;clock<16;clock++) {
      const key=[a,b,c].map(w=>count(w.mask & clock)).join();
      const extra=count(clock & c.mask & ~(a.mask|b.mask));
      const found=oracle.get(key);
      if (!found) oracle.set(key,[extra,extra]);
      else oracle.set(key,[Math.min(found[0]!,extra), Math.max(found[1]!,extra)]);
      worlds++;
    }
    feasible+=oracle.size;
    for (let i=0;i<=a.b-a.a;i++) for (let j=0;j<=b.b-b.a;j++) for (let k=0;k<=c.b-c.a;k++) {
      const rows=[amount(a.a,a.b,i),amount(b.a,b.b,j),amount(c.a,c.b,k)];
      assert.deepEqual(jointBounds(rows),oracle.get([i,j,k].join()));
    }
  }
  assert.equal(worlds,16_000);
  assert.equal(feasible,9_330);
});

test('331,776 eight-tick worlds match the existing two-pin fast path and tight joint bounds',()=>{
  const choices=windows(8);
  let worlds=0;
  for (const a of choices) for (const b of choices) {
    const oracle=new Map<number,[number,number]>();
    for (let clock=0;clock<256;clock++) {
      const key=10*count(clock&a.mask)+count(clock&b.mask);
      const extra=count(clock & b.mask & ~a.mask);
      const [lo,hi]=oracle.get(key) ?? [extra,extra];
      oracle.set(key,[Math.min(lo,extra),Math.max(hi,extra)]);
      worlds++;
    }
    for (const [key,bounds] of oracle) {
      const left=pin(2,Math.floor(key/10)), right=pin(3,key%10);
      const x=read(left,a.a,a.b),y=read(right,b.a,b.b);
      const pair=overlapAuthorizedMeasurements(left,x,right,y);
      assert.ok(pair.state==='bounded');
      assert.deepEqual([pair.additionalMinMs,pair.additionalMaxMs], bounds);
      assert.deepEqual(jointBounds([x,y]),bounds);
    }
  }
  assert.equal(worlds,331_776);
});

test('a ten-pin fragmented proposal, giant endpoints, zero and contradictory clocks',()=>{
  const zero=[amount(0,2,0),amount(0,2,0)];
  assert.deepEqual(jointBounds(zero),[0,0]);
  assert.equal(jointBounds([...zero,amount(1,3,2)]),undefined);
  const m=Number.MAX_SAFE_INTEGER;
  for (const origin of [0,m-19]) {
    const prior=Array.from({length:9},(_,i)=>amount(origin+1+i*2,origin+2+i*2,1));
    const proposal=amount(origin,origin+19,18);
    assert.deepEqual(jointBounds([...prior,proposal]),[9,9]);
    assert.equal(jointBounds([...prior,proposal,proposal]),undefined);
  }
  assert.deepEqual(jointBounds([amount(0,1,1),amount(1,m,0),amount(0,m,1)]),[0,0]);
});

const left=pin(2,1), right=pin(3,1), proposed=pin(4,3);
const rows=[read(left,1,2),read(right,2,3),read(proposed,0,4)];
const ok=(m:unknown)=>json(200,m);
function setup(data:unknown[]) {
  const {fetch,calls}=scriptedFetch(data.map(ok));
  return {t:new Tandem({baseUrl:ORIGIN, accessToken:TOKEN, fetch}),calls};
}
test('joint makes authorized GETs only and returns one advisory result',async()=>{
  for (const [required,expected] of [[1,'established'],[2,'not_enough_new']] as const) {
    const {t,calls}=setup(rows);
    assert.equal(await t.measurements.joint([left,right],proposed,required),expected);
    assert.deepEqual(calls.map(c=>[c.method,c.headers.get('authorization')]),rows.map(()=>['GET','Bearer '+TOKEN]));
  }
  const {t}=setup([read(left,0,2),read(right,4,6),read(proposed,1,5)]);
  assert.equal(await t.measurements.joint([left,right],proposed,2),'unresolved');
  const one=setup([rows[2]]);
  assert.equal(await one.t.measurements.joint([],proposed,3),'established');
});

test('mixed, incomplete, expired, superseded and inconsistent pins cannot settle the new amount',async()=>{
  for (const patch of [
    {status:'limited'},{status:'unknown'},{provisional:true},{superseded:true},{superseded:undefined},
    {metric_definition:'agent'},{policy_id:'other'},{policy_digest:''},{policy_digest:'mismatch'},
    {estimator_version:'other'},{input_digest:null},{input_digest:'other'},{input_cutoff_ms:1},
    {input_cutoff_ms:undefined},{total_seconds:1},{total_milliseconds:null},{total_milliseconds:0},
    {from_ms:-1},{to_ms:0},{expires_at:'2020-01-01Z'},{expires_at:'invalid'},
  ]) {
    const {t}=setup([{...rows[0],...patch},rows[1],rows[2]]);
    assert.equal(await t.measurements.joint([left,right],proposed,1),'unresolved',JSON.stringify(patch));
  }
  const {t}=setup(rows);
  assert.equal(await t.measurements.joint([{...left,allocatedMs:0},right],proposed,1),'unresolved');
  const cap=setup([]);
  assert.equal(await cap.t.measurements.joint(Array(10).fill(left),proposed,1),'unresolved');
  assert.equal(await cap.t.measurements.joint([],proposed,0),'unresolved');
  assert.equal(cap.calls.length,0);
});

test('revocation, token replacement, expected identity and mutation during reads',async()=>{
  const denied=scriptedFetch([ok(rows[0]),problem(403,'forbidden','Expired'),ok(rows[2])]);
  const client=new Tandem({baseUrl:ORIGIN,accessToken:TOKEN,fetch:denied.fetch});
  await assert.rejects(client.measurements.joint([left,right],proposed,1),
    (e:unknown)=>e instanceof TandemError && e.status===403);
  const changing=setup(rows).t;
  const result=changing.measurements.joint([left,right],proposed,1);
  changing.setAccessToken('new');
  await assert.rejects(result, (e:unknown)=>e instanceof TandemError && e.code==='authorization_changed');
  const moved=setup(rows).t;
  await assert.rejects(moved.measurements.joint([left,{...right,revision:'rev_2'}],proposed,1),
    (e:unknown)=>e instanceof TandemError && e.code==='invalid_response');
  const copy={...left};
  const running=setup(rows).t.measurements.joint([copy,right],proposed,1);
  copy.allocatedMs=0;
  assert.equal(await running,'established');
});

test('the same prior ID cannot represent incompatible windows or amounts',async()=>{
  const {t}=setup([rows[0],read(left,2,3),rows[2]]);
  assert.equal(await t.measurements.joint([left,left],proposed,1),'unresolved');
  const replay=setup([rows[0],rows[0],rows[2]]);
  assert.equal(await replay.t.measurements.joint([left,left],proposed,2),'established');
});
