// A snapshot one gate step captures serves every step of its run. The gate
// gives each step its own dependency capability (oracleStepEnvironment adds
// the step's telemetry owner), so a snapshot that bound the whole capability
// refused in every step but its producer's: the program-oracles snapshot a
// jvm window replay runs (#1695). What changes the image still refuses.
import assert from 'node:assert/strict';
import {mkdtempSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {test,type TestContext} from 'node:test';
import {oracleStepEnvironment} from '../gate/canonical-environment.ts';
import {OracleWorker,oracleLoaderReady} from './oracle-emit.ts';
import {toolchain,oracleExecution,workspace,execute} from './oracle-emit-fixture.ts';
import {removeOracleSnapshot} from './oracle-snapshot.ts';

const KEYS=['NTS_ORACLE_DEPENDENCIES','NTS_GATE_ENV_CONTEXT'] as const;
/** Run `body` with this process's capability and context as the gate hands them to `step`. */
async function asStep<T>(step:string,body:()=>Promise<T>|T):Promise<T>{
  const previous=KEYS.map(key=>process.env[key]),stepped=oracleStepEnvironment(Object.fromEntries(KEYS.map(key=>[key,process.env[key]])),step,true);
  try{for(const key of KEYS)process.env[key]=stepped[key];return await body();}
  finally{for(const [index,key] of KEYS.entries())if(previous[index]===undefined)delete process.env[key];else process.env[key]=previous[index];}
}
async function captured(t:TestContext,step:string){
  const outside=mkdtempSync(join(tmpdir(),'nts-capture-identity-'));t.after(()=>removeOracleSnapshot(outside));
  const root=workspace(t,{'src/main.ts':'console.log(19);\n'});
  return asStep(step,async()=>{
    const worker=new OracleWorker(join(outside,'producer'),toolchain);
    try{return {root,prepared:oracleExecution(await worker.prepare({entry:join(root,'src/main.ts'),directory:join(outside,'output')}))};}
    finally{worker.close();}
  });
}

for(const [producer,consumer] of [['program-oracles','jvm'],['jvm','program-oracles']] as const)
test(`a snapshot captured by ${producer} loads in ${consumer}, and a changed image still refuses there`,async t=>{
  const {root,prepared}=await captured(t,producer);
  const run=await asStep(consumer,()=>execute(root,prepared));
  assert.equal(run.status,0,run.stderr);assert.equal(run.stdout,'19\n');
  assert.deepEqual(oracleLoaderReady(prepared),{ready:true});
  // Control: the same consumer step, its capability naming another revision.
  const {root:other,prepared:control}=await captured(t,producer);
  const refused=await asStep(consumer,()=>{
    // The capability and the context that owns it name it alike, as a handoff does.
    const raw=JSON.stringify({...JSON.parse(process.env.NTS_ORACLE_DEPENDENCIES!),sourceRevision:'0'.repeat(40)}),context=JSON.parse(process.env.NTS_GATE_ENV_CONTEXT!);
    context.owned.NTS_ORACLE_DEPENDENCIES=raw;context.report.host.NTS_ORACLE_DEPENDENCIES=raw;
    process.env.NTS_ORACLE_DEPENDENCIES=raw;process.env.NTS_GATE_ENV_CONTEXT=JSON.stringify(context);
    return execute(other,control);
  });
  assert.notEqual(refused.status,0);assert.match(refused.stderr,/oracle dependency snapshot identity mismatch/);
});
