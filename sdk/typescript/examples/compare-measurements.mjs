// SPDX-License-Identifier: AGPL-3.0-only
// Read-only example. It uses an existing OAuth grant and doesn't print the bearer,
// raw evidence, subject identifiers, or an automated review/credit decision.
import {pathToFileURL} from 'node:url';

const usage='Usage: node examples/compare-measurements.mjs PROJECT_ID EARLIER_PIN_ID EARLIER_REV LATER_PIN_ID LATER_REV';
const uuid=x=>typeof x==='string'&&/^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i.test(x);
const opaque=x=>typeof x==='string'&&x.length>0&&x.length<=128&&/^[a-zA-Z0-9_-]+$/.test(x);
const signed=(value,unit)=>`${value>0?'+':''}${value} ${unit}`;
export function present(view) {
 switch(view.state) {
  case 'unavailable':
   return 'No change calculated: comparable pinned data was unavailable.';
  case 'scope_mismatch':
   return 'The pins aren’t comparable. No change calculated.';
  case 'inconsistent':
   return 'The pins contain inconsistent figures or coverage. No change calculated.';
  case 'comparable':
   if(!['limited','supported'].includes(view.coverage)||!Number.isSafeInteger(view.changeMilliseconds)||!Number.isSafeInteger(view.displayedChangeSeconds))throw new Error('Invalid comparison');
   return `Later minus earlier: ${signed(view.changeMilliseconds,'ms')} on the stored figures; ${signed(view.displayedChangeSeconds,'s')} on the displayed figures. ${view.coverage==='limited'?'Limited coverage. ':''}This is not a fraud finding or a change to official credit.`;
  default: throw new Error('Invalid comparison');
 }
}
export async function runComparison(tandem,args) {
 const [projectId, earlier, earlierRevision, later, laterRevision]=args;
 if(args.length!==5||![projectId,earlier,later].every(uuid)||![earlierRevision,laterRevision].every(opaque))throw new TypeError(usage);
 return present(await tandem.measurements.compare(
  {measurementId:earlier,projectId,revision:earlierRevision},
  {measurementId:later,projectId,revision:laterRevision},
 ));
}
if(process.argv[1]&&import.meta.url===pathToFileURL(process.argv[1]).href) {
 const args=process.argv.slice(2);
 if(args.length===1&&args[0]==='--help') console.log(usage);
 else if(!process.env.TANDEM_BASE_URL||!process.env.TANDEM_ACCESS_TOKEN){
  console.error(usage+'\nSet TANDEM_BASE_URL and TANDEM_ACCESS_TOKEN for an existing authorized reviewer grant.');process.exitCode=2;
 }else{
  try{
   const {Tandem}=await import('@tandem/sdk');
   const tandem=new Tandem({baseUrl:process.env.TANDEM_BASE_URL,accessToken:process.env.TANDEM_ACCESS_TOKEN});
   console.log(await runComparison(tandem,args));
  }catch {
   console.error('No comparison returned. Check the two pin IDs, revisions, and current grant.');process.exitCode=1;
  }
 }
}
