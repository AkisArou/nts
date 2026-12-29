import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {test} from 'node:test';
import {fileURLToPath} from 'node:url';

for(const [name,args,env] of [
  ['a gate step',['--suite','typescript'],{NTS_GATE_STEP:'typescript-c'}],
  ['test262',[],{}],
] as const)test(name+' refuses kept answers',()=>{
  const {NTS_GATE_STEP:_,...base}=process.env;
  const ran=spawnSync(process.execPath,[fileURLToPath(new URL('conformance262.ts',import.meta.url)),'--kept-answers',...args],
    {env:{...base,...env,NTS_BIN:process.execPath},encoding:'utf8'});
  assert.notEqual(ran.status,0);
  assert.match(ran.stdout+ran.stderr,/--kept-answers checks a change on the TypeScript suite/);
});
