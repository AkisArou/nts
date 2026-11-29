import { startTestUnit, testUserManager } from "../gate/test-unit.ts";
import {fixtureEnvironment} from "../gate/test-environment.ts";
import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { existsSync,mkdirSync,mkdtempSync,readFileSync,writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import {removeOracleSnapshot} from '../differential/oracle-snapshot.ts';
import { toolingSliceArgs,toolingSlicePrefix } from '../gate/tooling-slice.ts';
import { spawnTest,waitFor } from '../gate/test-wait.ts';

for(const mode of ['success','exception','SIGTERM'] as const)test(`census scratch closes protected snapshots after ${mode}`,async t=>{
  const root=mkdtempSync(join(tmpdir(),'nts-census-scratch-'));t.after(()=>removeOracleSnapshot(root));
  const helper=join(root,'subject.mjs'),ready=join(root,'ready'),drained=join(root,'drained');
  writeFileSync(helper,`
import assert from 'node:assert/strict';
import {chmodSync,existsSync,mkdirSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {durableRecord} from ${JSON.stringify(new URL('../gate/durable-record.ts',import.meta.url).href)};
import {ownCensusScratch} from ${JSON.stringify(new URL('./census-scratch.ts',import.meta.url).href)};
const owner=ownCensusScratch(()=>{
 if(!existsSync(${JSON.stringify(drained)})){
  assert.ok(existsSync(join(owner.path,'snapshot/input')),'drain precedes scratch deletion');
  writeFileSync(${JSON.stringify(drained)},'drained');
 }
});
assert.equal(owner.path,join(process.env.TMPDIR,'conformance262',String(process.pid)));
mkdirSync(join(owner.path,'snapshot'),{recursive:true});
writeFileSync(join(owner.path,'snapshot/input'),'immutable bytes');
chmodSync(join(owner.path,'snapshot/input'),0o444);chmodSync(join(owner.path,'snapshot'),0o555);
durableRecord(${JSON.stringify(ready)},{path:owner.path});
if(${JSON.stringify(mode)}==='exception')throw Error('intentional census exception');
if(${JSON.stringify(mode)}==='SIGTERM')process.stdin.resume();
else owner.cleanup();
`);
  const temporary=join(root,'tmp');mkdirSync(temporary);
  if(mode==='SIGTERM'){
    const unit=toolingSlicePrefix('census-cleanup-'+randomUUID());
    t.after(()=>testUserManager('systemctl', ['stop',unit], { env:fixtureEnvironment(t) }));
    const {ended,stopped}=startTestUnit(['--wait','--pipe','--collect',...toolingSliceArgs(process.env,"agent"),'--unit='+unit,'-p','LimitCORE=0',
      '--setenv=TMPDIR='+temporary,'taskset','-c','0-3,6-31',process.execPath,helper],{env:fixtureEnvironment(t),stdin:'pipe'});
    await waitFor('census scratch ready',()=>existsSync(ready),{stopped});
    const killed=testUserManager('systemctl', ['kill','--signal=SIGTERM',unit]);
    assert.equal(killed.status,0,killed.stderr);
    const result=await ended;assert.equal(result.status,143,result.stdout+result.stderr);
  }else{
    const result=spawnTest(process.execPath,[helper],{encoding:'utf8',env:{...fixtureEnvironment(t),TMPDIR:temporary,NTS_CENSUS_DIR:undefined}});
    assert.equal(result.status,mode==='success'?0:1,result.stderr);
    if(mode==='exception')assert.match(result.stderr,/intentional census exception/);
  }
  const {path}=JSON.parse(readFileSync(ready,'utf8')) as {path:string};assert.ok(path.startsWith(temporary+'/'));
  assert.equal(readFileSync(drained,'utf8'),'drained');assert.equal(existsSync(path),false);
});
