"""Native Linux integration replay. Takes absolute paths to patched Tandem binary, official Cline 3 CLI, output JSON. No account; replies come from local fixture.
Use in an isolated test environment: setup creates a disposable user service and uninstalls it at the end.
"""
import tempfile, subprocess as sp, shutil, os, sqlite3, json, sys, threading, time
from pathlib import Path
from http.server import BaseHTTPRequestHandler,ThreadingHTTPServer
T,C,out=map(lambda p:Path(p).resolve(),sys.argv[1:])
safe="PRIVATE_TANDEM_CONTENT_CANARY"; prompt="Please complete the PRIVATE_TANDEM_PROMPT_CANARY fixture."
checks={}
def check(k,x):checks[k]=bool(x);return bool(x)
class Local(BaseHTTPRequestHandler):
 n=0
 plain_reply=False
 def log_message(self,*a):pass
 def do_GET(self):
  self.send_response(200);self.end_headers();self.wfile.write(b'{"data":[{"id":"fixture"}]}')
 def do_POST(self):
  inp=json.loads(self.rfile.read(int(self.headers.get("content-length",0))))
  n=Local.n; Local.n+=1
  if Local.n>8:self.send_error(400,"bounded fixture");return
  tool="read_files" if n%2==0 else "submit_and_exit"
  args={"files":[{"path":"sample.txt"}]} if tool=="read_files" else {"summary":"Fixture run completed.", "verified":True}
  self.send_response(200);self.send_header('Content-type','text/event-stream');self.end_headers()
  for delta,stop in [({'role':'assistant','tool_calls':[{'index':0,'id':"call"+str(n),'type':'function','function':{'name':tool,'arguments':json.dumps(args)}}]},None),({},'tool_calls')]:
   # 3.0.61 aborts on the submit tool in this fixture. Test a plain final
   # answer there and require that no extra tool result was inferred.
   if self.plain_reply and tool=="submit_and_exit":
    delta,stop=({},'stop') if stop else ({'role':'assistant','content':'Fixture run completed.'},None)
   chunk={'id':"fx"+str(n),'object':'chat.completion.chunk','model':'fixture','created':int(time.time()),'choices':[{'index':0,'delta':delta,'finish_reason':stop}]}
   self.wfile.write(('data: '+json.dumps(chunk)+'\n\n').encode());self.wfile.flush()
  self.wfile.write(b'data: [DONE]\n\n')
def run():
 with tempfile.TemporaryDirectory(prefix='tandem-cline-receipts-') as temp:
  root=Path(temp);home=root/'home';home.mkdir();a=home/'a';b=home/'b'; a.mkdir();b.mkdir();state=home/'state'; plugins=home/'.cline'/'plugins';plugin=plugins/'tandem.js';bin=root/'bin';bin.mkdir();(bin/'cline').symlink_to(C)
  env={'PATH':str(bin)+':/usr/bin:/bin','HOME':str(home),'XDG_DATA_HOME':str(home/'.local/share'),'XDG_CONFIG_HOME':str(home/'.config'),'XDG_STATE_HOME':str(home/'.local/state'),'TANDEM_HOME':str(home/'.local/share/tandem'),'TANDEM_STATE':str(state),'CLINE_TRUST_WORKSPACE':'1','CLINE_TELEMETRY_DISABLED':'1','DO_NOT_TRACK':'1','TANDEM_NO_LIMITS':'1','TANDEM_NO_BROWSER':'1','HTTP_PROXY':'http://127.0.0.1:1','HTTPS_PROXY':'http://127.0.0.1:1','ALL_PROXY':'http://127.0.0.1:1','NO_PROXY':'localhost,127.0.0.1'}
  def cmd(*args,cwd=a,inp=None):
   z=sp.run([str(v) for v in args],cwd=cwd,env=env,timeout=55,input=inp,stdout=sp.PIPE,stderr=sp.STDOUT,text=True);return z.returncode,z.stdout
  for p in (a,b):cmd('git','init','-q',cwd=p);cmd('git','-c','user.name=fixture','-c','user.email=fixture@example.invalid','commit','--allow-empty','-qm','fixture',cwd=p)
  srv=ThreadingHTTPServer(('127.0.0.1',0),Local);port=srv.server_address[1];th=threading.Thread(target=srv.serve_forever,daemon=True);th.start()
  def read(q):
   c=sqlite3.connect(state/'recorder.sqlite3');r=c.execute(q).fetchall();c.close();return r
  def runcli():
   code,s=cmd(C,'-P','openai-compatible','-m','fixture','--retries','1','--timeout','25','--json','--cwd',a,prompt);return code,[x.get("finishReason") for l in s.splitlines() if l.startswith("{") for x in [json.loads(l)] if x.get("type")=="run_result"]
  version=cmd(C,'--version')[1].strip()
  check('actual_cline_version',version in {'3.0.61','3.0.77'})
  Local.plain_reply=version=='3.0.61'
  check('setup',cmd(T,'setup','--offline','--yes','--only','cline','--no-auto-connect','--no-repo-links')[0]==0 and plugin.is_file())
  original=plugin.read_bytes();check('idempotent_connect',cmd(T,'connect','cline')[0]==0 and plugin.read_bytes()==original)
  check('typed_companion_untouched',not (home/'.cline/hooks').exists())
  cmd(T,'recovery','--enable','--machine');cmd(T,'add',a);cmd(T,'add',b)
  check('local_only_provider_config',cmd(C,'auth','--provider','openai','--apikey','local-fixture','--baseurl',f'http://127.0.0.1:{port}/v1','--modelid','fixture')[0]==0)
  (a/'sample.txt').write_text(safe);positive=runcli();(a/'sample.txt').unlink();missing=runcli()
  # Shut down the fixture. Cline's actual unavailable-provider error must be machine failure, not human intervention.
  srv.shutdown();srv.server_close();lost=runcli()
  ev=read("select event_type,json_extract(body,'$.payload.status') from events where source='cline' order by seq")
  agg=dict(read("select outcome,n from recovery_hooks"))
  check('success_real_host',positive==(0,['completed']));check('missing_file_tool_host_finishes',missing==(0,['completed']))
  check('provider_failure_handled','failed' in [s for _,s in ev]);check('two_successes_one_failure',ev==[('agent.run.start',None),('agent.run.end','completed'),('agent.run.start',None),('agent.run.end','completed'),('agent.run.start',None),('agent.run.end','failed')])
  check('matched_cline_receipts',dict(read("select disposition,count(*) from adapter_outcomes where source='cline' group by 1"))=={'queued':6});check('typed_tool_pass',agg.get('cline read tool completed')==1);check('typed_tool_fail',agg.get('cline read tool failed')==1)
  if Local.plain_reply:
   check('plain_reply_has_no_extra_tool',not any(k.startswith('cline other tool ') for k in agg))
  else:
   check('opaque_submit_not_labeled_success',agg.get('cline other tool unknown')==2)
  check('zero_human',not read("select 1 from events where source='cline' and event_type like 'human.%'"));check('no_private_canaries',not any(safe in v or prompt in v for v, in read("select body from events")))
  # generic recorder compares true project AND physical checkout, while stop alone cannot certify completion.
  c=home/'acopy';cmd('git','-C',a,'worktree','add','--detach',c,'HEAD'); gen=[]
  def generic(phase,cwd):
   val={'version':1,'source':'bridge','phase':phase,'project_path':str(cwd),'session':'same'};return cmd(T,'hook','adapter',inp=json.dumps(val))[0]
  def gread():return read("select event_type,json_extract(body,'$.payload.status') from events where source='adapter-bridge' order by seq")
  generic('start',a);generic('stop',b);generic('stop',c);check('uncorrelated_stops_do_not_close',len(gread())==1)
  generic('start',b);generic('start',c);generic('stop',c);generic('stop',a);generic('stop',b);gt=gread()
  check('same_id_independent_project_and_worktree',gt==[('agent.run.start',None)]*3+[('agent.run.end','unknown')]*3)
  # Disconnected default cannot silently restore; edited plugins and symlinks are kept. No files outside this temp tree.
  check('disconnect_clean',cmd(T,'disconnect','cline')[0]==0 and not plugin.exists())
  foreign=b"// Managed by tandem setup\\n// user owned collision\\n";plugin.write_bytes(foreign)
  check('foreign_setaside_on_connect',cmd(T,'connect','cline')[0]!=0 and plugin.read_bytes()==foreign)
  check('foreign_setaside_on_disconnect',cmd(T,'disconnect','cline')[0]!=0 and plugin.read_bytes()==foreign)
  plugin.unlink();cmd(T,'connect','cline');plugin.write_bytes(original+b'\n// user change\n')
  check('edited_file_preserved_on_disconnect',cmd(T,'disconnect','cline')[0]!=0 and plugin.read_bytes().endswith(b"// user change\n"))
  plugin.unlink();target=root/'untouched.js';target.write_bytes(original);plugin.symlink_to(target)
  check('symlink_preserved_on_connect',cmd(T,'connect','cline')[0]!=0 and plugin.is_symlink() and target.read_bytes()==original)
  check('symlink_preserved_on_disconnect',cmd(T,'disconnect','cline')[0]!=0 and plugin.is_symlink() and target.read_bytes()==original)
  plugin.unlink();cmd(T,'connect','cline');cmd(T,'uninstall','--yes')
  check('uninstall_removes_only_managed',not plugin.exists() and target.read_bytes()==original)
  return {"version":version,"evidence":"native Cline official Linux CLI -> offline Tandem setup plugin -> actual recorder -> SQLite; synthetic loopback model, no provider account","native_runs":{"success":positive,"missing_file":missing,"unavailable_provider":lost},"native_events":ev,"private_aggregates":agg,"generic_project_events":gt,"checks":checks}
if __name__=='__main__':
 result=run();out.write_text(json.dumps(result,indent=2));print(json.dumps({"ok":sum(checks.values()),"n":len(checks),"fail":[k for k,v in checks.items() if not v],"aggregates":result["private_aggregates"]}));sys.exit(not all(checks.values()))
