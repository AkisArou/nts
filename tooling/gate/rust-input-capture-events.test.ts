import assert from 'node:assert/strict';
import {test} from 'node:test';
import {captureAnnouncer,captureEvent} from './rust-input-capture-events.ts';

const receipt={path:'/trace/binary-3.prepared.json',sha256:'a'.repeat(64),bytes:12};

test('only a well-formed announcement of a capture is one; anything else is left to its file',()=>{
  assert.deepEqual(captureEvent({kind:'capture-open',file:'binary-3.raw.gz',prepared:receipt}),{kind:'capture-open',file:'binary-3.raw.gz',prepared:receipt});
  assert.deepEqual(captureEvent({kind:'capture-closed',file:'binary-3.raw.gz',execution:null}),{kind:'capture-closed',file:'binary-3.raw.gz',execution:null});
  assert.deepEqual(captureEvent({kind:'capture-closed',file:'binary-3.raw.gz',execution:receipt,extra:1}),{kind:'capture-closed',file:'binary-3.raw.gz',execution:receipt});
  assert.deepEqual(captureEvent({kind:'capture-complete',file:'cargo.raw.gz'}),{kind:'capture-complete',file:'cargo.raw.gz'});
  for(const [name,value] of [
    ['not an object','capture-open'],
    ['another kind',{kind:'capture-started',file:'binary-3.raw.gz'}],
    ['a path outside the trace',{kind:'capture-open',file:'../binary-3.raw.gz',prepared:receipt}],
    ['no prepared receipt',{kind:'capture-open',file:'binary-3.raw.gz'}],
    ['a relative receipt',{kind:'capture-open',file:'binary-3.raw.gz',prepared:{...receipt,path:'binary-3.prepared.json'}}],
    ['a malformed digest',{kind:'capture-closed',file:'binary-3.raw.gz',execution:{...receipt,sha256:'x'}}],
    ['an empty receipt',{kind:'capture-closed',file:'binary-3.raw.gz',execution:{...receipt,bytes:0}}],
    ['Cargo followed',{kind:'capture-open',file:'cargo.raw.gz',prepared:receipt}],
    ['a binary complete before the tests end',{kind:'capture-complete',file:'binary-3.raw.gz'}],
  ] as const)assert.equal(captureEvent(value),undefined,name);
});

test('a process without an IPC channel announces nothing',()=>{
  assert.equal(captureAnnouncer({send:undefined,channel:undefined} as unknown as NodeJS.Process),undefined);
  const sent:unknown[]=[];let unreferenced=false;
  const announce=captureAnnouncer({send:(message:unknown)=>{sent.push(message);return true;},channel:{unref:()=>{unreferenced=true;}}} as unknown as NodeJS.Process);
  assert.ok(announce);assert.ok(unreferenced,'the channel never keeps the tests alive');
  announce({kind:'capture-complete',file:'cargo.raw.gz'});
  assert.deepEqual(sent,[{kind:'capture-complete',file:'cargo.raw.gz'}]);
  const closed=captureAnnouncer({send:()=>{throw Error('channel closed');},channel:{unref:()=>{}}} as unknown as NodeJS.Process);
  assert.doesNotThrow(()=>closed!({kind:'capture-complete',file:'cargo.raw.gz'}),'a lost announcement costs time, never the run');
});
