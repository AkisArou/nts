import assert from 'node:assert/strict';
import {closeSync,existsSync,openSync,readFileSync,unlinkSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {test} from 'node:test';
import {fixtureEnvironment} from './test-environment.ts';
import {testScratch} from './test-scratch.ts';
import {spawnTest} from './test-wait.ts';
import {UserBusUnreachableError} from './user-manager.ts';

test('spawnTest restores only a fresh receipt from its failed direct child',t=>{
  const root=testScratch(t,'host-state-receipts'),binary=join(root,'systemctl'),marker=join(root,'grant-path');
  writeFileSync(binary,"#!/bin/sh\nprintf '%s\\n' 'Failed to stop fixture.service: Connection timed out' >&2\nexit 1\n",{mode:0o755});
  const env=fixtureEnvironment(t,{PATH:root+':'+process.env.PATH});
  const owner=new URL('./user-manager.ts',import.meta.url).href;
  const entry=new URL('../differential/command-entry/main.ts',import.meta.url).href;
  const receipt=new URL('../differential/command-entry/host-state-receipt.ts',import.meta.url).href;
  const checkReport=new URL('../differential/check-report.ts',import.meta.url).href;
  const child=join(root,'child.mjs');
  writeFileSync(child,`
import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {closeSync,fstatSync,readSync,writeFileSync,readFileSync} from 'node:fs';
import {join} from 'node:path';
import {runAsCommand} from ${JSON.stringify(entry)};
import {HOST_STATE_GRANT_FD,openHostStateGrant,publishUserManagerFault} from ${JSON.stringify(receipt)};
import {reportCheckFailure} from ${JSON.stringify(checkReport)};
import {userManager,UserBusUnreachableError} from ${JSON.stringify(owner)};
const mode=process.argv[2];
const direct=!mode.startsWith('grandchild');
const grant=direct&&peekGrant();
function peekGrant(){
  try{
    const info=fstatSync(HOST_STATE_GRANT_FD);
    if(!info.isFile()||!info.size)return;
    const bytes=Buffer.alloc(info.size);
    readSync(HOST_STATE_GRANT_FD,bytes,0,bytes.length,0);
    return JSON.parse(bytes.toString('utf8'));
  }catch{return undefined;}
}
if(grant)writeFileSync(${JSON.stringify(marker)},grant.directory);
const forwarded=mode==='recover'?openHostStateGrant(grant):undefined;
if(mode==='grandchild')assert.equal(peekGrant(),undefined);
runAsCommand(import.meta.url,()=>{
  if(grant||mode==='grandchild-forwarded')assert.throws(()=>fstatSync(HOST_STATE_GRANT_FD),{code:'EBADF'});
  if(mode==='throw'||!direct)userManager('systemctl',['stop','fixture.service'],{phase:'tooling-cleanup'});
  if(mode==='recover'){
    try{
      const env=Object.fromEntries(Object.entries(process.env));
      const ordinary=spawnSync(process.execPath,[import.meta.filename,'grandchild'],{env,encoding:'utf8'});
      const explicit=spawnSync(process.execPath,[import.meta.filename,'grandchild-forwarded'],
        {env,encoding:'utf8',stdio:['pipe','pipe','pipe',forwarded]});
      for(const child of [ordinary,explicit]){
        assert.equal(child.status,1,child.stderr);
        assert.match(child.stderr,/UserBusUnreachableError/);
      }
      return 0;
    }finally{closeSync(forwarded);}
  }
  if(mode==='forged'){
    assert.throws(()=>publishUserManagerFault({kind:'user-manager',message:'made up'}),/requires a classified user-manager error/);
    return 124;
  }
  if(mode==='ordinary'){
    console.error('systemd user bus unreachable: echoed diagnostic');
    return 124;
  }
  let fault;
  try{userManager('systemctl',['stop','fixture.service'],{phase:'tooling-cleanup'});}
  catch(error){assert.ok(error instanceof UserBusUnreachableError);fault=error;}
  if(mode==='check'||mode==='check-failed')return reportCheckFailure(fault,{},mode==='check-failed'?1:0);
  publishUserManagerFault(fault);
  if(mode==='duplicate'){
    assert.throws(()=>publishUserManagerFault(fault),/duplicate test host-state receipt/);
  }
  if(mode==='wrong-nonce'){
    const path=join(grant.directory,'receipt');
    writeFileSync(path,readFileSync(path,'utf8').replace(grant.nonce,'foreign'));
  }
  return mode==='success'?0:124;
});
`);
  const run=(mode:string,hostStateReceipt?:false)=>spawnTest(process.execPath,[child,mode],{env,encoding:'utf8',stdio:[],hostStateReceipt});
  const cleaned=()=>assert.equal(existsSync(readFileSync(marker,'utf8')),false,'the receipt directory was removed');
  assert.throws(()=>run('throw'),(error:unknown)=>error instanceof UserBusUnreachableError
    &&error.phase==='tooling-cleanup'&&/fixture.service \(2 attempts\)/.test(error.message));
  cleaned();
  assert.equal(run('ordinary').status,124);cleaned();
  assert.equal(run('forged').status,124);cleaned();
  assert.throws(()=>run('check'),UserBusUnreachableError);cleaned();
  assert.notEqual(run('check-failed').status,0);cleaned();
  const recovered=run('recover');assert.equal(recovered.status,0,recovered.stderr);cleaned();
  assert.equal(run('throw',false).status,1);
  assert.throws(()=>run('success'),/receipt requires a non-zero child exit status/);cleaned();
  assert.throws(()=>run('duplicate'),/duplicate test host-state receipt/);cleaned();
  assert.throws(()=>run('wrong-nonce'),/test host-state receipt nonce mismatch/);cleaned();
});

test('command entry leaves an unrelated descriptor 3 intact',t=>{
  const root=testScratch(t,'foreign-command-descriptor'),input=join(root,'input'),child=join(root,'child.mjs');
  const entry=new URL('../differential/command-entry/main.ts',import.meta.url).href;
  const receipt=new URL('../differential/command-entry/host-state-receipt.ts',import.meta.url).href;
  writeFileSync(input,JSON.stringify({format:'unrelated-protocol',directory:root,nonce:'unrelated',parent:process.pid}));
  writeFileSync(child,`
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {runAsCommand} from ${JSON.stringify(entry)};
import {HOST_STATE_GRANT_FD,publishUserManagerFault} from ${JSON.stringify(receipt)};
import {UserBusUnreachableError} from ${JSON.stringify(new URL('./user-manager.ts',import.meta.url).href)};
runAsCommand(import.meta.url,()=>{
  const input=JSON.parse(readFileSync(HOST_STATE_GRANT_FD,'utf8'));
  assert.equal(input.format,'unrelated-protocol');
  publishUserManagerFault(new UserBusUnreachableError('tooling-setup','fictional bus fault'));
  return 124;
});
`);
  const fd=openSync(input,'r');
  try{
    unlinkSync(input);
    const result=spawnTest(process.execPath,[child],{env:fixtureEnvironment(t),encoding:'utf8',
      hostStateReceipt:false,stdio:['pipe','pipe','pipe',fd]});
    assert.equal(result.status,124,result.stderr);
    assert.equal(existsSync(join(root,'receipt')),false);
  }finally{closeSync(fd);}
});

test('spawnTest removes the grant if spawning throws or the hang guard fires',t=>{
  const code=`
import assert from 'node:assert/strict';
import children from 'node:child_process';
import {existsSync,fstatSync,readFileSync,readdirSync} from 'node:fs';
import {mock} from 'node:test';
import {HOST_STATE_GRANT_FD} from ${JSON.stringify(new URL('../differential/command-entry/host-state-receipt.ts',import.meta.url).href)};
let mode,directory,fd;
const exports={...children,spawnSync:(_command,_args,options)=>{
  fd=options.stdio[HOST_STATE_GRANT_FD];
  ({directory}=JSON.parse(readFileSync(fd,'utf8')));
  assert.deepEqual(readdirSync(directory),[]);
  if(mode==='throw')throw Error('controlled spawn error');
  return {status:null,signal:'SIGTERM',error:Object.assign(Error('controlled timeout'),{code:'ETIMEDOUT'})};
}};
mock.module('node:child_process',{exports});
const {spawnTest}=await import(${JSON.stringify(new URL('./test-wait.ts',import.meta.url).href)});
for (mode of ['throw','timeout']){
  assert.throws(()=>spawnTest('mocked-command',[],{env:{},encoding:'utf8'}),mode==='throw'?/controlled spawn error/:/test hung waiting for mocked-command/);
  assert.equal(existsSync(directory),false);
  assert.throws(()=>fstatSync(fd),{code:'EBADF'});
}`;
  const result=spawnTest(process.execPath,['--experimental-test-module-mocks','--input-type=module','-e',code],
    {env:fixtureEnvironment(t),encoding:'utf8'});
  assert.equal(result.status,0,result.stderr);
});
