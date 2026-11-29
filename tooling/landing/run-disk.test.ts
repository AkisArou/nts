import { testUserManager, spawnTestUnit } from "../gate/test-unit.ts";
import assert from 'node:assert/strict';
import {test,type TestContext} from 'node:test';
import {randomUUID} from 'node:crypto';
import {chmodSync,mkdirSync,readFileSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {fixture} from './run-fixture.ts';
import {fixtureEnvironment} from '../gate/test-environment.ts';
import {ownMemory} from '../gate/test-memory.ts';
import {spawnTest} from '../gate/test-wait.ts';
import {generatedJavaScript} from '../gate/generated-javascript.ts';
import {copyModuleClosure} from '../gate/module-closure-fixture.ts';
import {gitArguments} from '../gate/git-arguments/main.ts';
import type {Ran} from './run.ts';

/** A waiter in the run's unit: once a disk wait is recorded, the disk returns to `freeBytes`. */
const readmit=(f:ReturnType<typeof fixture>,freeBytes:number)=>`
    import {DiskCapacity} from ${JSON.stringify(new URL('../gate/disk-capacity.ts',import.meta.url).href)};
    import {ownMemory} from ${JSON.stringify(new URL('../gate/test-memory.ts',import.meta.url).href)};
    import {waitFor} from ${JSON.stringify(new URL('../gate/test-wait.ts',import.meta.url).href)};
    const capacity=new DiskCapacity({env:${JSON.stringify(f.memory)},pool:null});
    let ended=false;
    const readmitted=waitFor('a recorded disk wait',()=>capacity.diskWaits().length>0,{stopped:()=>ended?'the run ended without one':undefined})
      .then(()=>ownMemory(${JSON.stringify(join(f.own,'memory'))},{disk:{freeBytes:${freeBytes},freeInodes:100}}));
  `;

function inUnit(t:TestContext,f:ReturnType<typeof fixture>,steps:string[],commit?:string,extra:{build?:string[]}={},prelude=''):Ran{
  const unit='nts-test-disk-run-'+randomUUID(),output=join(f.own,'drained.json');
  t.after(()=>{testUserManager('systemctl', ['stop',unit], { env:fixtureEnvironment(t) });});
  const code=generatedJavaScript(`
    import {runLanding} from ${JSON.stringify(new URL('./run.ts',import.meta.url).href)};
    import {registerCommandCloser} from ${JSON.stringify(new URL('../differential/command-entry/main.ts',import.meta.url).href)};
    import {readLedger} from ${JSON.stringify(new URL('../gate/memory-ledger.ts',import.meta.url).href)};
    import {durableRecord} from ${JSON.stringify(new URL('../gate/durable-record.ts',import.meta.url).href)};
    import {declareOwnMembers} from ${JSON.stringify(new URL('../gate/test-cgroup-members.ts',import.meta.url).href)};
    declareOwnMembers(${JSON.stringify(f.memory)},[process.pid]);
    ${prelude}
    let result;
    registerCommandCloser('disk run fixture',{close:context=>durableRecord(${JSON.stringify(output)},{result,context,ledger:readLedger(${JSON.stringify(f.memory.NTS_MEMORY_LEDGER)})})});
    result=await runLanding(${JSON.stringify(f.options(steps,{...(commit?{commit}:{}),...extra}))});
    ${prelude?'ended=true;await readmitted;':''}
  `);
  const env=fixtureEnvironment(t),setenv=Object.entries(env).filter((row):row is [string,string]=>row[1]!==undefined).map(([key,value])=>'--setenv='+key+'='+value);
  const ran=spawnTestUnit(['--unit='+unit,'--collect','--wait','--pipe','--quiet','-p','LimitCORE=0','-p','Nice=19','-p','RuntimeMaxSec=300s','-p','CPUAffinity=0-3 6-31',...setenv,process.execPath,'--input-type=module','-e',code], { env });
  assert.equal(ran.status,0,ran.stdout+ran.stderr);
  const terminal=JSON.parse(readFileSync(output,'utf8'));assert.deepEqual(terminal.ledger,{waiting:[],admitted:[]});assert.deepEqual(terminal.context.failures,[]);
  return terminal.result;
}

test('a compiler or doctest preparation below the floor waits for statfs, then runs',t=>{
  for(const steps of [['build','tests'],['doctests']]){
  const f=fixture(t);ownMemory(join(f.own,'memory'),{disk:{freeBytes:39*2**30,freeInodes:100}});
  const result=inUnit(t,f,steps,undefined,{},readmit(f,60*2**30));
  assert.equal(result.state,'green',result.message);
  assert.deepEqual(result.steps.map(row=>row.name+' '+row.verdict),steps.includes('build')?['build PASS','tests PASS']:['doctests PASS']);
  const log=readFileSync(join(f.run,(steps.includes('build')?'build':'doctest-preparation')+'.log'),'utf8');
  assert.match(log,/disk: landing build of [0-9a-f]{12} waits for disk: 39\.0 GiB free, below the 40\.0 GiB floor/);
  assert.match(log,/admitted after \d+ s/);
  }
});

/**
 * The landing's build through the real build owner (tooling/gate/build.ts),
 * which reads its own disk again. The command first moves the fixture's disk
 * observation, as other trees' builds did between the landing's admission and
 * its build's command on 2026-11-21 (#951).
 */
function buildOwner(t:TestContext,f:ReturnType<typeof fixture>,freeBytes:number,{target='"$CARGO_TARGET_DIR"',cargo}:{target?:string;cargo?:string}={}):{commit:string;build:string[]}{
  copyModuleClosure(['tooling/gate/build.ts'],f.tree);
  for(const args of [['add','.'],['commit','-qm','private build owner']]){
    const wrote=spawnTest('git',gitArguments(args),{cwd:f.tree,env:fixtureEnvironment(t),encoding:'utf8'});assert.equal(wrote.status,0,wrote.stderr);
  }
  const head=spawnTest('git',gitArguments(['rev-parse','HEAD']),{cwd:f.tree,env:fixtureEnvironment(t),encoding:'utf8'});assert.equal(head.status,0,head.stderr);
  const script=join(f.own,'build-owner.sh'),memory=JSON.stringify(join(f.own,'memory'));
  // With a fixture `cargo` first on PATH the owner compiles through it; without one it only admits (--no-compiler).
  const bin=join(f.own,'cargo-bin');
  if(cargo!==undefined){mkdirSync(bin,{recursive:true});writeFileSync(join(bin,'cargo'),'#!/bin/sh\n'+cargo);chmodSync(join(bin,'cargo'),0o755);}
  writeFileSync(script,`#!/bin/sh
${JSON.stringify(process.execPath)} --input-type=module -e 'import {ownMemory} from ${JSON.stringify(new URL('../gate/test-memory.ts',import.meta.url).href)};ownMemory(${memory},{disk:{freeBytes:${freeBytes},freeInodes:100}});' || exit 1
${cargo===undefined?'':`PATH=${JSON.stringify(bin)}:"$PATH" `}CARGO_TARGET_DIR=${target} exec ${JSON.stringify(process.execPath)} ${JSON.stringify(join(f.tree,'tooling/gate/build.ts'))} --profile nts-dev${cargo===undefined?' --no-compiler':''}
`);
  chmodSync(script,0o755);
  return {commit:head.stdout.trim(),build:[script]};
}

test('the build owner waits for statfs when the disk moves below the floor after the landing admitted it',t=>{
  const f=fixture(t);ownMemory(join(f.own,'memory'),{disk:{freeBytes:60*2**30,freeInodes:100}});
  const {commit,build}=buildOwner(t,f,39*2**30);
  const result=inUnit(t,f,['build'],commit,{build},readmit(f,60*2**30));
  const log=readFileSync(join(f.run,'build.log'),'utf8');
  assert.equal(result.state,'green',result.message+'\n'+log);
  assert.deepEqual(result.steps.map(row=>row.name+' '+row.verdict),['build PASS']);
  assert.match(log,/the nts-dev build waits for disk: 39\.0 GiB free/);
});

test('a disk-full step runs again once after readmission; a second disk-full holds the landing by name',t=>{
  for(const control of ['disk-full','always-disk-full']){
    const f=fixture(t);f.control('tests',control);
    const result=inUnit(t,f,['tests']);
    const [tests]=result.steps;
    if(control==='disk-full'){
      assert.equal(result.state,'green',result.message);assert.equal(tests?.verdict,'PASS');assert.equal(tests?.attempt,2);
    }else{
      assert.equal(result.state,'held',result.message);assert.equal(tests?.verdict,'INSTRUMENT');assert.equal(tests?.instrument?.kind,'disk-full');
      assert.equal(tests?.attempt,2,'retried once, never again');
      assert.match(result.message,/tests INSTRUMENT: disk full twice: disk full \(ENOSPC\)/);
    }
  }
});

test('a step whose own output says ENOSPC runs again once; printing it and failing for another reason is red after that one retry',t=>{
  // output-disk-full: the text, then a pass once the disk admits again.
  // prints-disk-full: the text every time, and a failure of its own.
  for(const control of ['output-disk-full','prints-disk-full']){
    const f=fixture(t);f.control('tests',control);
    const result=inUnit(t,f,['tests']);
    const [tests]=result.steps;
    assert.equal(f.calls().filter(call=>call.startsWith('tests ')).length,2,`${control}: exactly one retry`);
    assert.equal(tests?.attempt,2,`${control}: its second attempt is its verdict`);
    if(control==='output-disk-full'){
      assert.equal(result.state,'green',result.message);assert.equal(tests?.verdict,'PASS');
    }else{
      assert.equal(result.state,'red',result.message);assert.equal(tests?.verdict,'FAIL');
      assert.equal(tests?.reason,'exit 1; disk full again after one retry');
      assert.match(result.message,/^tests FAIL; log /);
    }
  }
});

test('a compile error in the real build owner publishes no instrument and refuses the change',t=>{
  // The landing's build now carries the step-result protocol: a compile error must stay the change's own failure.
  const f=fixture(t);ownMemory(join(f.own,'memory'),{disk:{freeBytes:60*2**30,freeInodes:100}});
  const {commit,build}=buildOwner(t,f,60*2**30,{cargo:'echo "error[E0308]: mismatched types" >&2\nexit 101\n'});
  const result=inUnit(t,f,['build','tests'],commit,{build});
  const log=readFileSync(join(f.run,'build.log'),'utf8');
  assert.equal(result.state,'red',result.message+'\n'+log);assert.match(log,/error\[E0308\]/);
  assert.match(result.message,/^build FAIL; log /);
  assert.deepEqual(result.steps.map(row=>row.name+' '+row.verdict),['build FAIL','tests NOT RUN']);
  assert.equal(result.steps[0]?.reason,'exit 101');assert.equal(result.steps[0]?.instrument,undefined);
  assert.equal(result.steps[1]?.needs,'build');
});
