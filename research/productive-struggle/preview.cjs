// SPDX-License-Identifier: AGPL-3.0-only
'use strict';
const fs=require('node:fs');
const {normalizeTerminalPreview}=require('./harness.cjs');
const {buildEvidence,explainEvidence}=require('./evidence.cjs');
const scope={captureId:'capture-preview',clockEpoch:'epoch-preview',taskId:null};
const owner='builder-preview';
const COMMON={type:'decision',actor:owner,project:'project-demo',revision:'revision-a',question:'question-1',targetKind:'check'};
function demo() {
 const s={...scope,taskId:'demo-task'};
 const terminal={source:'pi-terminal',scope:s,windows:[{kind:'agent-envelope',startMs:0,endMs:480000},{kind:'tool-in-flight',activation:'agent',operation:'tool0',startMs:500,endMs:10000,outcome:'failed'}],diagnostics:{nativeProcessExit:0}};
 const ownerUiReceipts=[
 {...COMMON,scope:s,id:'decision-1',action:'reject',effect:'change-approach',target:'check-c',atMs:22000},
 {...COMMON,scope:s,id:'decision-2',action:'request-check',effect:'test-hypothesis',target:'check-d',atMs:57000},
 ];
 return 'Fictional demonstration. Owned decision receipts are scripted, not live.\n'+explainEvidence(buildEvidence({scope:s,subject:owner,terminal,ownerUiReceipts}));
}
function readPreview(path) {
 const fd=fs.openSync(path,'r');
 try {
  if(!fs.fstatSync(fd).isFile())throw new TypeError('Expected a regular local preview file');
  const bytes=Buffer.alloc(2*1024*1024+1);
  let read=0;
  for(let n;read<bytes.length&&(n=fs.readSync(fd,bytes,read,bytes.length-read,null));)read+=n;
  if(read===bytes.length)throw new RangeError('Preview exceeds 2 MiB');
  return JSON.parse(bytes.toString('utf8',0,read));
 } finally {fs.closeSync(fd);}
}
function main(args) {
 if(args.length===1&&args[0]==='--demo')return demo();
 if(args.length===2&&args[0]==='--terminal') {
  const terminal=normalizeTerminalPreview(readPreview(args[1]),scope);
  return explainEvidence(buildEvidence({scope,subject:owner,terminal}));
 }
 throw new TypeError('Use --demo or --terminal LOCAL_PREVIEW_JSON');
}
if(require.main===module) {
 try { console.log(main(process.argv.slice(2))); }
 catch {console.error('No preview produced. Use --demo or --terminal with a supported local preview JSON (up to 2 MiB).');process.exitCode=1;}
}
module.exports={main};
