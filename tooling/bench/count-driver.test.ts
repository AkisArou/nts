import assert from 'node:assert/strict';
import test from 'node:test';
import {COUNT_HASH_KEY,COUNT_INSTRUMENT,COUNT_INSTRUMENT_EXIT,COUNT_TARGET_INSTRUCTIONS,CountFailure,countedEnvironment,countedRunFailure,instructionCount,netCount,replayRepetitions} from './count-driver.ts';
import {spawnSync} from 'node:child_process';
import {readFileSync} from 'node:fs';
import {join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {testScratch} from '../gate/test-scratch.ts';
import {testEnvironment} from '../gate/test-environment.ts';
import {cpuList,gateCpus,inheritedCpus} from '../gate/affinity.ts';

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
  assert.deepEqual(result.calibration,{reps,warmup:reps,target_instructions:COUNT_TARGET_INSTRUCTIONS,
    probe_operations:1,per_operation_instructions:6_000_000});
});

test('replay skips the probes and repeats the original warmup and counted work',async()=>{
  const calls:unknown[]=[];
  const sample=(checksum:string)=>async(n:number,warmup:number,arm:string)=>{
    calls.push({n,warmup,arm});
    return {instructions:2200+n*1621,value:{n,warmup,checksum:arm==='work'?checksum:'same',nsPerOp:n?1:0}};
  };
  const reps=60_167;
  const result=await netCount(sample('same'),reps);
  assert.deepEqual(calls,[{n:0,warmup:reps,arm:'empty'},{n:reps,warmup:reps,arm:'work'}]);
  assert.equal(result.instructions,reps*1621);
  assert.deepEqual(result.calibration,{reps,warmup:reps,replay:true});
  await assert.rejects(netCount(sample('changed'),reps),/checksums disagree/);
});

test('only listed executables replay, and each driver validates the entire packet',()=>{
  const path='/build/event-state.nts';
  const packet='{"event-state.nts":60167,"event-state.ntsllvm":63107,"str-compare.nts":703}';
  assert.equal(replayRepetitions(undefined,path),undefined);
  assert.equal(replayRepetitions(packet,path),60167);
  assert.equal(replayRepetitions(packet,'/build/event-state.ntsllvm'),63107);
  assert.equal(replayRepetitions(packet,'/build/str-compare.nts'),703);
  for(const name of ['event-state.ntsf64','event-state.C++','java','unlisted.nts']){
    const unlisted='/build/'+name;
    assert.equal(replayRepetitions(packet,unlisted),undefined);
    assert.throws(()=>replayRepetitions('{"event-state.ntsf64":60167}',unlisted),/invalid replay executable event-state.ntsf64/);
    assert.throws(()=>replayRepetitions('{"event-state.nts":1.5}',unlisted),/event-state.nts repetitions must be a whole number/);
  }
  for(const value of [0,-5,1.5,'1',50_000_001])assert.throws(
    ()=>replayRepetitions(JSON.stringify({'event-state.nts':value}),path),/event-state.nts repetitions must be a whole number/);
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
  assert.ok('probe_operations' in result.calibration);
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

test('a counted run that fails is the program\'s only when perf ran it to its end and passed its status through',()=>{
  // perf's own CSV after a program it ran ended, as perf 6.x writes it on a hybrid CPU.
  const ran='\n<not counted>,,cpu_atom/instructions/u,0,0.00,,\n2293106,,cpu_core/instructions/u,1293660,100.00,,\n';
  const header='# started on Sun Nov 29 15:00:00 2026\n\n';
  const status=(code:number|null,signal:NodeJS.Signals|null=null)=>({status:code,signal});
  // Controls: the program's own exit and its own crash are its outcome.
  assert.equal(countedRunFailure(status(3),ran),'program');
  assert.equal(countedRunFailure(status(128+11),ran),'program');
  assert.equal(countedRunFailure(status(128+6),ran),'program');
  // perf failed its own setup (an event it could not open, a busy counter) and never ran the program.
  assert.equal(countedRunFailure(status(255),null),'instrument');
  assert.equal(countedRunFailure(status(255),header),'instrument');
  assert.equal(countedRunFailure(status(129),''),'instrument');
  // timeout's bound on a loaded machine, or its failure to run perf.
  assert.equal(countedRunFailure(status(124),ran),'instrument');
  assert.equal(countedRunFailure(status(127),null),'instrument');
  // The OOM killer's SIGKILL of the counted program, which perf reports as 137 with its counter line.
  assert.equal(countedRunFailure(status(128+9),ran),'instrument');
  // A wrapper ended by a signal says nothing of the program.
  assert.equal(countedRunFailure(status(null,'SIGKILL'),ran),'instrument');
});

// A keyed table's probe work depends on the process hash key, which a program
// otherwise draws fresh each run: a count is repeatable only under one fixed
// key, set where the counted program's environment is made, last.
test('the counted environment holds the fixed hash key, whatever key its caller holds',()=>{
  for(const caller of [{NTS_HASH_KEY:'0123456789abcdef'},{}])
    assert.equal(countedEnvironment({PATH:'/usr/bin',...caller},'/count').NTS_HASH_KEY,COUNT_HASH_KEY);
});

test('the counted program receives the fixed hash key through perf and taskset',t=>{
  const folder=testScratch(t,'count-driver-hash-key');
  // Any CPU this test may use, never the measurement core.
  const cpu=cpuList(gateCpus(inheritedCpus()))[0]!;
  const driver=fileURLToPath(new URL('./count-driver.ts',import.meta.url));
  for(const [name,caller] of [['caller','0123456789abcdef'],['none',undefined]] as const){
    const report=join(folder,name+'.key'),env=testEnvironment();
    if(caller===undefined)delete env.NTS_HASH_KEY;else env.NTS_HASH_KEY=caller;
    // The program reports the key it received and fails, which ends the count
    // as the program's own outcome once perf has run it to its end.
    const ran=spawnSync(process.execPath,[driver,String(cpu),join(folder,name),'--',
      '/bin/sh','-c','printf %s "${NTS_HASH_KEY-absent}" > "$1"; exit 7','sh',report],{encoding:'utf8',env});
    assert.notEqual(ran.status,COUNT_INSTRUMENT_EXIT,'perf could not count the program here, so it never ran: '+ran.stderr);
    assert.match(ran.stderr,/counted run failed \(status 7\)/);
    assert.equal(readFileSync(report,'utf8'),COUNT_HASH_KEY,'the key the counted program received with caller key '+name);
  }
});
