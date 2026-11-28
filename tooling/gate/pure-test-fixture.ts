// Make an accidental host call fail even when the production caller catches it.
import assert from 'node:assert/strict';
import childProcess from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import {syncBuiltinESMExports} from 'node:module';
import type {SuiteContext,TestContext} from 'node:test';
import type {HostObservations} from './host-observations.ts';

type Stubs={writeFileSync?:typeof fs.writeFileSync;renameSync?:typeof fs.renameSync;spawn?:typeof childProcess.spawn};
export function forbidLiveCalls(t:TestContext|SuiteContext,stubs:Stubs={}):void{
  assert.ok('mock' in t,'live-call guards belong to one test');
  const live:string[]=[];
  const forbidden=(name:string)=>()=>{
    live.push(name);
    throw Error('unexpected live '+name);
  };
  for(const name of ['existsSync','lstatSync','statSync','statfsSync','readdirSync','readFileSync','realpathSync','mkdirSync','mkdtempSync','rmSync'] as const)
    t.mock.method(fs,name,forbidden(name));
  for(const name of ['writeFileSync','renameSync'] as const)t.mock.method(fs,name,stubs[name]??forbidden(name));
  for(const name of ['spawnSync','execFileSync','execSync'] as const)t.mock.method(childProcess,name,forbidden(name));
  t.mock.method(childProcess,'spawn',stubs.spawn??forbidden('spawn'));
  for(const name of ['availableParallelism','cpus','loadavg','freemem','totalmem','homedir','userInfo'] as const)
    t.mock.method(os,name,forbidden(name));
  syncBuiltinESMExports();
  t.after(()=>{
    t.mock.restoreAll();
    syncBuiltinESMExports();
    assert.deepEqual(live,[],'unexpected live observation or command');
  });
}

export function fixedHost(given:Partial<HostObservations>={}):HostObservations{
  return new Proxy(given,{get(values,name){
    if(Object.hasOwn(values,name))return Reflect.get(values,name);
    return ()=>{throw Error('unexpected host observation '+String(name));};
  }}) as HostObservations;
}
