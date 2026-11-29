import assert from 'node:assert/strict';
import child from 'node:child_process';
import fs from 'node:fs';
import {syncBuiltinESMExports} from 'node:module';
import os from 'node:os';
import type {SuiteContext,TestContext} from 'node:test';
import type {HostObservations} from './host-observations.ts';

/** Unlisted machine observations have no fallback. */
export function suppliedHost(readings:Partial<HostObservations>):HostObservations{
  return new Proxy(readings,{
    get(target,name){return Reflect.has(target,name)?Reflect.get(target,name):()=>{throw Error('missing supplied host observation: '+String(name));};},
  }) as HostObservations;
}

/** Fail a decision test if an observation or effect escapes its supplied adapters. */
export function rejectLiveTestEffects(t:SuiteContext|TestContext,effects:{
  homeDirectory?:string;
  filesystem?:Readonly<Record<string,(...args:never[])=>unknown>>;
  spawn?:typeof child.spawn;
  spawnSync?:(...args:never[])=>unknown;
}={}):void{
  assert.ok('mock' in t,'live-effect guards belong to one test');
  const calls:string[]=[];
  const deny=(operation:string)=>()=>{
    calls.push(operation);
    throw Error('decision test attempted live '+operation);
  };
  for(const key of ['exec','execSync','execFile','execFileSync','fork','spawn','spawnSync'] as const)
    t.mock.method(child,key,((key==='spawn'||key==='spawnSync')?effects[key]:undefined)??deny('child_process.'+key));
  for(const key of [
    'accessSync','appendFileSync','chmodSync','closeSync','copyFileSync','existsSync','fstatSync','fsyncSync','linkSync','lstatSync','mkdirSync','mkdtempSync',
    'openSync','readdirSync','readFileSync','readlinkSync','readSync','realpathSync','renameSync','rmSync','statSync','statfsSync','symlinkSync',
    'unlinkSync','utimesSync','writeFileSync','writeSync',
  ] as const)
    t.mock.method(fs,key,effects.filesystem?.[key]??deny('fs.'+key));
  for(const key of ['access','lstat','mkdir','open','readdir','readFile','readlink','realpath','rename','rm','stat','statfs','writeFile'] as const)
    t.mock.method(fs.promises,key,deny('fs.promises.'+key));
  for(const key of ['availableParallelism','cpus','freemem','loadavg','totalmem','uptime','userInfo'] as const)
    t.mock.method(os,key,deny('os.'+key));
  const home=effects.homeDirectory;
  t.mock.method(os,'homedir',home===undefined?deny('os.homedir'):()=>home);
  t.mock.method(process,'kill',deny('process.kill'));
  syncBuiltinESMExports();
  t.after(()=>{
    t.mock.restoreAll();
    syncBuiltinESMExports();
    assert.deepEqual(calls,[],'all observations and effects came from the fixture');
  });
}
