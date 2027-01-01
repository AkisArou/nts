// Full-check composition: the only production list of record families, in recording order.
import {typescriptFamily} from '../census/typescript-record-family.ts';
import {test262Family} from '../census/test262-record-family.ts';
import {compileFamily} from '../bench/compile-record-family.ts';
import {runFamily} from '../bench/run-record-family.ts';
import {outcomesFamily} from '../conformance/outcomes-record-family.ts';
import {dexFamily} from '../android/dex-record-family.ts';
import {oracleFamily} from '../differential/oracle-record-family.ts';
import {compileTimesFamily} from '../gate/compile-times-record-family.ts';
import {typeChecksFamily} from '../gate/type-checks-record-family.ts';
import {memoryCensusFamily} from './memory-census-record-family.ts';
import {fileURLToPath} from 'node:url';
import {relative,resolve} from 'node:path';
import {WIDE} from '../gate/step-table.mjs';
import {runAsCommand} from '../differential/command-entry/main.ts';
import {createRecorderCommand,recorderRequest,RECORDS_CHECKPOINT_ENV,type RecorderAdmission,type RecorderCommandTable} from './recorder-command.ts';
import {createRecorder} from './recorder-core.ts';
import {MEASURED_STEPS} from './measured.ts';
import {pinnedModuleChanges} from '../full-check/background.ts';
import {Git} from '../full-check/git.ts';
import {withPreparedOracle} from '../gate/canonical-environment.ts';
import {oracleCommandOptions} from '../gate/oracle-entry-options.ts';
import type {RecordFamily,Part} from './recorder-core.ts';
const ROOT=resolve(fileURLToPath(new URL('../..',import.meta.url)));
const member=(family:RecordFamily,steps:readonly string[],admission:RecorderAdmission)=>({family,steps,admission,part:(steps.some(step=>WIDE.has(step))?'wide':'core') as Part});
export const RECORD_FAMILIES={
"typescript":{...member(typescriptFamily,MEASURED_STEPS.typescript,'command'),measuredSteps:MEASURED_STEPS.typescript},
"test262":{...member(test262Family,MEASURED_STEPS.test262,'command'),measuredSteps:MEASURED_STEPS.test262},
"outcomes":{...member(outcomesFamily,MEASURED_STEPS.outcomes,{key:'records-outcomes'}),measuredSteps:MEASURED_STEPS.outcomes},
"benchmarks":member(compileFamily,["benches"],'command'),
"benchmark-runs":member(runFamily,["bench-agree"],{key:'records-benchmark-runs'}),
"dex":member(dexFamily,["dex"],{key:'records-dex'}),
"compile-times":member(compileTimesFamily,["compile-time", "compile-time-rc"],'command'),
"type-checks":member(typeChecksFamily,["tooling-types"],{key:'records-type-checks'}),
"memory-census":member(memoryCensusFamily,["records"],'command'),
"oracle-counts":member(oracleFamily,[],'command'),
} satisfies RecorderCommandTable;
export type Kind=keyof typeof RECORD_FAMILIES;
export const recorder=createRecorder(RECORD_FAMILIES);
export const KINDS=Object.keys(RECORD_FAMILIES) as Kind[];
export const {partOf,acceptedIn,findPending,recorderRuns,auditRecord,sourceDigests,recordPending,applyDelta,applyCommand}=recorder;
export const KIND_STEPS=Object.fromEntries(Object.entries(RECORD_FAMILIES).map(([kind,row])=>[kind,row.steps])) as Readonly<Record<Kind,readonly string[]>>;

export function recordsCheckpoint(git:Git,entry:string,say=(line:string)=>console.log(line)):()=>boolean {
 const changes=pinnedModuleChanges(git,git.run(['rev-parse','HEAD']),entry);
 return ()=>{
  const changed=changes();
  if(!changed)return true;
  say(`record-pending: yielding at a family boundary, ${changed.path} changed on main ${changed.main}`);
  return false;
 };
}

runAsCommand(import.meta.url,async()=>{
 const request=recorderRequest(process.argv.slice(2),KINDS,process.env);
 if('apply' in request){process.exitCode=await recorder.applyCommand(ROOT,request.apply);return;}
 if('status' in request){process.exitCode=request.status;return;}
 const checkpoint=request.after&&process.env[RECORDS_CHECKPOINT_ENV]==='1'
  ?recordsCheckpoint(new Git(ROOT),relative(ROOT,fileURLToPath(import.meta.url))):undefined;
 process.exitCode=await withPreparedOracle(env=>createRecorderCommand(RECORD_FAMILIES,env,checkpoint).command(request,ROOT),{
  entry:import.meta.url,ambient:true,owned:oracleCommandOptions(process.env,{NTS_BIN:'text'}),
  admission:{key:'records-oracle-setup',what:'records oracle setup'},admissionScope:'setup',
 })??0;
});
