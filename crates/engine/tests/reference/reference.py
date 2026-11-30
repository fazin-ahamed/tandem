# SPDX-License-Identifier: AGPL-3.0-only
# Copied verbatim from Tandem PRD/TRD v3 section 20. generate.py uses it as the oracle for the Rust engine.
from collections import defaultdict
from dataclasses import dataclass
import random

@dataclass(frozen=True, order=True)
class Human:
    project: str
    task: str = ''
    role: str = 'other'  # direction, evaluation, other
    qualified: bool = True

@dataclass(frozen=True, order=True)
class Opportunity:
    project: str
    task: str
    lane: str = 'agent'  # waiting or agent

# Input: already normalized, source-validated one-second observations.
# No raw events, evidence interpretation, or clock trust are implemented here.
def compute(human, opportunities, closed, blocked=(), policy='strict', day=86400):
    if policy not in {'strict','attended','delegated'}: raise ValueError(policy)
    ledger, support, slots = {}, defaultdict(list), defaultdict(list)
    blocked = set(blocked)  # e.g. pause, unrelated, or unresolved scope
    for s, observations in sorted(human.items()):
        observations = set(observations)
        if s in blocked or len({o.project for o in observations}) != 1: continue
        q = {o for o in observations if o.qualified}
        if not q: continue
        project = next(iter(q)).project
        ledger[s] = (project, 'human')
        # Ambiguous task or role: keep human credit, don't fund an allowance.
        if len(q)==1 and len(observations)==1:
            o = next(iter(q))
            if o.task: support[(project,o.task)].append((s,o.role))
    if policy=='strict': return ledger
    for s, observations in sorted(opportunities.items()):
        if s in human or s in blocked: continue  # even unqualified human occupancy
        obs = set(observations)
        if len(obs)!=1: continue  # no arbitrary cross-task tie-break
        o = next(iter(obs))
        if o.lane not in {'waiting','agent'}: raise ValueError(o.lane)
        if o.lane=='agent' and policy!='delegated': continue
        if (o.project,o.task) in closed:
            slots[(o.project,o.task)].append((s,o.lane))
    proposed = []
    for key, vals in sorted(slots.items()):
        hv = support[key]
        p = [s for s,r in hv if r=='direction']
        r = [s for s,r in hv if r=='evaluation']
        if not p or not r: continue
        # Conservative reference: only slots bracketed by direction and evaluation.
        vals = [(s,l) for s,l in vals if min(p)<s<max(r)]
        if not vals: continue
        # Support must be local to this bracket; each role is disjoint.
        hv = [(s,role) for s,role in hv if min(p)<=s<=max(r)]
        budget = min(len(hv)//4, 2*min(sum(role=='direction' for s,role in hv),
                     sum(role=='evaluation' for s,role in hv)), 600)
        for lane, rate in [('waiting',2),('agent',4)]:
            seconds = [s for s,l in vals if l==lane]
            n = min(budget, len(seconds)//rate)
            proposed += [(s,key[0],lane) for s in seconds[:n]]
            budget -= n
    day_used=defaultdict(int)
    for s,project,lane in sorted(proposed):
        assert s not in ledger
        if day_used[s//day] < 1800:
            ledger[s]=(project,lane); day_used[s//day]+=1
    return ledger

def span(start,end,item): return {s:[item] for s in range(start,end)}
def count(ledger,p=None,kind=None):
    return sum((p is None or v[0]==p) and (kind is None or v[1]==kind) for v in ledger.values())
def fixtures():
    key=('A','x'); D=Human('A','x','direction'); R=Human('A','x','evaluation'); A=Opportunity('A','x')
    h=span(0,900,D)|span(2700,3600,R); a=span(900,2700,A)
    closed={key}
    checks=[]
    def check(name,cond):
        assert cond,name
        checks.append(name)
    strict=compute(h,a,closed); alt=compute(h,a,closed,policy='delegated')
    check('manual/strict human 1800s',count(strict)==1800)
    check('balanced allowance 450s',count(alt)==2250)
    check('unclosed task gives no allowance',count(compute(h,a,set(),policy='delegated'))==1800)
    check('attended policy excludes agent-only allowance',count(compute(h,a,closed,policy='attended'))==1800)
    check('parallel identical opportunities deduplicate',compute(h,{s:v*3 for s,v in a.items()},closed,policy='delegated')==alt)
    check('duplicate human observations deduplicate',compute({s:v*3 for s,v in h.items()},a,closed,policy='delegated')==alt)
    check('all concurrent agent work creates no allowance',count(compute(h,{s:[A] for s in h},closed,policy='delegated'))==1800)
    b=span(900,2700,Human('B'))
    check('cross-project human priority',count(compute(h|b,a,closed,policy='delegated'),'A')==1800)
    check('unqualified human still blocks allowance',count(compute(h|span(900,2700,Human('B',qualified=False)),a,closed,policy='delegated'))==1800)
    check('explicit block prevents allowance',count(compute(h,a,closed,blocked=a,policy='delegated'))==1800)
    check('conflicting project human evidence uncredited',count(compute({0:[D,Human('B')]},{},closed))==0)
    check('same project ambiguous task retains human time',count(compute({0:[D,Human('A','y')]},{},closed))==1)
    check('ambiguous opportunities uncredited',count(compute(h,{s:[A,Opportunity('B','y')] for s in a},closed,policy='delegated'))==1800)
    check('no evaluation means no allowance',count(compute(span(0,900,D),a,closed,policy='delegated'))==900)
    check('unrelated human support cannot fund task',count(compute(span(0,900,Human('A','y','direction'))|span(2700,3600,R),a,closed,policy='delegated'))==1800)
    w=span(900,2700,Opportunity('A','x','waiting'))
    check('attended allowance bounded',count(compute(h,w,closed,policy='attended'))==2250)
    check('date slices conserve pinned total',sum(sum(lo<=s<hi for s in alt) for lo,hi in [(0,1800),(1800,3600)])==len(alt))
    check('arrival order independent',compute(dict(reversed(list(h.items()))),dict(reversed(list(a.items()))),closed,policy='delegated')==alt)
    big_h=span(0,3600,D)|span(14400,18000,R); big_a=span(3600,14400,A)
    check('task cap 600s',count(compute(big_h,big_a,closed,policy='delegated'),kind='agent')==600)
    overnight_h=span(0,600,D)|span(29400,29520,R); overnight_a=span(600,29400,A)
    check('overnight allowance only 180s',count(compute(overnight_h,overnight_a,closed,policy='delegated'),kind='agent')==180)
    check('slots outside direction/evaluation excluded',count(compute(h,span(4000,6000,A),closed,policy='delegated'))==1800)
    # Four independent tasks in one UTC day; each could receive 600s.
    hh={}; aa={}; cc=set()
    for i in range(4):
        k=str(i); start=i*10000; cc.add(('A',k))
        hh.update(span(start,start+1200,Human('A',k,'direction')))
        aa.update(span(start+1200,start+3600,Opportunity('A',k)))
        hh.update(span(start+3600,start+4800,Human('A',k,'evaluation')))
    check('daily cap 1800s',count(compute(hh,aa,cc,policy='delegated'),kind='agent')==1800)
    # Synthetic random cases prove accounting invariants, not sensor accuracy.
    rng=random.Random(42)
    for _ in range(1000):
        rh={}; ra={}; rb=set()
        for s in range(100):
            if rng.random()<.4: rh[s]=[Human(rng.choice('AB'),'x',rng.choice(['direction','evaluation','other']),rng.random()<.8)]
            if rng.random()<.6: ra[s]=[Opportunity(rng.choice('AB'),'x',rng.choice(['waiting','agent']))]
            if rng.random()<.1: rb.add(s)
        base=compute(rh,ra,{('A','x'),('B','x')},rb)
        res=compute(rh,ra,{('A','x'),('B','x')},rb,'delegated')
        assert set(base)<=set(res) and len(res)<=100 and not (set(res)&rb)
        assert all(s in ra and s not in rh for s,v in res.items() if v[1]!='human')
        assert len(res)-len(base)<=len(base)//4
    print(f'{len(checks)} named assertions passed; 1000 randomized invariant cases passed (seed 42).')
    for name in checks: print('PASS',name)
if __name__=='__main__': fixtures()
