"""Generated accounting stress cases; not product scores, people labels or latency estimates.

No dependencies. Run python bench.py. Mutable development fixtures and sealed-pattern
challenge use disjoint synthetic owner/project, episode families, and RNG; no tuning.
The rules are deliberately narrow and same-input baselines are named, never competitor proxies.
"""
import json,random
from collections import Counter, defaultdict
from dataclasses import dataclass, replace
from itertools import pairwise
import sys

@dataclass(frozen=True)
class Line:
    # An amount is claimed for exactly these minute cells; upstream subject is a synthetic case.
    project:str; actor:str; epoch:int; origin:str; fact:str; start:int; end:int
    @property
    def source_key(self): return self.actor,self.project,self.epoch,self.origin,self.fact
    @property
    def minutes(self): return self.end - self.start
@dataclass(frozen=True)
class Notice:
    # revision identifies an immutable claim snapshot, not a user risk label.
    actor:str; project:str; revision:int; origin:str; root:str; start:int; end:int
    def key(self): return self.actor,self.project,self.revision,self.origin,self.root

def deterministic_corrections(lines):
    # Exact retries only when a stable source fact has a single consistent variant in this claim.
    groups=defaultdict(Counter)
    for l in lines: groups[l.source_key][l.start,l.end] += 1
    return sum((n-1)*(b-a) for counts in groups.values() if len(counts)==1 for (a,b),n in counts.items())

def packets(notices):
    # Packet dedup must losslessly preserve all separately affected minutes, not a convex hull.
    groups=defaultdict(set)
    for n in notices:
        groups[n.key()].update(range(n.start,n.end))
    return groups

def covered(notices,groups):
    expected={(n.key(),minute) for n in notices for minute in range(n.start,n.end)}
    actual={(k,minute) for k,ms in groups.items() for minute in ms}
    return expected==actual

def scenarios(seed,cohort,n_actor,n_session,override=None):
    R=random.Random(seed)
    for person in range(n_actor):
      actor=f"{cohort}.{person}"
      for session in range(n_session):
        proj=f'{actor}.p{session%2}'
        secs=R.randint(12,30); s0=60*session
        clean=Line(proj,actor,1,'adapter.a',str(session),s0,s0+secs)
        lines=[clean]; notices=[]; truth_duplicate=truth_unproven=0
        # Gold is created independently of the reconciliation function, by the generator's operation.
        # Held-out topologies: cross-source copy and multiple delivery notifications after offline
        # import, unknown capture, nested legitimate operations; labels never reach reconciler.
        special=R.randrange(100)
        if special < 23:
          copies=R.randint(1,4 if cohort=='held' else 2)
          lines.extend([clean]*copies); truth_duplicate=secs*copies
        elif special < 35:
          # Independently stipulated same underlying work on distinct native receipt identities:
          # indistinguishable from a legitimate parallel contribution with the same observable lines.
          lines.append(replace(clean,origin='adapter.b',fact='secondary.'+str(session)))
          truth_unproven=secs
        elif special < 47:
          # Legitimate counterfactual twin to preceding case: independent lane/project policy
          # accepts both machine contributions. This is a claim-line measure, not human wall time.
          lines.append(replace(clean,origin='adapter.b',fact='secondary.'+str(session)))
        if R.randrange(100)<(35 if cohort=='held' else 22):
          for root_no in range(R.randint(1,3 if cohort=='held' else 2)):
            root=str(root_no); revis=1; span=R.randint(1,6)
            notice=Notice(actor,proj,revis,'provider/claims',f'{session}.{root}',s0+2*root_no,s0+2*root_no+span)
            notices.append(notice)
            for __ in range(R.randint(0,4 if cohort=='held' else 2)): notices.append(notice)
            if cohort=='held' and R.randrange(3)==0:
              # Later note refers to another bounded slice of SAME discrepancy. Middle was not implicated.
              notices.append(replace(notice,start=notice.end+2,end=notice.end+4))
            if cohort=='held' and R.randrange(5)==0:
              # Identical local ID in another claim revision must not be folded into the old snapshot.
              notices.append(replace(notice,revision=2))
        yield lines,notices,(truth_duplicate,truth_unproven)

def evaluate(cohort,seed):
    totals=Counter()
    for lines,notices,(d,m) in scenarios(seed,cohort,80,12):
        corrected=deterministic_corrections(lines); grouped=packets(notices)
        assert covered(notices,grouped) and corrected==d,(lines,notices)
        totals.update(sessions=1,claimed_minutes=sum(l.minutes for l in lines),
          known_invalid_minutes=d+m,corrected_proven_minutes=corrected,
          invalid_remaining_minutes=d+m-corrected,legitimate_withheld=0,
          excerpt_notices=len(notices),case_packets=len(grouped),
          cases_with_notices=int(bool(notices)))
    return dict(totals)

def invariance_probes():
    a=Line('p0','a',1,'A','id',10,20)
    assert deterministic_corrections([a,a])==10
    for kw in ({'epoch':2},{'actor':'other'},{'project':'p1'},{'origin':'B'},{'fact':'id2'}):
        assert deterministic_corrections([a,replace(a, **kw)])==0
    b=replace(a,end=19)
    for seq in ([a,a,b], [a,b,a], [b,a,a]): assert deterministic_corrections(seq)==0
    n=Notice('a','p',1,'O','q',0,2)
    for kw in ({'project':'p2'},{'actor':'b'},{'revision':2},{'origin':'P'},{'root':'other'}): assert len(packets([n,replace(n,**kw)]))==2
    x=packets([n,n,replace(n,start=4,end=7)])
    assert next(iter(x.values()))=={0,1,4,5,6}
    # Unobservable difference: identical visible inputs, different stipulated gold. No legal detector distinguishes.
    visible=[a,replace(a,origin='B',fact='different')]
    assert deterministic_corrections(visible)==0
    return True

if __name__=='__main__':
    assert invariance_probes()
    print(json.dumps({"development":evaluate("dev",71267),"held_out":evaluate("held",9835671),
    "unit":"synthetic claimed machine-contribution minutes (NOT person-wall time)",
    "baseline":"no-repair-sum; per-notification queue; not Tandem or a competitor",
    "negative_controls":"scoped identity; immutable revision; conflicting identity abstention; disconnected spans preserved; indistinguishable duplicate vs legitimate parallel input"},indent=2))
