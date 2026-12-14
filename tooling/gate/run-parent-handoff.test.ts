// #1573: a gate run started inside a job roots its steps in the slice that job
// measures. Handed a job without that slice, or with an invalid one, the run
// refuses at its command entry before anything runs, as a tooling-setup
// instrument the gate step that started it reads.
import assert from 'node:assert/strict';
import {test} from 'node:test';
import {randomUUID} from 'node:crypto';
import {existsSync} from 'node:fs';
import {join} from 'node:path';
import {copyModuleClosure} from './module-closure-fixture.ts';
import {spawnTestUnit,testUserManager} from './test-unit.ts';
import {systemdEnvironment} from './environment.ts';
import {fixtureEnvironment} from './test-environment.ts';
import {ownMemory} from './test-memory.ts';
import {testScratch} from './test-scratch.ts';
import {JOB_ENV} from './live-admission.ts';
import {completedStep,readStepInstrument} from './step-result.ts';

const JOB='0b8d6a2c-3f4e-4a5b-9c6d-7e8f9a0b1c2d',STEP='typescript-oracles';

for(const [handed,slice,reason] of [
  ['without its slice',undefined,`${JOB_ENV}=${JOB} comes without NTS_TOOLING_SLICE`],
  ['with an invalid slice','unowned.slice',`${JOB_ENV}=${JOB} names its slice wrongly`],
] as const)test(`a gate run handed a job ${handed} is a tooling-setup instrument before anything runs`,t=>{
  const home=testScratch(t,'run-parent-handoff'),root=join(home,'repo'),run=join(home,'.cache/runs/refused');
  const result=join(home,'step-result.json'),attempt=join(home,'attempt');
  copyModuleClosure(['tooling/gate/run.mjs'],root);
  const memory=ownMemory(join(home,'observations')),env=fixtureEnvironment(t,memory);
  const handoff:Record<string,string>={...memory,[JOB_ENV]:JOB,...(slice===undefined?{}:{NTS_TOOLING_SLICE:slice}),
    NTS_GATE_RUN_DIR:run,NTS_GATE_STEP:STEP,NTS_GATE_STEP_ATTEMPT:attempt,NTS_GATE_STEP_RESULT:result};
  const unit=`nts-1573-handoff-${randomUUID()}.service`;
  t.after(()=>{testUserManager('systemctl',['stop',unit]);});
  const ran=spawnTestUnit(['--collect','--wait','--pipe',`--unit=${unit}`,'-p','CPUWeight=20','-p','LimitCORE=0',`--working-directory=${root}`,
    ...systemdEnvironment(env),...Object.entries(handoff).map(([name,value])=>`--setenv=${name}=${value}`),
    'taskset','-c','0-3,6-31',process.execPath,join(root,'tooling/gate/run.mjs'),STEP],{env});
  const output=`${ran.stdout}${ran.stderr}`,instrument=readStepInstrument(result,STEP,attempt);
  assert.ok(instrument,`the refusal is published for its gate step\n${output}`);
  assert.equal(instrument.kind,'tooling-setup');
  assert.ok(instrument.reason.includes(reason),instrument.reason);
  assert.equal(completedStep(ran.status,null,output,instrument).verdict,'INSTRUMENT');
  assert.notEqual(ran.status,0);
  assert.equal(existsSync(run),false,'the refused run plans nothing');
});
