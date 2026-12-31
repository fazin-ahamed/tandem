// SPDX-License-Identifier: AGPL-3.0-only
import test from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdtempSync, mkdirSync, writeFileSync, readFileSync, existsSync, rmSync } from 'node:fs';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { setTimeout as pause } from 'node:timers/promises';
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StreamableHTTPClientTransport } from '@modelcontextprotocol/sdk/client/streamableHttp.js';

const recorder = process.env.TANDEM_BINARY || resolve(import.meta.dirname,'../../target/debug/tandem');
async function fixture(t) {
  const root = mkdtempSync(join(tmpdir(),'tandem cloud '));
  mkdirSync(join(root,'.git'));
  const sent = [];
  const server = createServer(async (req,res) => {
    let body = '';
    for await (const chunk of req) body += chunk;
    assert.equal(req.url,'/api/v1/agent-runs');
    assert.equal(req.headers.authorization,'Bearer tdm_fixture');
    assert.equal(req.method,'POST');
    assert.doesNotMatch(body,/canary|tdm_|session_id|cwd|input|output|prompt/);
    sent.push(JSON.parse(body));
    res.writeHead(sent.length === 1 ? 503 : 202).end();
  });
  server.listen(0,'127.0.0.1');
  await once(server,'listening');
  t.after(() => {
    server.close();
    rmSync(root,{recursive:true,force:true});
  });
  const env = {
    PATH:process.env.PATH, HOME:root, TMPDIR:root, TANDEM_HOME:join(root,'data'),
    TANDEM_AGENT_KEY:'tdm_fixture', TANDEM_AGENT_URL:'http://127.0.0.1:'+server.address().port+'/api/v1/agent-runs',
    CLAUDE_PROJECT_DIR:root, CLAUDE_CODE_REMOTE:'true',
  };
  const setup = (...args) => execFileSync(recorder,['cloud',...args],{cwd:root,env,stdio:'pipe'});
  return {root,env,sent,setup};
}

for (const [host,dir,config] of [
  ['claude','.claude','settings.json'], ['cursor','.cursor','hooks.json'], ['copilot','.github/hooks','tandem.json'],
]) {
  test(host+' preserves other hooks and sends a single sanitized turn on retry', async t => {
    const {root,env,sent,setup} = await fixture(t);
    const cursor = host === 'cursor';
    const start = cursor ? 'beforeSubmitPrompt' : 'UserPromptSubmit';
    const end = cursor ? 'stop' : 'Stop';
    const other = {command:'other-hook'};
    const original = {hooks:{[start]:[other]}};
    if (host !== 'claude') original.version = 1;
    const path = join(root,dir,config);
    mkdirSync(join(root,dir),{recursive:true});
    writeFileSync(path, JSON.stringify(original));
    setup(host);
    const first = readFileSync(path,'utf8');
    setup(host);
    assert.equal(readFileSync(path,'utf8'),first);
    const hooks = JSON.parse(first).hooks;
    assert.equal(hooks[start].length,2);
    const script = join(root,dir,'tandem-cloud.mjs');
    assert.doesNotMatch(first + readFileSync(script,'utf8'),/tdm_fixture/);
    async function hook(phase,extra={},vars={}) {
      const entry = hooks[phase].at(-1);
      const command = entry.hooks?.[0].command ?? entry.command;
      const child = spawn('/bin/sh',['-c',command],{cwd:root,env:{...env,...vars}});
      let out = '',err = '';
      child.stdout.on('data',chunk => out += chunk);
      child.stderr.on('data',chunk => err += chunk);
      child.stdin.end(JSON.stringify({hook_event_name:phase,session_id:'canary',generation_id:'canary',
        prompt:'canary',tool_input:'canary',tool_output:'canary',...extra}));
      const [code] = await once(child,'close');
      assert.equal(code,0,err);
      assert.equal(err,'');
      if (cursor) assert.deepEqual(JSON.parse(out),phase===start?{continue:true}:{});
      else assert.equal(out,'');
    }
    if (host === 'claude') {
      await hook(start,{}, {CLAUDE_CODE_REMOTE:'false'});
      await hook(end);
    }
    if (!cursor) {
      await hook(start);
      await hook('SessionEnd');
      await hook(end);
    }
    if (cursor) await hook(start,{}, {TANDEM_AGENT_KEY:''});
    await hook(start,{agent_id:'canary-child'});
    await hook(end);
    assert.equal(sent.length,0);
    await hook(start);
    if (host === 'claude') await hook('Interrupt',{prompt_id:'older'});
    await hook(cursor?'postToolUseFailure':'PostToolUseFailure',{tool_name:'Read',duration:5});
    await hook(cursor?'postToolUse':'PostToolUse',{tool_name:'canary-tool'});
    await hook(end,{status:'completed'});
    await hook(end);
    assert.equal(sent.length,2);
    assert.deepEqual(sent[0],sent[1]);
    assert.equal(sent[0].provider,host+'-cloud');
    assert.equal(sent[0].status,'completed');
    assert.deepEqual(sent[0].tools.map(v=>[v.tool,v.result]),[['read','error'],['other','ok']]);
    if (host === 'claude') {
      await hook(start,{prompt_id:'canary-next'});
      await hook('Interrupt',{prompt_id:'canary-next'});
      assert.equal(sent[2].status,'interrupted');
    }
    setup(host,'--remove');
    assert.deepEqual(JSON.parse(readFileSync(path)),original);
    assert.equal(existsSync(script),false);
  });
}

test('setup refuses to overwrite an edited plugin',async t => {
  const {root,setup}=await fixture(t);
  setup('amp');
  const path=join(root,'.amp/plugins/tandem-cloud.ts');
  writeFileSync(path,'user changes');
  assert.throws(()=>setup('amp'));
  assert.throws(()=>setup('amp','--remove'));
  assert.equal(readFileSync(path,'utf8'),'user changes');
});

test('Amp ignores nested turns and repeated or mismatched completions',async t => {
  const {root,env,sent,setup}=await fixture(t);
  setup('amp');
  const plugin=join(root,'.amp/plugins/tandem-cloud.ts');
  const path=join(root,'load.mjs');
  writeFileSync(path,readFileSync(plugin));
  const {default: install}=await import(pathToFileURL(path));
  const previous = [process.env.TANDEM_AGENT_KEY,process.env.TANDEM_AGENT_URL];
  process.env.TANDEM_AGENT_KEY=env.TANDEM_AGENT_KEY;
  process.env.TANDEM_AGENT_URL=env.TANDEM_AGENT_URL;
  t.after(()=>['TANDEM_AGENT_KEY','TANDEM_AGENT_URL'].forEach((key,i)=>{
    if(previous[i]===undefined) delete process.env[key]; else process.env[key]=previous[i];
  }));
  const hooks={};
  install({on:(event,fn)=>{hooks[event]=fn;}});
  const event={thread:{id:'canary-thread'},id:'canary-message',status:'done',tool:'edit_file',toolUseID:'canary',output:'canary'};
  const start=parent=>hooks['agent.start'](event,{thread:{parentThreadID:async()=>parent}});
  await start('parent');
  await hooks['agent.end'](event);
  await start(null);
  await hooks['agent.end']({...event,id:'other'});
  assert.equal(sent.length,0);
  hooks['tool.call'](event);
  hooks['tool.result'](event);
  hooks['tool.result'](event);
  await pause(5);
  await hooks['agent.end'](event);
  await hooks['agent.end'](event);
  assert.equal(sent.length,2);
  assert.deepEqual(sent[0],sent[1]);
  assert.equal(sent[0].provider,'amp-orb');
  assert.equal(sent[0].tools.length,1);
  assert.equal(sent[0].tools[0].tool,'edit');
  let resolveParent;
  const started = start(new Promise(resolve => { resolveParent = resolve; }));
  await pause(5);
  const stopped = hooks['agent.end']({...event, status:'cancelled'});
  resolveParent(null);
  await Promise.all([started, stopped]);
  assert.equal(sent.length,3);
  assert.equal(sent[2].status,'interrupted');
  setup('amp','--remove');
  assert.equal(existsSync(plugin),false);
});

test('managed Codex validates auth, checkout, arguments, call and turn identity via MCP',async t => {
  const {root,env,sent}=await fixture(t);
  const token='testing-only-'.repeat(4);
  const child=spawn(process.execPath,['codex.mjs'],{cwd:import.meta.dirname,
    env:{...env,PORT:'0',TANDEM_CHECKOUT:root,TANDEM_HOOK_TOKEN:token},stdio:['ignore','pipe','inherit']});
  t.after(()=>child.kill());
  const [output]=await once(child.stdout,'data',{signal:AbortSignal.timeout(10000)});
  const url=new URL('http://'+String(output).trim().split(' ').at(-1)+'/mcp');
  const headers={authorization:'Bearer '+token};
  for(const bad of [{},{...headers,origin:'https://untrusted.test'}]) {
    assert.equal((await fetch(url,{method:'POST',headers:bad})).status,401);
  }
  const client=new Client({name:'fixture',version:'1'});
  await client.connect(new StreamableHTTPClientTransport(url,{requestInit:{headers}}));
  t.after(()=>client.close());
  const {tools}=await client.listTools();
  assert.deepEqual(tools.map(v=>v.name),['record_agent_event']);
  const config=JSON.parse(readFileSync(join(import.meta.dirname,'codex-hooks.json')));
  function call(event,extra={}) {
    const {tool,input}=config.hooks[event][0].hooks[0];
    const params={session_id:'canary',turn_id:'canary-turn',cwd:root,tool_name:'shell_command',tool_use_id:'canary-op'};
    const args=Object.fromEntries(Object.entries(input).map(([k,v])=>[k,v.startsWith('$')?params[v.slice(2,-1)]:v]));
    return client.callTool({name:tool,arguments:{...args,...extra}});
  }
  assert.equal((await call('UserPromptSubmit',{prompt:'canary'})).isError,true);
  await call('UserPromptSubmit',{cwd:root+'/other'});
  await call('Stop');
  await call('UserPromptSubmit');
  await call('Stop',{turn:'other'});
  await call('PostToolUse');
  await call('PostToolUse');
  assert.equal(sent.length,0);
  assert.deepEqual((await call('Interrupt')).content,[{type:'text',text:'{}'}]);
  await call('Stop');
  assert.equal(sent.length,2);
  assert.deepEqual(sent[0],sent[1]);
  assert.equal(sent[0].provider,'codex-cloud');
  assert.equal(sent[0].status,'interrupted');
  assert.deepEqual(sent[0].tools.map(v=>v.tool),['shell']);
});

test('Capy pairs top-level turns locally or uploads a scoped cloud turn and safely removes its bundle', async t => {
  const {root,env,setup,sent} = await fixture(t);
  setup('capy');
  setup('capy');
  const dir = join(root,'.capy/tandem');
  const manifest = JSON.parse(readFileSync(join(dir,'plugin.json')));
  const file = join(dir,manifest.extensions['ai.capy'].hooks);
  const js = readFileSync(file,'utf8').replace('import { definePlugin } from "@capy/plugin-sdk";','const definePlugin = x => x;');
  const {default:{hooks}} = await import('data:text/javascript;base64,' + Buffer.from(js).toString('base64'));
  const local = [];
  const ctx = {
    repoDir:root, threadId:'private-canary', rootThreadId:'private-canary', machineKind:'device', pluginDataDir:join(root,'scratch'),
    async exec(binary, args, {input}) {
      if (binary === 'tandem') {
        assert.deepEqual(args,['hook','capy','--managed']);
        local.push(JSON.parse(input));
        return;
      }
      assert.equal(binary,'bash');
      assert.doesNotMatch(JSON.stringify(args), /tdm_fixture/);
      const child = spawn(binary,args,{cwd:root,env,stdio:['pipe','inherit','inherit']});
      child.stdin.end(input);
      assert.equal((await once(child,'exit'))[0],0);
    },
  };
  await hooks.userPrompt({text:'canary'}, {...ctx,parentThreadId:'other'});
  await hooks.userPrompt({text:'canary'},ctx);
  await hooks.stop({text:'canary'},ctx);
  assert.deepEqual(local.map(e=>e.hook_event_name),['start','stop']);
  assert.equal(local[0].session_id,local[1].session_id);
  assert.doesNotMatch(JSON.stringify(local),/canary/);
  ctx.machineKind='cloud';
  await hooks.stop({},ctx);
  await hooks.userPrompt({text:'canary'},ctx);
  await pause(10);
  await hooks.stop({text:'canary'},ctx);
  await hooks.stop({},ctx);
  assert.equal(sent.length,2);
  assert.deepEqual(sent[0],sent[1]);
  assert.equal(sent[0].provider,'capy-cloud');
  setup('capy','--remove');
  assert.equal(existsSync(file),false);
});
