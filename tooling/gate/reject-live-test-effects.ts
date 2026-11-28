import assert from 'node:assert/strict';
import child from 'node:child_process';
import fs from 'node:fs';
import {syncBuiltinESMExports} from 'node:module';
import os from 'node:os';
import type {TestContext} from 'node:test';

/** Fail a decision test if an observation or effect escapes its supplied adapters. */
export function rejectLiveTestEffects(t:TestContext):void{
  const calls:string[]=[];
  const deny=(operation:string)=>()=>{
    calls.push(operation);
    throw Error('decision test attempted live '+operation);
  };
  for(const key of ['exec','execSync','execFile','execFileSync','fork','spawn','spawnSync'] as const)
    t.mock.method(child,key,deny('child_process.'+key));
  for(const key of ['accessSync','existsSync','lstatSync','mkdirSync','openSync','readdirSync','readFileSync','readlinkSync',
    'realpathSync','renameSync','rmSync','statSync','statfsSync','symlinkSync','writeFileSync'] as const)
    t.mock.method(fs,key,deny('fs.'+key));
  for(const key of ['access','lstat','mkdir','open','readdir','readFile','readlink','realpath','rename','rm','stat','statfs','writeFile'] as const)
    t.mock.method(fs.promises,key,deny('fs.promises.'+key));
  for(const key of ['availableParallelism','cpus','freemem','loadavg','totalmem','uptime'] as const)
    t.mock.method(os,key,deny('os.'+key));
  syncBuiltinESMExports();
  t.after(()=>{
    t.mock.restoreAll();
    syncBuiltinESMExports();
    assert.deepEqual(calls,[],'all observations and effects came from the fixture');
  });
}
