"""Independent integer-grid/sweep checks for frozen synthetic Tandem gold. Standard library only."""
import argparse
import collections
import json
import random
from pathlib import Path

HERE=Path(__file__).resolve().parent
METRICS=('agent_wall_s','placed_run_s','wait_without_work_s','machine_unclassified_s','max_concurrent_runs','observed_manual_control_s','human_unclassified_s','cross_project_manual_overlap_s','direct_points','unplaced_work_s','conflicted_facts')

def normalize(c,rows):
    lo,hi=c['window']
    offsets={'aligned':0,**c.get('clock_to_global_offsets',{})}
    bykey=collections.defaultdict(set)
    for raw in rows:
        # Only adapter-certified original identity is a cross-transport key.
        rr={k:v for k,v in raw.items() if k not in ('via','received')}
        bykey[(rr['origin'],rr['id'])].add(json.dumps(rr,sort_keys=True,separators=(',',':')))
    intervals=[]; manual_points=0; local_runs=collections.defaultdict(list); conflicts=0
    for key,data in sorted(bykey.items()):
        if len(data)!=1:
            conflicts+=1;continue
        r=json.loads(next(iter(data)));k=r['kind'];t=r['t'];cl=r['clock'];offset=offsets.get(cl)
        assert len(t) in (1,2) and all(type(v) is int for v in t)
        if len(t)==1:
            if k=='action' and r.get('actor')=='user' and offset is not None and lo<=t[0]+offset<hi:manual_points+=1
            continue
        a,b=t;assert a<=b
        if k not in ('work','wait','manual_control') or a==b:continue
        if offset is None:
            if k=='work':local_runs[cl,r['run'],r['project']].append((a,b))
            continue
        a=max(lo,a+offset);b=min(hi,b+offset)
        if a<b:intervals.append((k,r['project'],r['run'],a,b))
    # No conversion to UTC without a fixture anchor. This duration is observed in
    # the unplaced source records and is NOT known to fall within this report.
    unplaced=0
    for spans in local_runs.values():
        last=None
        for a,b in sorted(spans):
            unplaced+=max(0,b-max(a,last if last is not None else a));last=max(b,last if last is not None else b)
    return intervals,(manual_points,unplaced,conflicts)

def grid(c,ints,rest):
    # Independent literal oracle: classify each integer-second bin separately.
    wall=total=wait_only=unknown=peak=human=unknown_h=collision=0
    for i in range(*c['window']):
        active={(p,r) for k,p,r,a,b in ints if k=='work' and a<=i<b}
        waiting=any(k=='wait' and a<=i<b for k,p,r,a,b in ints)
        people={p for k,p,r,a,b in ints if k=='manual_control' and a<=i<b}
        wall+=bool(active);total+=len(active);wait_only+=waiting and not active;unknown+=not(active or waiting)
        peak=max(peak,len(active));human+=bool(people);unknown_h+=not people;collision+=len(people)>1
    return dict(zip(METRICS,(wall,total,wait_only,unknown,peak,human,unknown_h,collision,*rest)))

def sweep(c,ints,rest):
    # Separate algorithm: group signed endpoints and integrate sizes of counted multisets.
    changes=collections.defaultdict(collections.Counter)
    lo,hi=c['window'];changes[lo];changes[hi]
    for kind,project,run,a,b in ints:
        key=(kind,project,run if kind!='manual_control' else '')
        changes[a][key]+=1;changes[b][key]-=1
    keys=sorted(changes);live=collections.Counter();vals=[0]*8
    for j,x in enumerate(keys[:-1]):
        live.update(changes[x]);live+=collections.Counter()
        d=keys[j+1]-x
        nr=sum(k=='work' for k,p,r in live)
        nw=any(k=='wait' for k,p,r in live)
        np=sum(k=='manual_control' for k,p,r in live)
        vals[0]+=(nr>0)*d;vals[1]+=nr*d;vals[2]+=(nr==0 and nw)*d;vals[3]+=(nr==0 and not nw)*d
        vals[4]=max(vals[4],nr);vals[5]+=(np>0)*d;vals[6]+=(np==0)*d;vals[7]+=(np>1)*d
    return dict(zip(METRICS,(*vals,*rest)))

def main():
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument('--emit-normalized',type=Path);args=ap.parse_args()
    cases=json.loads((HERE/'gold.json').read_text())['cases']
    records=[];twin_inputs=None;twin_results=[];history_ct=0
    for c in cases:
        gold=c['gold']
        def check(rows):
            nonlocal history_ct
            intervals,meta=normalize(c,rows)
            result=grid(c,intervals,meta);other=sweep(c,intervals,meta)
            assert result==other==gold,(c['id'],gold,result,other)
            assert result['wait_without_work_s']+result['agent_wall_s']+result['machine_unclassified_s']==c['window'][1]-c['window'][0]
            assert result['observed_manual_control_s']+result['human_unclassified_s']==c['window'][1]-c['window'][0]
            assert result['agent_wall_s']<=result['placed_run_s'] and result['cross_project_manual_overlap_s']<=result['observed_manual_control_s']
            history_ct+=1
            return intervals
        rows=c['trace'];ints=check(rows)
        check(rows[::-1]);check(rows+[{**r,'via':'synthetic.relay','received':12000} for r in rows])
        for seed in range(32):
            rng=random.Random(seed)
            variant=rows+[dict(rows[i],received=12000+i) for i in range(len(rows)) if rng.getrandbits(1)]
            rng.shuffle(variant);check(variant)
        if c['id'] in ('web-silent-review','web-away'):
            if twin_inputs is None:twin_inputs=rows
            else:assert twin_inputs==rows
            twin_results.append(gold)
        normalized=[{'kind':'human' if k=='manual_control' else k,'project':p,**({'run':r} if k!='manual_control' else {}),'start':a*1000,'end':b*1000} for k,p,r,a,b in ints]
        records.append({'id':c['id'],'window_ms':[z*1000 for z in c['window']],'rows':normalized,'expected':{'execution_wall_ms':gold['agent_wall_s']*1000,'execution_run_ms':gold['placed_run_s']*1000,'wait_only_ms':gold['wait_without_work_s']*1000,'peak_runs':gold['max_concurrent_runs'],'human_union_ms':gold['observed_manual_control_s']*1000,'manual_project_overlap_ms':gold['cross_project_manual_overlap_s']*1000}})
    assert len(twin_results)==2 and twin_results[0]==twin_results[1]
    if args.emit_normalized:
        args.emit_normalized.write_text(json.dumps({'notice':'Frozen gold projected to normalized rows; raw clock uncertainty, direct action points, transport identity and diagnostics remain in gold.json. Comparison window is per-case; no vouchers, policy or official credit.','cases':records},indent=2)+'\n')
    print(f'{len(cases)} gold cases, {len(METRICS)} fields, {history_ct} total original/replay histories. Both interval methods matched every frozen expectation. Silence twin raw input and results identical.')
if __name__=='__main__':main()
