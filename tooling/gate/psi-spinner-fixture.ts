import {ownUnit} from './scopes/bound-slice.ts';
import {startTestUnit} from './test-unit.ts';
import {toolingSliceArgs} from './tooling-slice.ts';
import type {Priority} from './ranks.ts';

export function startPsiSpinner(unit:string,rank:Priority,cpu:string,env?:NodeJS.ProcessEnv,callingUnit=ownUnit){
  if(!callingUnit())throw Error(`PSI spinner ${unit} requires a calling user-manager service or scope`);
  // Type=exec reports entry after systemd has applied the requested CPU mask.
  return startTestUnit([`--unit=${unit}`,...toolingSliceArgs({},rank),'--collect','--quiet',
    '-p','Type=exec','-p','LimitCORE=0',
    '-p',`CPUAffinity=${cpu}`,'sh','-c','while :; do :; done'],env?{env}:{});
}
