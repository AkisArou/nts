import assert from 'node:assert/strict';
import {test} from 'node:test';
import {acquireTemporaryPlacement,validTemporaryPlacement,type TemporaryUnit} from './run-temporary-placement.ts';

const rank='nts-ragentjob.slice',slice='nts-ragentjob-r12345678.slice',unit='fixture.service';
const root='/user.slice/user-1000.slice/user@1000.service/nts.slice/'+rank;
const invocation='a'.repeat(32),launcher='launcher.scope';
const sliceGroup=root+'/'+slice;
const active=(group:string,extra:Partial<TemporaryUnit>={}):TemporaryUnit=>
  ({load:'loaded',state:'active',group,slice:'',invocation,bindsTo:[],boundBy:[],after:[],...extra});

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
