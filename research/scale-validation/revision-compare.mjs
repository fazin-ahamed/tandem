// SPDX-License-Identifier: AGPL-3.0-only
// Read-only prototype: call only after independently authorizing and fetching each
// summary for the same recipient on this request. This helper does not authorize,
// cache, or accept a stale copy as current access. Missing sources must be null.
// Restricted fields are deliberately not compared.
export function compareCurrentViews(left,right) {
 const unknown=status=>({status,changeSeconds:null});
 const valid=x=>x!=null&&['supported','limited'].includes(x.status)&&Number.isSafeInteger(x.totalSeconds)&&x.totalSeconds>=0&&typeof x.revision==='string'&&x.revision.length>0
   && ['subject','project','policy','metricDefinition','from','to'].every(k=>typeof x[k]==='string'&&x[k].length>0);
 if(!valid(left)||!valid(right))return unknown('unavailable');
 if(['subject','project','policy','metricDefinition','from','to'].some(k=>left[k]!==right[k]))return unknown('scope-mismatch');
 if(left.status!==right.status||left.revision===right.revision&&left.totalSeconds!==right.totalSeconds)return unknown('inconsistent');
 return {status:'comparable',changeSeconds:right.totalSeconds-left.totalSeconds,coverage:left.status,leftRevision:left.revision,rightRevision:right.revision};
}
