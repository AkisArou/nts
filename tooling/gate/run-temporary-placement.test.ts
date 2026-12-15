import assert from 'node:assert/strict';
import {test} from 'node:test';
import {chmodSync,lstatSync,mkdirSync,readFileSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {ENVIRONMENT_CONTEXT} from '../differential/oracle-seal/main.ts';
import {captureRunTemporary} from './run-temporary.ts';
import {adoptPreparedRunTemporary} from './run-temporary-lifetime.ts';
import {registerRunTemporaryLaunch} from './run-temporary-receipt.ts';
import {acquireTemporaryPlacement,observeTemporaryUnit,validTemporaryPlacement,type TemporaryUnit} from './run-temporary-placement.ts';
import {USER_MANAGER_PROBE_MS,UserBusUnreachableError,type UserManagerSpawn} from './user-manager.ts';
import {durableRecord} from './durable-record.ts';
import {testScratch} from './test-scratch.ts';

const rank='nts-ragentjob.slice',slice='nts-ragentjob-r12345678.slice',unit='fixture.service';
const root='/user.slice/user-1000.slice/user@1000.service/nts.slice/'+rank;
const invocation='a'.repeat(32),launcher='launcher.scope';
const sliceGroup=root+'/'+slice;
const active=(group:string,extra:Partial<TemporaryUnit>={}):TemporaryUnit=>
  ({load:'loaded',state:'active',group,slice:'',invocation,bindsTo:[],boundBy:[],after:[],...extra});

for(const phase of ['tooling-setup','tooling-cleanup'] as const)test(`a withheld placement response holds ${phase} within the manager probe bound`,()=>{
  const timeout=Object.assign(Error('fixture withheld the systemctl reply'),{code:'ETIMEDOUT'});
  let calls=0;
  const withheld:UserManagerSpawn=(command,args,options)=>{
    calls++;
    assert.equal(command,'systemctl');
    assert.deepEqual(args.slice(0,4),['--user','show','--all',unit]);
    assert.equal(options.encoding,'utf8');
    assert.equal(options.timeout,USER_MANAGER_PROBE_MS);
    assert.equal(options.killSignal,'SIGKILL');
    return {pid:1,output:[],stdout:'',stderr:'',status:null,signal:'SIGKILL',error:timeout};
  };
  assert.throws(()=>observeTemporaryUnit(unit,phase,withheld),error=>{
    assert.ok(error instanceof UserBusUnreachableError);
    assert.equal(error.kind,'user-manager');
    assert.equal(error.phase,phase);
    assert.equal(error.cause,timeout);
    assert.match(error.message,/fixture\.service: systemd user manager did not answer within/);
    return true;
  });
  assert.equal(calls,1);
});

test('only an exact parent slice with an ordered owner binding widens acquisition',()=>{
  const member=sliceGroup+'/'+unit,owner=active(member,{slice});
  const acquired=acquireTemporaryPlacement(unit,owner,member,at=>{
    assert.equal(at,slice);
    return active(sliceGroup,{bindsTo:[launcher],after:[launcher]});
  });
  assert.deepEqual(acquired,{group:member,slice:{unit:slice,group:sliceGroup,invocation}});
  assert.equal(validTemporaryPlacement(acquired,unit),true);
  assert.equal(validTemporaryPlacement({...acquired,slice:{unit:rank,group:root,invocation}},unit),false);
  assert.deepEqual(acquireTemporaryPlacement(unit,owner,member,()=>active(sliceGroup,{bindsTo:[launcher]})),{group:member});
  assert.deepEqual(acquireTemporaryPlacement(unit,active(root+'/'+unit,{slice:rank}),root+'/'+unit,
    at=>assert.fail('shared slice must not widen acquisition: '+at)),{group:root+'/'+unit});
  assert.throws(()=>acquireTemporaryPlacement(unit,owner,member+'-replaced'),/no exact cgroup placement/);
  assert.throws(()=>acquireTemporaryPlacement(unit,owner,member,()=>active(root+'/'+slice+'-replaced')),/slice has no exact placement/);
});

test('a prepared run gains its private tmp mode before it can acquire a receipt',t=>{
  const home=testScratch(t,'temporary-adoption'),run=join(home,'.cache/run'),path=join(run,'tmp');
  mkdirSync(path,{recursive:true});
  const prepared=captureRunTemporary(run,undefined,home);
  chmodSync(path,0o755);
  const adopted=adoptPreparedRunTemporary(prepared,run,home);
  assert.equal(lstatSync(path).mode&0o7777,0o700);
  assert.equal(adopted.ino,prepared.ino);
  chmodSync(run,0o770);
  assert.throws(()=>adoptPreparedRunTemporary(prepared,run,home),/parent is writable by other users/);
});

test('an escaping launch publishes its binding even when the payload has nested scratch',t=>{
  const home=testScratch(t,'temporary-binding'),run=join(home,'.cache/run');
  const temporary=captureRunTemporary(run,undefined,home),s=lstatSync(run),token=temporary.creation!.token;
  const file=join(run,'temporary-owner-'+token+'.json'),backstop=`nts-tmp${token.replaceAll('-','')}.service`;
  const receipt={version:1,token,run,temporary,parent:{path:run,dev:s.dev,ino:s.ino,uid:s.uid},
    owner:'00000000-0000-0000-0000-000000000000 1 1',unit,invocation,backstop,placement:{group:root+'/'+unit}};
  writeFileSync(join(temporary.path,'.nts-run-token'),token);durableRecord(file,receipt);
  const child=captureRunTemporary(join(temporary.path,'job'),temporary,home);
  const env={HOME:home,[ENVIRONMENT_CONTEXT]:JSON.stringify({temporary:child})};
  const bindings=()=>JSON.parse(readFileSync(file,'utf8')).bindings;
  const register=(name:string,owner:string|undefined,destination?:string)=>registerRunTemporaryLaunch(name,owner,{slice:destination,env},{});
  assert.throws(()=>register('fixture-escape.scope',undefined,rank),/lacks a bound unit/);
  assert.equal(bindings(),undefined);
  register(slice,unit);
  register('fixture-worker.scope',undefined,slice);
  register('fixture-escape.scope',unit,rank);
  register('fixture-escape.scope',unit,rank);
  assert.deepEqual(bindings(),[{unit:slice,boundTo:unit},{unit:'fixture-escape.scope',boundTo:unit,slice:rank}]);
  assert.throws(()=>register('fixture-escape.scope',launcher,rank),/launch binding changed/);
});
