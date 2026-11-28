import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {existsSync,readFileSync} from 'node:fs';
import {join,resolve} from 'node:path';
import {fileURLToPath} from 'node:url';
import {test} from 'node:test';
import {prepareChildObserver,observedSpawnSync,type ChildUsage} from '../gate/child-rusage.ts';
import {fileInput} from '../gate/reader-inputs/main.ts';
import {testEnvironment} from '../gate/test-environment.ts';
import {testScratch} from '../gate/test-scratch.ts';
import {observePinnedPrograms} from './oracle-program-observations.ts';
import programObservations from './oracle-program-observations.json' with {type:'json'};

test('the owned oracle runner prepares, accounts for and hands off a real dependency image',t=>{
  {
    const own=testScratch(t,'producer-direct-entry-refusal'),gate=fileInput(new URL('../gate/all.sh',import.meta.url)),before=readFileSync(gate);
    const result=spawnSync(process.execPath,[fileURLToPath(new URL('./oracle-reservation-fixture.ts',import.meta.url)),'--owned-producer',own],
      {env:testEnvironment(),encoding:'utf8'});
    assert.notEqual(result.status,0);assert.match(result.stderr,/producer fixture source must be its acquired staged tree/);
    assert.deepEqual(readFileSync(gate),before);assert.equal(existsSync(join(own,'home')),false);
  }
  {
    const own=testScratch(t,'producer-fixture-accounting'),env=testEnvironment(),prepared=prepareChildObserver(own,env);assert.ok(prepared.observer,prepared.error??'the fixture observer compiled');
    let usage:ChildUsage|undefined;
    const result=observedSpawnSync(process.execPath,[fileURLToPath(new URL('./oracle-reservation-fixture.ts',import.meta.url))],
      {env,encoding:'utf8',maxBuffer:16*2**20},prepared.observer,value=>{usage=value;});
    t.diagnostic(JSON.stringify({kind:'producer-fixture-cost',basis:'wait4 of the complete fixture and waited descendants',usage}));
    assert.ok(usage,'the real fixture retains waited wall and CPU');
    assert.equal(result.status,0,result.stdout+result.stderr);assert.equal(result.signal,null);
    const rows=result.stdout.trim().split('\n').map(line=>JSON.parse(line) as {counts?:number[];modes?:string[];step?:string;zeroMemoryConsumed?:boolean;registeredImageDropped?:boolean;producerSource:string});
    assert.ok(rows.some(row=>JSON.stringify(row.counts)==='[1,2,2]'&&JSON.stringify(row.modes)==='["cold","hit"]'));
    assert.ok(rows.some(row=>row.step==='PASS'&&row.zeroMemoryConsumed===true));
    assert.ok(rows.some(row=>row.registeredImageDropped===true));
    assert.ok(rows.every(row=>row.producerSource!==resolve(fileURLToPath(new URL('../..',import.meta.url)))),'the installer executes from its fixture source');
  }
  assert.deepEqual(observePinnedPrograms(),programObservations,'oracle Program observations changed. Regenerate with oracle-program-observations.ts --record.');
});
