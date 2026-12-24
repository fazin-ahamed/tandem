// SPDX-License-Identifier: AGPL-3.0-only
'use strict';
const {PassThrough}=require('node:stream');
const {test}=require('node:test');
const assert=require('node:assert/strict');
const {mkdtempSync,readFileSync,rmSync,statSync,writeFileSync}=require('node:fs');
const {join}=require('node:path');
const {tmpdir}=require('node:os');
const {proxy,tap}=require('./proxy.cjs');
const fixture=`
const f=(method,params)=>process.stdout.write(JSON.stringify({method,params})+'\\n');
f('turn/started',{threadId:'private-a',turn:{id:'turn'}});
f('turn/started',{threadId:'private-second',turn:{id:'turn'}});
f('item/started',{threadId:'private-a',turnId:'turn',item:{id:'tool',type:'commandExecution',command:'secret-script'}});
f('item/completed',{threadId:'private-a',turnId:'turn',item:{id:'tool',type:'commandExecution',aggregatedOutput:'secret-result'}});
f('turn/completed',{threadId:'private-a',turn:{id:'turn'}});
`;
test('pass through exact bytes; observe framing and reject oversized messages',async()=>{
 const got=[],chunks=[];
 const t=tap(x=>got.push(x),28);t.on('data',x=>chunks.push(x));
 const closed=new Promise(r=>t.on('end',r));
 const body=Buffer.from('{"k":"é"}\n'+('x'.repeat(30))+'\n{"k":2}\n');
 for(const b of body)t.write(Buffer.of(b)); t.end();await closed;
 assert.deepEqual(got,[{k:'é'},{k:2}]); assert.deepEqual(Buffer.concat(chunks),body);
});
test('subprocess emits raw only to its intended client; exclusive private summary',async()=>{
 const tmp=mkdtempSync(join(tmpdir(),'tandem-proxy-test-')),out=join(tmp,'preview.json');
 try{
  const run=()=>{const input=new PassThrough(),output=new PassThrough(),diagnostics=new PassThrough(),chunks=[];
   output.on('data',x=>chunks.push(x));diagnostics.resume();input.end();
   const p=proxy({binary:process.execPath,args:['-e',fixture],out,input,output,diagnostics});return {p,chunks};};
  const {p,chunks}=run();const r=await p.done;
  assert.deepEqual(r,{code:0,signal:null,outputWritten:true});
  const raw=Buffer.concat(chunks).toString();
  assert.match(raw,/secret-script/);
  const s=readFileSync(out,'utf8'),z=JSON.parse(s);
  assert(!s.includes('secret'));assert(!s.includes('private-second'));assert.equal(z.skippedOtherThreads,1);
  assert.equal(z.humanActionPoints.length,0);assert.equal(z.officialMinutesChanged,0);
  if(process.platform!=='win32')assert.equal(statSync(out).mode&0o777,0o600);
  writeFileSync(out,'existing');
  await assert.rejects(run().p.done,{code:'EEXIST'});
  assert.equal(readFileSync(out,'utf8'),'existing');
 }finally{rmSync(tmp,{recursive:true,force:true});}
});
