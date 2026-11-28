import assert from 'node:assert/strict';
import {test} from 'node:test';
import {lstatSync,mkdirSync,readFileSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {testScratch} from '../gate/test-scratch.ts';
import {migrateWorkerPresence,migrationPending,workerPresence,writeWorkerPresence,workerPresenceFile} from './pool-presence.ts';
import {workerPresence as preChangeReader} from './pool-presence-0cd07c4-fixture.ts';

const UUID='0f0e0d0c-0b0a-4908-8706-050403020100';
/** A version-2 record, as the writer before this change (df403e4ee7) wrote it. */
function versionTwo(tree:string,branch:string,state:'attached'|'detached'|'detach-pending',at=1_000):void{
  const root=lstatSync(tree);
  writeFileSync(workerPresenceFile(tree),JSON.stringify({version:2,branch,dev:root.dev,ino:root.ino,state,detachedAt:state==='detached'?at:null,
    ...(state==='detach-pending'?{detachRequest:{id:UUID,at,pid:process.pid,identity:UUID+' '+process.pid+' 1'},pendingReason:'awaiting complete ownership observation'}:{})})+'\n');
}
const tree=(root:string,name:string)=>{const path=join(root,name);mkdirSync(path);return path;};

test('a pre-change probe reads every record this writer leaves as the state it names',t=>{
  const root=testScratch(t,'presence-pre-change'),attached=tree(root,'1'),detached=tree(root,'2');
  writeWorkerPresence(attached,'101','attached',5_000);writeWorkerPresence(detached,'102','detached',5_000);
  assert.deepEqual(preChangeReader(attached,'101'),{state:'attached',detachedAt:null});
  assert.deepEqual(preChangeReader(detached,'102'),{state:'detached',detachedAt:5_000});
  assert.deepEqual(workerPresence(detached,'102'),{state:'detached',detachedAt:5_000});
});

for(const state of ['detached','detach-pending'] as const)
test('a version-2 '+state+' record, the phantom promise of 0cd07c4baf18, is migrated to one the old reader parses',t=>{
  const root=testScratch(t,'presence-migrate-'+state),path=tree(root,'4');
  versionTwo(path,'104',state,7_000);
  // Control: the old reader takes the version-2 record for an attached cold build.
  const before=preChangeReader(path,'104');
  assert.equal(before.state,'attached');assert.match(before.diagnostic??'',/unsupported future state version 2/);
  assert.deepEqual(workerPresence(path,'104'),{state:'detached',detachedAt:7_000});
  assert.equal(migrationPending(path,'104'),true);
  assert.equal(migrateWorkerPresence(path,'104'),true);
  assert.equal(JSON.parse(readFileSync(workerPresenceFile(path),'utf8')).version,1);
  assert.deepEqual(preChangeReader(path,'104'),{state:'detached',detachedAt:7_000});
  assert.deepEqual(workerPresence(path,'104'),{state:'detached',detachedAt:7_000});
  assert.equal(migrationPending(path,'104'),false);assert.equal(migrateWorkerPresence(path,'104'),false);
});

test('a version-2 attached record migrates as attached; a future version is never rewritten',t=>{
  const root=testScratch(t,'presence-migrate-attached'),path=tree(root,'5'),future=tree(root,'6');
  versionTwo(path,'105','attached');
  assert.equal(migrateWorkerPresence(path,'105'),true);
  assert.deepEqual(preChangeReader(path,'105'),{state:'attached',detachedAt:null});
  const root6=lstatSync(future),text=JSON.stringify({version:3,branch:'106',dev:root6.dev,ino:root6.ino,state:'gone'})+'\n';
  writeFileSync(workerPresenceFile(future),text);
  assert.equal(workerPresence(future,'106').state,'attached');assert.match(workerPresence(future,'106').diagnostic??'',/version 3/);
  assert.equal(migrateWorkerPresence(future,'106'),false);
  assert.throws(()=>writeWorkerPresence(future,'106','detached',1),/version 3/);
  assert.equal(readFileSync(workerPresenceFile(future),'utf8'),text);
});
