// SPDX-License-Identifier: AGPL-3.0-only
// Only a loopback scripted Pi provider and an unavailable OpenCode model.
// Every command gets an empty home. No personal configuration or credentials.
'use strict';
const {runPi}=require('../terminal-pilot/pi-fixture.cjs');
const {mkdtempSync, mkdirSync, rmSync, readFileSync, writeFileSync} = require('node:fs');
const {join,resolve,dirname} = require('node:path');
const {tmpdir} = require('node:os');
const {execFileSync,spawnSync} = require('node:child_process');
const {DatabaseSync} = require('node:sqlite');
const assert = require('node:assert/strict');

const [recorder,pi,openCode]=process.argv.slice(2,5).map(x=>resolve(x));
const baseline=process.argv[5]==='--beta24';
const pin='55f9b910909f9185badccf0db168e5301c2b13ce';
if(!openCode) throw Error('Supply three paths: tandem, pi, opencode2');
function prepare(source, template, path, {env,work}) {
  execFileSync('git',['init','-q'],{env,cwd:work});
  if(baseline) assert.match(execFileSync(recorder,['--version'],{env,cwd:work,encoding:'utf8'}),/v3\.0\.0-beta\.24/);
  execFileSync(recorder,baseline?['recovery','--enable']:['recovery','--enable','--machine'],{env,cwd:work});
  const body=baseline?execFileSync('git',['show',pin+':apps/adapters/'+template],{cwd:__dirname,env,encoding:'utf8'}):
    readFileSync(join(__dirname,'../../apps/adapters/',template),'utf8');
  mkdirSync(dirname(path),{recursive:true});
  writeFileSync(path,body.replace('__TANDEM_COMMAND__',JSON.stringify([recorder,'hook',source,'--managed'])),{mode:0o600});
  return path;
}
function inspect(source,{env,work},expect) {
  const db=new DatabaseSync(join(env.HOME,'.local/share/tandem/state/recorder.sqlite3'),{readOnly:true});
  try {
    const events=db.prepare('SELECT source,event_type,body FROM events ORDER BY seq').all();
    const counts=Object.fromEntries(db.prepare('SELECT outcome,n FROM recovery_hooks').all().map(x=>[x.outcome,x.n]));
    if(baseline) {
      assert.deepEqual(events.map(x=>x.event_type),source==='pi'?['agent.run.start','agent.run.end']:[]);
      assert.equal(counts[expect],undefined);
      console.log(JSON.stringify({version:'beta.24',source,events:events.length,counts}));
      return;
    }
    const report=JSON.parse(execFileSync(recorder,['doctor','--sources-json'],{env,cwd:work}));
    assert.equal(report.ledger_visibility,'unknown');
    assert.equal(report.project_activity.find(x=>x.source===source)?.queued,1);
    assert.deepEqual(events.map(x=>[x.source,x.event_type]),[[source,'agent.run.start'],[source,'agent.run.end']]);
    assert.equal(JSON.parse(events[1].body).payload.status, source==='pi'?'completed':'failed');
    if (source==='pi') {
      assert.equal(counts['pi input_tokens'],12);
      assert.equal(counts['pi output_tokens'],4);
    }
    assert.equal(counts[expect],1,JSON.stringify(counts));
    assert.doesNotMatch(JSON.stringify(events),/fixture-reached-|tandem-fixture|local-only|tandem_summary/);
    console.log(JSON.stringify({source,events:events.length,counts}));
  } finally {db.close();}
}
async function main(){
  for(const missingFile of [false,true]){
    const result=await runPi(()=>{}, {binary:pi,missingFile,
      prepare:ctx=>prepare('pi','tandem.ts',join(ctx.agent,'tandem.ts'),ctx),
      inspect:ctx=>inspect('pi',ctx,'pi read tool '+(missingFile?'failed':'completed'))});
    assert.equal(result.status.code,0);
    assert.equal(result.provider.requests,2);
    assert.equal(result.provider.markerInOutput,!missingFile);
  }
  const home=mkdtempSync(join(tmpdir(),'tandem-open-'));
  try {
    const work=join(home,'project');
    mkdirSync(work);
    const env={HOME:home,TMPDIR:home,PATH:process.env.PATH,OPENCODE_DISABLE_AUTOUPDATE:'1',
      OPENCODE_DISABLE_MODELS_FETCH:'1',HTTPS_PROXY:'http://127.0.0.1:9',HTTP_PROXY:'http://127.0.0.1:9',
      NO_PROXY:'localhost,127.0.0.1'};
    const plugin=baseline?'tandem.js':'tandem-recorder/server.js';
    prepare('opencode',baseline?'opencode.js':'opencode-v2.js',join(home,'.config/opencode/plugins',plugin),{work,env});
    const result=spawnSync(openCode,['run','--standalone','--format','json','--model','tandem-fixture/local-only','synthetic'],{env,cwd:work,timeout:20000,encoding:'utf8'});
    assert.match(result.stdout,/provider.no-route/);
    inspect('opencode',{work,env},'opencode run failed');
  } finally { rmSync(home,{force:true,recursive:true}); }
}
main().catch(e=>{console.error(e);process.exitCode=1;});
