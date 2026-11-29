import assert from 'node:assert/strict';
import test from 'node:test';
import {COUNT_INSTRUMENT,COUNT_INSTRUMENT_EXIT,COUNT_TARGET_INSTRUCTIONS,CountFailure,instructionCount,netCount} from './count-driver.ts';
import {spawnSync} from 'node:child_process';
import {fileURLToPath} from 'node:url';
import {testScratch} from '../gate/test-scratch.ts';
import {testEnvironment} from '../gate/test-environment.ts';

test('the active pinned PMU must measure the whole instruction bracket',()=>{
  assert.equal(instructionCount('<not counted>,,cpu_atom/instructions/u,0,0.00,,\n319719383,,cpu_core/instructions/u,20645101,100.00,,\n'),319719383);
  assert.equal(instructionCount('80,,instructions:u,10,100.00,,\n'),80);
  for(const input of ['5,,cpu_core/instructions/u,10,50.00,,\n','no counters here\n'])assert.throws(()=>instructionCount(input),/count driver:/);
});

test('count sizing uses instructions and subtracts the matching empty bracket',async()=>{
  const calls:{n:number;warmup:number;arm:string}[]=[];
  const result=await netCount(async(n,warmup,arm)=>{
    calls.push({n,warmup,arm});
    // Setup costs can differ after warmup; the matching empty bracket owns it.
    return {instructions:(warmup?2300:2000)+n*6_000_000,value:{n,warmup,checksum:'same',nsPerOp:n?1:0}};
  });
  const reps=Math.ceil(COUNT_TARGET_INSTRUCTIONS/6_000_000);
  assert.deepEqual(calls,[{n:0,warmup:0,arm:'probe-empty'},{n:1,warmup:0,arm:'probe-1'},
    {n:0,warmup:reps,arm:'empty'},{n:reps,warmup:reps,arm:'work'}]);
  assert.equal(result.instructions,reps*6_000_000);assert.equal(result.instrument,COUNT_INSTRUMENT);
  assert.equal(result.calibration.probe_operations,1);
});

// node's empty brackets, measured for #992: 80k-235k user instructions from
// its own threads, moving by more than one cold event-state operation costs.
const noisy=(perOperation:number)=>{
  const floors=[106_047,98_518-8_000,235_257,219_103,102_054];let draw=0;
  return async(n:number,warmup:number)=>({instructions:floors[draw++%floors.length]!+n*perOperation,
    value:{n,warmup,checksum:'same',nsPerOp:n?1:0}});
};

test('a probe whose one operation is under its empty bracket grows until it resolves',async()=>{
  const calls:number[]=[],sample=noisy(8_000);
  const result=await netCount(async(n,warmup,arm)=>{if(arm.startsWith('probe'))calls.push(n);return sample(n,warmup);});
  // 1 and 16 operations sit inside the noise; 256 nets 2.0M against 106k.
  assert.deepEqual(calls,[0,1,16,256]);
  assert.equal(result.calibration.probe_operations,256);
  const estimate=result.calibration.per_operation_instructions;
  assert.ok(Math.abs(estimate-8_000)/8_000<0.15,'resolved estimate '+estimate);
  assert.ok(result.instructions>0);
});

test('a probe that never clears its empty bracket is an instrument failure that names its numbers',async()=>{
  await assert.rejects(netCount(async(n,warmup)=>({instructions:100_000+(n%2)*50,value:{n,warmup,checksum:'same',nsPerOp:1}})),
    (error:unknown)=>error instanceof CountFailure&&
      /count driver: a probe of 50000000 operations netted 0 instructions, under 10 times its empty bracket's 100000/.test(error.message));
  // Control: a program whose answer changes between brackets is the program's failure, not the counter's.
  await assert.rejects(netCount(async(n,warmup,arm)=>({instructions:2000+n*6_000_000,
    value:{n,warmup,checksum:arm==='work'?'changed':'same',nsPerOp:1}})),
    (error:unknown)=>!(error instanceof CountFailure)&&/count driver: checksums disagree/.test(String(error)));
});

test('a changed checksum or work request and nonpositive net counts refuse',async()=>{
  for(const mode of ['checksum','work','net'])await assert.rejects(netCount(async(n,warmup,arm)=>({
    instructions:mode==='net'?2000:2000+n*6_000_000,
    value:{n:mode==='work'?n+1:n,warmup,checksum:mode==='checksum'&&arm==='work'?'changed':'same',nsPerOp:1},
  })),/count driver:/);
});

test('the driver exits with its own status when its instrument fails, so the row is held, not lost',t=>{
  const folder=testScratch(t,'count-driver-exit');
  const ran=spawnSync(process.execPath,[fileURLToPath(new URL('./count-driver.ts',import.meta.url)),'4',folder,'--','true'],{encoding:'utf8',env:testEnvironment()});
  assert.equal(ran.status,COUNT_INSTRUMENT_EXIT,ran.stderr);
  assert.match(ran.stderr,/count instrument failed: .*CPU must be outside 4-5/);
});
