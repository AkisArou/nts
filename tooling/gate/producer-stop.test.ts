// A producer's owner passes its signal on and joins it within a bound: one
// that drains is joined, one that ignores the signal is killed, and one whose
// descendant still holds its output fails, each by its name, never waiting on.
import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {test} from 'node:test';
import {joinedThen,producer} from './producer-stop.ts';
import {fixtureEnvironment} from './test-environment.ts';
import {waitFor} from './test-wait.ts';

/** A node child running `source`, ready once it has printed "ready". It
 * lives while its standard input, the test's pipe, is open; what it starts
 * can live while its descriptor 3, another of the test's pipes, is. */
async function child(t:Parameters<typeof fixtureEnvironment>[0],source:string){
  const process_=spawn(process.execPath,['-e',source+"process.stdin.resume();console.log('ready');"],{env:fixtureEnvironment(t),stdio:['pipe','pipe','pipe','pipe']});
  let output='';
  process_.stdout.on('data',part=>{output+=part;});process_.stderr.on('data',part=>{output+=part;});
  const closed=new Promise<void>(resolve=>process_.once('close',()=>resolve()));
  t.after(async()=>{process_.stdin.end();(process_.stdio[3] as NodeJS.WritableStream).end();if(process_.exitCode===null&&process_.signalCode===null)process_.kill('SIGKILL');await closed;});
  await waitFor('the child ready',()=>output.includes('ready'),{stopped:()=>process_.exitCode!==null?'exited '+process_.exitCode+': '+output:undefined});
  return {process:process_,output:()=>output};
}

test('a producer told to stop drains on its signal and is joined',async t=>{
  const {process:drains,output}=await child(t,"process.on('SIGTERM',()=>{console.log('drained');process.exit(0);});");
  const owned=producer(drains,'draining producer');
  owned.stop('SIGTERM');
  owned.stop('SIGINT');
  await owned.joined(10_000);
  assert.match(output(),/drained/);
  assert.equal(drains.exitCode,0,'its first signal is the one passed on');
});

test('a producer that ignores its signal is killed past its bound, and its join fails by its name',async t=>{
  const {process:deaf}=await child(t,"process.on('SIGTERM',()=>{});");
  const owned=producer(deaf,'deaf producer');
  owned.stop('SIGTERM');
  await assert.rejects(owned.joined(200),/^Error: deaf producer: not closed 0\.2 s after its SIGTERM; killed$/);
  assert.equal(deaf.signalCode,'SIGKILL');
});

test('a producer that exits while a descendant holds its output fails its join by its name',async t=>{
  // The descendant inherits the producer's output, and outlives it until the
  // test ends its descriptor 3.
  const {process:parent}=await child(t,"require('node:child_process').spawn(process.execPath,['-e','new (require(\"node:net\").Socket)({fd:3,readable:true}).resume()'],{stdio:['ignore','inherit','inherit','inherit']});"
    +"process.on('SIGTERM',()=>process.exit(0));");
  const owned=producer(parent,'orphaning producer');
  owned.stop('SIGTERM');
  await assert.rejects(owned.joined(2_000),/^Error: orphaning producer: not closed 2 s after its SIGTERM; it exited, and a descendant still holds its output$/);
  assert.equal(parent.exitCode,0);
});

test('what drains after a producer is joined after it, and a failure of either never hides the other',async t=>{
  const {process:deaf}=await child(t,"process.on('SIGTERM',()=>{});");
  const owned=producer(deaf,'deaf producer'),order:string[]=[];
  owned.stop('SIGTERM');
  const after=async()=>{order.push('after, the producer '+(deaf.signalCode??'running'));throw Error('its reader did not drain');};
  await assert.rejects(joinedThen(owned,after,200),(error:unknown)=>{
    assert.ok(error instanceof AggregateError);
    assert.match(error.message,/^Error: deaf producer: not closed 0\.2 s after its SIGTERM; killed; Error: its reader did not drain$/);
    return true;
  });
  assert.deepEqual(order,['after, the producer SIGKILL']);
});
