'use strict';
const test = require('node:test');
const assert = require('node:assert/strict');
const { spawnSync } = require('node:child_process');
const { resolve } = require('node:path');
const { createPilot, example } = require('./reviewer-dry-run.cjs');
const deny = f => assert.throws(f, /unavailable/);
const member = 1, org = 4;
const approved = () => {
  const p = createPilot(example());
  const v = p.preview(member, org, 10, 70);
  p.decide(member, v, 'approve', 10);
  return p;
};
test('pending, declined, wrong tenant, and expired produce the same unavailable result', () => {
  const p = createPilot(example()); deny(() => p.read(org, 8));
  const v = p.preview(member, org, 10, 70); deny(() => p.read(org, 12));
  p.decide(member, v, 'decline', 13); deny(() => p.read(org, 14));
  const z = approved(); deny(() => z.read(org + 1, 15)); deny(() => z.read(org, 70));
});
test('read is exactly the preview, not whatever later appeared in source input', () => {
  const src = example(), p = createPilot(src), v = p.preview(member, org, 10, 70);
  src.totalCreditedMs = 1; src.notices[0].start = 0;
  let v2 = JSON.parse(JSON.stringify(v)); deny(() => p.decide(member, v2, 'approve', 10));
  p.decide(member, v, 'approve', 10);
  assert.deepEqual(p.read(org, 20), v.packet); deny(() => p.read(org, 9));
});
test('only one project/measurement/revision/root; preserve disjoint affected windows', () => {
  const p = approved(), x = p.read(org, 20);
  assert.deepEqual(x.affectedWallWindowsMs, [[1000,7000],[10000,14000]]);
  assert.equal(x.affectedWallMs, 10000); assert.equal(x.officialCreditedMs, 2000);
  assert.equal(x.disputedOfficialCreditMs, null); assert.equal(x.unaffectedOfficialCreditMs, null);
  assert.deepEqual(x.coverage, ['partial']); assert.equal(x.intentAssessment, 'not_assessed');
  assert.equal(JSON.stringify(x).includes('other_project'), false);
});
test('a missing strict total is null, not zero; zero is allowed', () => {
  for (const v of [0,null]) { let s=example(); s.totalCreditedMs=v; const p=createPilot(s);
    assert.equal(p.preview(1,4,0,8).packet.officialCreditedMs,v); }
});
test('unsupported or benign-only source does not manufacture a review case', () => {
  for(const cause of ['capture_gap','exact_retry','optional_signal_declined']){
    let s=example(); s.notices=[{...s.notices[0],cause}]; const p=createPilot(s);
    assert.equal(p.disposition().status,cause==='exact_retry'?'accounting_only':'insufficient_evidence');
    deny(()=>p.preview(1,4,0,8));
  }
});
test('revocation stops future reads; previously seen packet is not erased', () => {
  const p=approved(), copy=p.read(org, 20);p.revoke(member, 21);
  deny(()=>p.read(org,22));deny(()=>p.resolve(org,'cannot_determine',22));
  assert.equal(copy.affectedWallMs,10000);
});
test('new owner preview invalidates old one; one grant cannot approve a different snapshot', () => {
  const p=createPilot(example()), q=createPilot({...example(),scope:{...example().scope,revision:8}});
  const v=p.preview(member,org,0,60), fresh=p.preview(member,org,1,61);
  deny(()=>p.decide(member,v,'approve',2));deny(()=>q.decide(member,fresh,'approve',2));
  deny(()=>p.decide(member+1,fresh,'approve',2));deny(()=>p.decide(member,fresh,'approve',61));
});
test('reject unknown fields, unsafe windows, numbers and ambiguous data at ingestion', () => {
  for(const change of [s=>s.raw='unneeded',s=>s.notices[0].command='discard',
      s=>s.notices[0].end=90001,s=>s.totalCreditedMs=NaN,s=>s.scope.project='untrusted-id',
      s=>s.coverage=['names and passwords'],s=>s.notices[0].end=s.notices[0].start]){
    const s=example();change(s);assert.throws(()=>createPilot(s),/invalid/);}
});
test('decisions are constrained; no person fraud score, payout action, outreach or free text', () => {
 const p=approved();deny(()=>p.resolve(org,'ban',21));const x=p.resolve(org,'cannot_determine',21);
 assert.deepEqual(x,{caseId:8,measurementId:12,revision:7,outcome:'cannot_determine',officialTimeChangeMs:0,accountAction:'none'});
 deny(()=>p.resolve(org,'note_discrepancy',22));
});
test('scripted reviewer journeys invoke the actual terminal program', () => {
 for (const [keys, exists, absent] of [
   ['decline\n','Declined. No reviewer packet.', 'REVIEWER COPY'],
   ['approve\ncannot_determine\n','Recorded rehearsal outcome: cannot_determine','account risk score'],
   ['approve\nclose_without_action\n','Recorded rehearsal outcome: close_without_action','raw transcript'],
   ['approve\nnote_discrepancy\n','Recorded rehearsal outcome: note_discrepancy','raw transcript'],
   ['typo\n','No permission. Nothing shared.','REVIEWER COPY']
 ]) {
  const r=spawnSync(process.execPath,[resolve(__dirname,'reviewer-dry-run.cjs'),'--demo'],{input:keys,encoding:'utf8'});
  assert.equal(r.status,0,r.stderr);assert.match(r.stdout,new RegExp(exists));assert.equal(r.stdout.includes(absent),false);
 }
});
test('a second preview cannot erase a completed disposition or let a different reader re-adjudicate', () => {
 const p=approved();const a=p.resolve(4,'close_without_action',20);
 const v=p.preview(1,5,21,70); p.decide(1,v,'approve',22); assert.equal(p.read(5,23).revision,7);
 deny(()=>p.resolve(5,'note_discrepancy',24)); assert.equal(a.outcome,'close_without_action');
});
test('wrong recipient cannot advance this rehearsal clock for the approved reviewer',()=>{
 const p=approved();deny(()=>p.read(9,999999));assert.equal(p.read(4,20).revision,7);
});
