'use strict';
const {project}=require('../agent-first/lifecycle.cjs');
const nativeId=x=>(typeof x==='string'&&x.length>0&&x.length<=256)||(Number.isSafeInteger(x)&&x>=0);
const pair=(...x)=>JSON.stringify(x);
const TOOL=new Set(['commandExecution','mcpToolCall','dynamicToolCall','webSearch']);
const APPROVALS=new Set(['item/commandExecution/requestApproval','item/fileChange/requestApproval']);
class Capture {
 #enabled; #last=-1; #aliases=new Map(); #requests=new Map(); #rows=[]; #localChoices=new Map(); #dropped=0; #saturated=false;
 constructor({enabled=false}={}){this.#enabled=enabled===true;}
 #alias(...parts){
  const k=pair(...parts);
  if(!this.#aliases.has(k)){if(this.#aliases.size>=4096)throw Error('capture alias capacity');this.#aliases.set(k,'a'+this.#aliases.size);}
  return this.#aliases.get(k);
 }
 #stamp(t){if(!Number.isSafeInteger(t)||t<0||t<this.#last)return false;this.#last=t;return true;}
 #push(r){if(this.#rows.length>=8192)throw Error('capture receipt capacity');this.#rows.push({clock:'owner-client',epoch:'session-clock',source:'codex-terminal',...r});}
 observe(m,t){
   if(!this.#enabled||this.#saturated||!m||!this.#stamp(t))return;
   const p=m.params;
   if(!APPROVALS.has(m.method)&&!['turn/started','turn/completed','item/started','item/completed','serverRequest/resolved'].includes(m.method))return;
   if(!p||!nativeId(p.threadId))return;
   try {
     const session=this.#alias('thread',p.threadId);
     if(['turn/started','turn/completed'].includes(m.method)&&nativeId(p.turn?.id)){
       const activation=this.#alias('turn',p.threadId,p.turn.id);
       this.#push({id:activation,session,activation,operation:activation,phase:m.method==='turn/started'?'start':'end',kind:'run',t});
     } else if(['item/started','item/completed'].includes(m.method)&&nativeId(p.turnId)&&nativeId(p.item?.id)&&TOOL.has(p.item.type)){
       const activation=this.#alias('turn',p.threadId,p.turnId);
       const id=this.#alias('item',p.threadId,p.turnId,p.item.id,p.item.type);
       this.#push({id,session,activation,operation:id,phase:m.method==='item/started'?'start':'end',kind:'tool',t});
     } else if(APPROVALS.has(m.method)&&nativeId(m.id)&&nativeId(p.turnId)&&nativeId(p.itemId)){
       const activation=this.#alias('turn',p.threadId,p.turnId);
       const id=this.#alias('request',m.id);
       const previous=this.#requests.get(id);
       if(previous){
         if(previous.session!==session||previous.activation!==activation||previous.item!==p.itemId||previous.method!==m.method){
           previous.disputed=true;
           this.#rows=this.#rows.filter(r=>r.operation!==id);
           this.#dropped++;
         }
         return;
       }
       this.#requests.set(id,{id,session,activation,item:p.itemId,method:m.method,decided:false,closed:false,disputed:false});
       this.#push({id,operation:id,session,activation,phase:'start',kind:'wait',t});
     } else if(m.method==='serverRequest/resolved'&&nativeId(p.requestId)){
       const id=this.#aliases.get(pair('request',p.requestId));
       const req=this.#requests.get(id);
       if(!req||req.closed||req.disputed||req.session!==session)return;
       req.closed=true;
       this.#push({id,operation:id,session,activation:req.activation,phase:'end',kind:'wait',t});
     }
   } catch(e){
     if(!String(e.message).startsWith('capture '))throw e;
     this.#saturated=true;this.#dropped++;
   }
 }
 // Call only after this owned terminal sees a locally entered choice from its interactive TTY.
 // An inbound JSON-RPC message, programmatic flag or auto-approval must never invoke this.
 recordOwnerDecision(requestId,decision,t){
   if(!this.#enabled||this.#saturated||!nativeId(requestId)||!['accept','decline','cancel'].includes(decision)||!this.#stamp(t))return false;
   const req=this.#requests.get(this.#aliases.get(pair('request',requestId)));
   if(!req||req.closed||req.decided||req.disputed)return false;
   if(this.#rows.length>=8192){this.#saturated=true;this.#dropped++;return false;}
   req.decided=true;
   this.#localChoices.set(req.id+'-choice',decision);
   this.#push({id:req.id+'-choice',operation:req.id,session:req.session,activation:req.activation,phase:'point',kind:'decision',target:req.id,origin:'explicit',t});
   return true;
 }
 withdraw(){this.#enabled=false;this.#rows=[];this.#aliases.clear();this.#requests.clear();this.#localChoices.clear();this.#dropped=0;this.#saturated=false;}
 summary(){
   const z=project(this.#rows,{nativeUiSources:['codex-terminal']});
   return {mode:this.#enabled?'private-shadow':'not-capturing',clock:'local receipt time; tool outstanding is not CPU execution',
    turnWindows:z.envelopes,toolWindows:z.segments,approvalWindows:z.waits,humanActionPoints:z.points.map(x=>({...x,choice:this.#localChoices.get(x.id)})),
    missingBoundaries:z.incompleteOperations,ambiguousReceipts:z.invalidReceipts+z.ambiguousOperations+this.#dropped,truncated:this.#saturated,
    officialMinutesChanged:0};
 }
}
module.exports={Capture};
