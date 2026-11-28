import assert from 'node:assert/strict';
import {test} from 'node:test';
import {existsSync} from 'node:fs';
import {join} from 'node:path';
import {fixtureEnvironment} from './test-environment.ts';
import {ownMemory} from './test-memory.ts';
import {testScratch} from './test-scratch.ts';
import {whileWaitingForDisk} from './disk-wait-fixture.ts';

test('the tooling-load build waits for its disk floor before opening its Cargo log',async t=>{
  const root=testScratch(t,'tooling-load-disk'),log=join(root,'build.log');
  const env={...fixtureEnvironment(t),...ownMemory(join(root,'owned'),{disk:{freeBytes:39*2**30,freeInodes:100}})};
  const source=`import {buildToolingLoadCompiler} from ${JSON.stringify(new URL('./tooling-load.ts',import.meta.url).href)};
buildToolingLoadCompiler(${JSON.stringify(root)},process.env,${JSON.stringify(log)});`;
  await whileWaitingForDisk(process.execPath,['--input-type=module','-e',source],{env},wait=>{
    assert.deepEqual([wait.what,wait.path,wait.freeBytes,wait.floorBytes],['the tooling-load compiler build',join(root,'target'),39*2**30,40*2**30]);
    assert.equal(existsSync(log),false,'no Cargo command or log allocation precedes admission');
  });
});
