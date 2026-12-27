// SPDX-License-Identifier: AGPL-3.0-only
import { expect, it } from 'vitest';
import { exact, receipt } from './session-receipt.ts';
import { sessions, type Segment } from './timeline.ts';
const minute = 60_000;
function piece(a:number, b:number, kind:Segment['kind'], credit_kind='direct'): Segment {
  return {project_id:'p',start_ms:a*minute,end_ms:b*minute,kind,credit_kind,counted_ms:(b-a)*minute};
}
it('reconciles the 80 minute example without mistaking missing coverage for idle', () => {
  const pieces = [piece(0,19,'you'),piece(19,27,'you','inferred'),piece(27,48,'with_agent'),piece(48,76,'agent_alone')];
  const s = {...sessions(pieces)[0],end:80*minute};
  const r = receipt(s,[...pieces.reverse(),{...piece(1,65,'agent_alone'),project_id:'other'}])!;
  expect([r.counted,r.direct,r.inferred,r.runtime,r.shared,r.gaps,r.covered].map(n=>n/minute)).toEqual([48,40,8,49,21,4,76]);
  expect(r.rows.map(row=>row.basis)).toEqual(['direct','inferred','direct','agent','gap']);
});
it('retains exact credit beside wall overlap and rejects a mismatched snapshot', () => {
  const p = {...piece(0,1,'with_agent'), counted_ms:501};
  const s = sessions([p])[0];
  expect(receipt(s,[p])).toMatchObject({counted:501,shared:60000,covered:60000});
  expect(exact(501)).toBe('0.501s');
  expect(receipt(s,[p,p])).toBeNull();
  expect(receipt(s,[{...p,counted_ms:500}])).toBeNull();
  expect(receipt(s,[{...p,end_ms:s.end+1}])).toBeNull();
});
