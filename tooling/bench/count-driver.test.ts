import assert from 'node:assert/strict';
import test from 'node:test';
import {COUNT_HASH_KEY,COUNT_INSTRUMENT,COUNT_INSTRUMENT_EXIT,COUNT_TARGET_INSTRUCTIONS,CountFailure,type CountCalibration,PRIME_WINDOWS,PROBE_RESOLUTION,
  WARMUP_FLOOR_INSTRUCTIONS,type Judging,countedEnvironment,countedRunFailure,netCount,parseSettling,replayRepetitions,instructionEvent,windowCounts,windowNames,
  HORIZON_OPS,SETTLE_CAP_INSTRUCTIONS,CONFIRMATION_FLOOR,confirmationWarmup,reachOf,settlePointOf,type Recorded,GUARD_BASE_SECONDS,PARK_SECONDS,guardedRun,cpuBound,type Own,type Supervise,countDriver,CountedProgramFailed} from './count-driver.ts';
import {TIMED_WARMUP_CALLS,TIMED_WARMUP_NS} from '../../benchmarks/common/bench.mjs';
import {ChildProcess,spawn,spawnSync,type SpawnOptions} from 'node:child_process';
import {existsSync,readFileSync,writeFileSync} from 'node:fs';
import {createServer,type Server,type Socket} from 'node:net';
import {randomUUID} from 'node:crypto';
import {join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {testScratch} from '../gate/test-scratch.ts';
import {waitFor} from '../gate/test-wait.ts';
import {liveProcessStat,readProcessStat,unreadableIsAbsent} from '../differential/process-stat/main.ts';
import {testEnvironment} from '../gate/test-environment.ts';
import {cpuList,gateCpus,inheritedCpus} from '../gate/affinity.ts';

test('a window asks for the counter of the core it runs on, by the kernel\'s layout and not by the CPU\'s number',()=>{
  // Two hybrid layouts give CPU 6 different kinds; a machine of one kind names no performance cores.
  assert.equal(instructionEvent(6,'work-1','0-15'),'cpu_core/instructions,name=work-1/u');
  assert.equal(instructionEvent(6,'work-1','0-3'),'cpu_atom/instructions,name=work-1/u');
  assert.equal(instructionEvent(16,'empty-1','0-15'),'cpu_atom/instructions,name=empty-1/u');
  for(const cpu of [0,16])assert.equal(instructionEvent(cpu,'work-1',undefined),'cpu/instructions,name=work-1/u');
});

test('each window is counted on one PMU for its whole window, or the count refuses by name',()=>{
  const names=windowNames(3,2);
  assert.deepEqual(names,['empty-1','empty-2','empty-3','work-1','work-2']);
  const csv=(lines:string[])=>'# started on Mon Dec 21 00:41:35 2026\n\n'+lines.join('\n')+'\n';
  // perf 7.3's CSV for one count process on a P-core (CPU 6): one named event a window.
  const counted=['2062,,empty-1,10078,100.00,,','1387,,empty-2,2280,100.00,,','1387,,empty-3,2324,100.00,,','8001008,,work-1,1761774,100.00,,',
    '8001009,,work-2,1761790,100.00,,'];
  assert.deepEqual(windowCounts(csv(counted),names),[2062,1387,1387,8001008,8001009]);
  // On an E-core the generic event also lists the other PMU's copy, not counted.
  const hybrid=counted.flatMap(line=>[line,`<not counted>,,${line.split(',')[2]},0,0.00,,`]);
  assert.deepEqual(windowCounts(csv(hybrid),names),[2062,1387,1387,8001008,8001009]);
  // A window perf multiplexed is a scaled count, and a window it did not count is none.
  assert.throws(()=>windowCounts(csv(counted.map(line=>line.replace(',empty-2,2280,100.00',',empty-2,2280,50.00'))),names),
    /^AssertionError.*count driver: window empty-2 ran 50\.00% of its time on its PMU, so its count is scaled/s);
  assert.throws(()=>windowCounts(csv(counted.filter(line=>!line.includes(',work-2,'))),names),/count driver: window work-2 was not counted on one PMU/);
  assert.throws(()=>windowCounts(csv(counted.map(line=>line.includes(',empty-3,')?'<not counted>,,empty-3,0,0.00,,':line)),names),
    /count driver: window empty-3 was not counted on one PMU/);
  assert.throws(()=>windowCounts(csv([...counted,'1388,,empty-1,2280,100.00,,']),names),/count driver: window empty-1 was not counted on one PMU/);
});

type Window={instructions:number;value:{n:number;warmup:number;checksum:string;nsPerOp:number}};
/**
 * A count process from a per-window fixture, as the harness runs one: its
 * empty windows in order, then its priming window and its work windows, each
 * named `<process>/<window>` and told how many operations the process ran
 * before it.
 */
const inProcess=(window:(n:number,warmup:number,arm:string,done:number)=>Promise<Window>|Window)=>
  async(n:number,warmup:number,arm:string,empties:number,works:number,primes:number)=>{
    const counts:number[]=[],primed:Window[]=[],worked:Window[]=[];
    for(let i=1;i<=empties;i++)counts.push((await window(0,warmup,`${arm}/empty-${i}`,warmup)).instructions);
    for(let i=1;i<=primes;i++)primed.push(await window(n,warmup,`${arm}/work-0`,warmup+(i-1)*n));
    for(let i=1;i<=works;i++)worked.push(await window(n,warmup,`${arm}/work-${i}`,warmup+(primes+i-1)*n));
    return {value:(primed[0]??worked[0])!.value,works:worked.map(work=>work.instructions),primes:primed.map(work=>work.instructions),empties:counts};
  };
const AOT:Judging={kind:'aot'},JIT:Judging={kind:'jit',reference:null};
/** A JIT column held to a fixed reference ratio, whatever the count's size. */
const heldTo=(ratio:number):Judging=>({kind:'jit',reference:async()=>ratio});
const value=(n:number,warmup:number)=>({n,warmup,checksum:'same',nsPerOp:n?1:0});

test('count sizing uses instructions and subtracts the median of its empty windows',async()=>{
  const calls:{n:number;warmup:number;arm:string;empties:number;works:number;primes:number}[]=[];
  const windows=inProcess((n,warmup)=>
    // Setup costs can differ after warmup; the matching empty windows own it.
    ({instructions:(warmup?2300:2000)+n*6_000_000,value:value(n,warmup)}));
  const result=await netCount(async(n,warmup,arm,empties,works,primes)=>{calls.push({n,warmup,arm,empties,works,primes});return windows(n,warmup,arm,empties,works,primes);},AOT);
  const reps=Math.ceil(COUNT_TARGET_INSTRUCTIONS/6_000_000);
  // One process for the probe and one for the count, its warmup paid once.
  assert.deepEqual(calls,[{n:1,warmup:0,arm:'probe-1',empties:1,works:1,primes:0},
    {n:reps,warmup:reps,arm:`count-${reps}-${reps}`,empties:3,works:2,primes:0}]);
  assert.equal(result.instructions,reps*6_000_000);assert.equal(result.instrument,COUNT_INSTRUMENT);assert.equal(result.drift,1);
  assert.deepEqual(result.calibration,{reps,warmup:reps,empty_brackets:3,settling:AOT,target_instructions:COUNT_TARGET_INSTRUCTIONS,
    warmup_floor_instructions:0,probe_operations:1,per_operation_instructions:6_000_000,counts:[{reps,warmup:reps,net:reps*6_000_000,net_2:reps*6_000_000,spread:0}]});
});

test('replay skips the probes and counts the original warmup and work in one process',async()=>{
  const calls:unknown[]=[];
  const reps=60_167,sample=inProcess((n,warmup)=>({instructions:2200+n*1621,value:value(n,warmup)}));
  const result=await netCount(async(n,warmup,arm,empties,works,primes)=>{calls.push({n,warmup,arm,empties,works,primes});
    return sample(n,warmup,arm,empties,works,primes);},AOT,reps);
  assert.deepEqual(calls,[{n:reps,warmup:reps,arm:`count-${reps}-${reps}`,empties:3,works:2,primes:0}]);
  assert.equal(result.instructions,reps*1621);
  assert.deepEqual(result.calibration,{reps,warmup:reps,empty_brackets:3,settling:AOT,replay:true});
  // A replay cannot grow, so a replay that nets no work names its numbers.
  await assert.rejects(netCount(inProcess((n,warmup)=>({instructions:2200,value:value(n,warmup)})),AOT,reps,'event-state-nts'),
    (error:unknown)=>error instanceof CountFailure&&
      /^count driver: event-state-nts's replay netted no work: its count at 60167 repetitions \(warmup 60167\): work windows 2200, 2200 instructions, empty windows 2200, 2200, 2200 \(median 2200, spread 0\), nets 0, 0$/.test(error.message));
  // Any positive net is its count: an outlier in one empty window, past its
  // spread's resolution, moves neither the median nor the net.
  const spiked=inProcess((n,warmup,arm)=>({instructions:2200+n*1621+(arm.endsWith('/empty-2')?20*reps*1621:0),value:value(n,warmup)}));
  assert.equal((await netCount(spiked,AOT,reps,'event-state-nts')).instructions,reps*1621);
  // A replay is native, so a JIT column never replays.
  await assert.rejects(netCount(sample,JIT,reps,'event-state-node'),/count driver: a replay is an AOT count/);
});

test('a native packet replays exactly the process its calibrated count ran',async()=>{
  // nts-bench replays a native row from its recorded repetitions, and an AOT
  // count's warmup is its repetitions, so the packet's repetitions ask for
  // the very process the calibration counted: same size, same warmup, same
  // windows, same counts.
  const counter=(calls:unknown[])=>async(n:number,warmup:number,arm:string,empties:number,works:number,primes:number)=>{
    calls.push({n,warmup,arm,empties,works,primes});
    return inProcess((n,warmup)=>({instructions:2200+n*1621,value:value(n,warmup)}))(n,warmup,arm,empties,works,primes);
  };
  const calibratedCalls:unknown[]=[],replayCalls:unknown[]=[];
  const counted=await netCount(counter(calibratedCalls),AOT);
  const {reps,warmup}=calibrated(counted);
  assert.equal(warmup,reps,'an AOT count is warmed by its own repetitions');
  const replay=replayRepetitions(JSON.stringify({'event-state.nts':reps}),'/build/event-state.nts')!;
  const replayed=await netCount(counter(replayCalls),AOT,replay);
  assert.deepEqual(replayCalls,calibratedCalls.slice(-1));
  assert.deepEqual([replayed.instructions,replayed.drift,replayed.brackets[`count-${reps}-${reps}`]],
    [counted.instructions,counted.drift,counted.brackets[`count-${reps}-${reps}`]]);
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
    assert.throws(()=>replayRepetitions('{"event-state.ntsf64":1}',unlisted),/invalid replay executable event-state.ntsf64/);
    assert.throws(()=>replayRepetitions('{"event-state.nts":1.5}',unlisted),/event-state.nts repetitions must be a whole number/);
  }
  for(const reps of [0,-5,1.5,'1',50_000_001,{warmup:1,reps:1}])assert.throws(
    ()=>replayRepetitions(JSON.stringify({'event-state.nts':reps}),path),/event-state.nts repetitions must be a whole number/);
});

// node's empty brackets, measured for #992: 80k-235k user instructions from
// its own threads, moving by more than one cold event-state operation costs.
const noisy=(perOperation:number)=>{
  const floors=[106_047,98_518-8_000,235_257,219_103,102_054];let draw=0;
  return inProcess((n,warmup)=>({instructions:floors[draw++%floors.length]!+n*perOperation,value:value(n,warmup)}));
};

test('a probe whose one operation is under its empty window grows until it resolves',async()=>{
  const calls:number[]=[],sample=noisy(8_000);
  const result=await netCount(async(n,warmup,arm,empties,works,primes)=>{if(arm.startsWith('probe'))calls.push(n);return sample(n,warmup,arm,empties,works,primes);},JIT);
  // 1 and 16 operations sit inside the noise; 256 nets 2.0M against its 219k.
  assert.deepEqual(calls,[1,16,256]);
  assert.ok('probe_operations' in result.calibration);
  assert.equal(result.calibration.probe_operations,256);
  const estimate=result.calibration.per_operation_instructions;
  assert.ok(Math.abs(estimate-8_000)/8_000<0.15,'resolved estimate '+estimate);
  assert.ok(result.instructions>0);
});

const calibrated=(result:{calibration:CountCalibration})=>{
  assert.ok('probe_operations' in result.calibration,'a calibrated count');
  return result.calibration;
};
const perOperation=(result:{instructions:number;counted:{n:number}})=>result.instructions/result.counted.n;
const near=(actual:number,expected:number,share:number)=>assert.ok(Math.abs(actual-expected)/expected<share,`${actual} is not within ${share} of ${expected}`);
/**
 * A JIT-shaped column, a window at a time: an empty window is `base` plus its
 * threads' work, drawn in turn from `tiering` until the process has run
 * `settle` operations and from `settled` after; each operation before the
 * `settle`th costs `warm` and each after it `hot`; the very first operation
 * of a process costs `cold` when nothing warmed it. `work` adds a window's
 * own extra instructions, by name.
 */
function jit(shape:{base?:number;settle:number;tiering:number[];settled:number[];warm:number;hot:number;cold?:number;
  work?:(arm:string,n:number,done:number)=>number}){
  let draw=0;
  return inProcess((n,warmup,arm,done)=>{
    const threads=done>=shape.settle?shape.settled:shape.tiering;
    const warm=Math.max(0,Math.min(done+n,shape.settle)-done),first=done===0&&n>0?(shape.cold??shape.warm)-shape.warm:0;
    return {instructions:(shape.base??40_000)+threads[draw++%threads.length]!+warm*shape.warm+(n-warm)*shape.hot+first+(shape.work?.(arm,n,done)??0),
      value:value(n,warmup)};
  });
}

test('a count inside its empty windows\' noise grows instead of failing the row',async()=>{
  // node's strings column on main (#1703, CPU 16): one cold operation cost
  // 13.3M, a warm one 196k while it tiers and 122k once settled, and its
  // warmed empty brackets spread by up to 12M while tiering and 43k after.
  // The cold probe sized a count of 7 operations, whose 12M empty bracket
  // outweighed its 1.4M of work: "invalid empty-subtracted instructions".
  const result=await netCount(jit({settle:1000,tiering:[0,3_000_000,12_000_000],settled:[0,40_000,20_000],warm:200_000,hot:122_000,cold:13_300_000}),JIT);
  const {counts}=calibrated(result);
  assert.equal(counts[0]!.reps,7);assert.ok(counts[0]!.net<PROBE_RESOLUTION*counts[0]!.spread,'the failing count is inside its noise');
  assert.ok(result.counted.warmup>=1000,'accepted once the JIT settled');
  near(perOperation(result),122_000,0.001);
});

test('a JIT tier-up that lands inside one empty window is caught by their spread, and the count grows or refuses',async()=>{
  // A column at 200k an operation tiers up to 122k while the first count's
  // second empty window runs: the compiler thread's 8M land in that window,
  // and the work after it runs hot. Against the cold probe's empty window
  // nothing shows; against its own empty windows the count is inside its noise.
  const tieringAt=(first:string)=>{
    let tiered=false;
    return inProcess((n,warmup,arm)=>{
      const landed=!tiered&&arm===first;if(landed)tiered=true;
      return {instructions:40_000+(landed?8_000_000:0)+n*(tiered?122_000:200_000),value:value(n,warmup)};
    });
  };
  // Its probes size a count of 500 after the warmup floor's 5,500.
  const result=await netCount(tieringAt('count-500-5500/empty-2'),JIT);
  const {counts}=calibrated(result);
  assert.deepEqual(counts.map(count=>[count.reps,count.spread]),[[500,8_000_000],[8000,0],[8000,0],[8000,0]]);
  assert.deepEqual(counts.map(count=>count.warmup),[5500,8000,9017,20_000],'grown, warmed to the floor of its warm operations, and confirmed at the horizon');
  assert.ok(counts[0]!.net<PROBE_RESOLUTION*counts[0]!.spread,'caught by the spread');
  assert.equal(perOperation(result),122_000);
});

test('a JIT cell still tiering across its work windows is taken again larger until they agree',async()=>{
  // #1729: a column at 200k an operation tiers to 122k at its 6700th, past
  // its warmup floor. Its probes size a count of 500 after a warmup of 5,500
  // and its priming window, which resolves, but its first work window runs
  // warm and its second 300 operations hot: 0.77 of the first.
  // Taken again 16 times larger and warmed to the timed path's horizon,
  // both windows run hot and agree, and the count reads the settled 122k
  // without a confirmation.
  const arms:string[]=[];
  const sample=jit({settle:6700,tiering:[0],settled:[0],warm:200_000,hot:122_000});
  const result=await netCount(async(n,warmup,arm,empties,works,primes)=>{arms.push(arm);return sample(n,warmup,arm,empties,works,primes);},JIT);
  assert.deepEqual(arms,['probe-1','probe-16','count-500-5500','count-8000-20000']);
  assert.deepEqual(calibrated(result).counts,[{reps:500,warmup:5500,net:100_000_000,net_2:76_600_000,spread:0,reference:1},
    {reps:8000,warmup:20000,net:976_000_000,net_2:976_000_000,spread:0,reference:1}]);
  assert.equal(perOperation(result),122_000);assert.equal(result.drift,1);
  // Control: the same column counted as AOT is accepted at its first resolved count, still tiering.
  assert.equal(perOperation(await netCount(jit({settle:6700,tiering:[0],settled:[0],warm:200_000,hot:122_000}),AOT)),200_000);
});

test('a collection a JIT cell\'s warmup leaves due lands in its first work window, and a larger window amortizes it',async()=>{
  // Bun's cyclic-churn and growth-grown on the smoke run of #1703: work-1
  // carried a collection debt the empty windows, which allocate nothing,
  // left to it, and no longer warmup removed it. A fixed 30M lump in the
  // first work window of every count of a 200k column: 500 operations read
  // 0.77, and 8000 read 0.98 and settle, with the lump a 54th of the count.
  const sample=jit({settle:0,tiering:[0],settled:[0],warm:200_000,hot:200_000,work:arm=>arm.startsWith('count-')&&arm.endsWith('/work-1')?30_000_000:0});
  const result=await netCount(sample,JIT);
  assert.deepEqual(calibrated(result).counts.map(count=>[count.reps,count.warmup]),[[500,5500],[8000,20000]]);
  near(perOperation(result),200_000*(1+30_000_000/1_600_000_000),1e-6);
});

test('a transition out of the empty windows lands in a JIT count\'s priming window, and its work windows are one experiment',async()=>{
  // json-parse-typed's Bun JIT at 16 operations (#1703): its first work
  // window after the empty windows read 136.7M an operation and the next two
  // 95.7M and 94.9M, so work-1 against work-2 read 0.70 at every size the cap
  // allowed. Here the first window with operations after the empty windows
  // carries a 30M lump, whatever its name: the priming window takes it, and
  // the count settles in its first process at the hot cost.
  const lumped=new Set<string>();
  const transition=jit({settle:0,tiering:[0],settled:[0],warm:200_000,hot:200_000,work:(arm,n)=>{
    const owner=arm.split('/')[0]!;
    if(n===0||!owner.startsWith('count-')||lumped.has(owner))return 0;
    lumped.add(owner);return 30_000_000;
  }});
  const arms:string[]=[];
  const result=await netCount(async(n,warmup,arm,empties,works,primes)=>{arms.push(arm);return transition(n,warmup,arm,empties,works,primes);},JIT);
  assert.deepEqual(arms,['probe-1','probe-16','count-500-5500','count-500-20000']);
  assert.equal(result.drift,1);assert.equal(perOperation(result),200_000);
  assert.equal(result.brackets['count-500-5500']!.primes[0],40_000+500*200_000+30_000_000,'the priming window carried the transition');
  // Control: an AOT count judges no ratio and takes no priming window, so a
  // native count runs the process it always ran; the same transition stays
  // in its work-1.
  lumped.clear();
  const native=await netCount(transition,AOT);
  assert.deepEqual(native.brackets[`count-${calibrated(native).reps}-${calibrated(native).reps}`]!.primes,[]);
  near(native.drift,100/130,1e-6);
});

test('a JIT cell on a cold plateau past both work windows is confirmed at a longer warmup, and read after it',async()=>{
  // number-format-significant's nts JVM in the cost run of #1703: 3.85M
  // instructions an operation in both work windows at a warmup of 304, and
  // 286k after 3,909. Here a column costs 3.85M an operation until its
  // 3,900th and 296k after it, quiet throughout: its first count, warmed to
  // the floor at 286 operations, agrees with itself at the cold value. Its
  // confirmation at 16 times that warmup reads the settled value, a drop
  // past a tenth; judged as a count of its own it is sized again from its
  // warm operation and confirmed in turn, at the horizon, where sixteen
  // times its warmup would pass it.
  const arms:string[]=[];
  const sample=jit({settle:3900,tiering:[0],settled:[0],warm:3_850_000,hot:296_000});
  const result=await netCount(async(n,warmup,arm,empties,works,primes)=>{arms.push(arm);return sample(n,warmup,arm,empties,works,primes);},JIT);
  assert.deepEqual(arms,['probe-1','count-26-286','count-26-4576','count-372-4576','count-372-20000']);
  assert.deepEqual(calibrated(result).counts,[{reps:26,warmup:286,net:100_100_000,net_2:100_100_000,spread:0,reference:1},
    {reps:26,warmup:4576,net:7_696_000,net_2:7_696_000,spread:0,confirming:true,reference:1},
    {reps:372,warmup:4576,net:110_112_000,net_2:110_112_000,spread:0,reference:1},
    {reps:372,warmup:20_000,net:110_112_000,net_2:110_112_000,spread:0,confirming:true,reference:1}]);
  assert.equal(perOperation(result),296_000);
  assert.ok(result.counted.warmup>3900,'read after the plateau');
});

// The cold-plateau column above (number-format-significant's nts JVM in
// #1703's cost run): 3.85M instructions an operation until its 3,900th,
// 296k after it.
const plateau=()=>jit({settle:3900,tiering:[0],settled:[0],warm:3_850_000,hot:296_000});
const tracked=(sample:ReturnType<typeof jit>,arms:string[])=>
  async(n:number,warmup:number,arm:string,empties:number,works:number,primes:number)=>{arms.push(arm);return sample(n,warmup,arm,empties,works,primes);};

test('a JIT cell with its recorded settle point counts once there, with no probe and no confirmation',async()=>{
  // Without a record the cold plateau costs five processes and writes the
  // point its confirmation settled at; with that point it costs one.
  const unrecorded=await netCount(tracked(plateau(),[]),JIT);
  const point=settlePointOf(unrecorded)!;
  assert.deepEqual(point,{warmup:4576,reps:372,per_operation_instructions:296_000,reach_limited:false});
  const arms:string[]=[];
  const result=await netCount(tracked(plateau(),arms),JIT,undefined,'number-format-significant-nts--jvm-',{...point,source:'table'});
  assert.deepEqual(arms,['recorded-372-4576']);
  assert.equal(perOperation(result),296_000);
  assert.deepEqual(calibrated(result).counts,[{reps:372,warmup:4576,net:110_112_000,net_2:110_112_000,spread:0,reference:1,recorded:true}]);
  assert.deepEqual(calibrated(result).recorded,{outcome:'hit',source:'table',point});
  assert.equal(settlePointOf(result),undefined,'a hit writes nothing');
});

test('a recorded point too small for the engine falls back to the full protocol: a cold plateau reads past its operation',async()=>{
  // The record is stale but its identity collides: it says 296k after 286
  // operations, where this engine still reads 3.85M. Both windows agree at
  // the cold value, so only the operation's ceiling over the record shows it.
  const arms:string[]=[],stale:Recorded={warmup:286,reps:26,per_operation_instructions:296_000,reach_limited:false,source:'store'};
  const result=await netCount(tracked(plateau(),arms),JIT,undefined,'number-format-significant-nts--jvm-',stale);
  assert.deepEqual(arms,['recorded-26-286','probe-1','count-26-286','count-26-4576','count-372-4576','count-372-20000']);
  // The count at the recorded point and the fallback's first count at the
  // same size are two processes, each with its own windows and receipt.
  assert.deepEqual(Object.keys(result.brackets),arms);
  assert.equal(perOperation(result),296_000);
  const {recorded,counts}=calibrated(result);
  assert.equal(recorded!.outcome,'mismatch');assert.match(recorded!.why!,/operation reads 3850000 instructions, past a tenth over the recorded 296000/);
  assert.deepEqual(counts[0],{reps:26,warmup:286,net:100_100_000,net_2:100_100_000,spread:0,reference:1,recorded:true});
  assert.deepEqual(settlePointOf(result),{warmup:4576,reps:372,per_operation_instructions:296_000,reach_limited:false},'the full protocol\'s point replaces it');
});

test('a recorded point too small for the engine falls back to the full protocol: windows still moving there do not settle',async()=>{
  // At the recorded point this engine still moves between its windows (its
  // second reads half again its first), at the recorded operation: only the
  // settle judgment shows it.
  const arms:string[]=[],stale:Recorded={warmup:286,reps:26,per_operation_instructions:296_000,reach_limited:false,source:'table'};
  const moving=jit({settle:0,tiering:[0],settled:[0],warm:296_000,hot:296_000,work:(arm,n)=>arm==='recorded-26-286/work-2'?0.5*n*296_000:0});
  const result=await netCount(tracked(moving,arms),JIT,undefined,'row',stale);
  assert.equal(arms[0],'recorded-26-286');assert.equal(arms[1],'probe-1','the full protocol runs after it');
  const {recorded}=calibrated(result);
  assert.equal(recorded!.outcome,'mismatch');assert.match(recorded!.why!,/work windows drift 1.5 against the 1 it is held to/);
  assert.equal(perOperation(result),296_000);
  assert.ok(settlePointOf(result),'and records the point it settled at');
});

test('a recorded point is judged against the row\'s AOT reference, as any count is',async()=>{
  // A stateful row whose work-2 reads 0.8 of work-1 settles when its AOT
  // reference drifts the same, and falls back when the reference says 1.
  const row=jit({settle:0,tiering:[0],settled:[0],warm:200_000,hot:200_000,work:(arm,n)=>arm.endsWith('/work-2')?-0.2*n*200_000:0});
  const point:Recorded={warmup:5500,reps:550,per_operation_instructions:200_000,reach_limited:false,source:'store'};
  const held=await netCount(row,heldTo(0.8),undefined,'row',point);
  assert.equal(calibrated(held).recorded!.outcome,'hit');assert.equal(calibrated(held).counts.length,1);
  const unheld=await netCount(row,JIT,undefined,'row',point);
  assert.equal(calibrated(unheld).recorded!.outcome,'mismatch');
});

test('a recorded point keeps its reach-limited mark exactly when its count had one, and an unresolved one falls back',async()=>{
  const dear=jit({settle:0,tiering:[0],settled:[0],warm:30e6,hot:30e6});
  const result=await netCount(dear,JIT,undefined,'row',{warmup:13_333,reps:4,per_operation_instructions:30e6,reach_limited:true,source:'table'});
  assert.equal(calibrated(result).recorded!.outcome,'hit');
  assert.deepEqual(calibrated(result).reach_limited,{warmup:13_333,reach:13_333,per_operation_instructions:30e6,cap_instructions:SETTLE_CAP_INSTRUCTIONS});
  // Control: a point confirmed at 800, short of its reach, whose reach is
  // still short of the horizon: not at its reach, so not marked.
  const short=await netCount(dear,JIT,undefined,'row',{warmup:800,reps:4,per_operation_instructions:30e6,reach_limited:false,source:'table'});
  assert.equal(calibrated(short).recorded!.outcome,'hit');assert.ok(reachOf(30e6)<HORIZON_OPS);
  assert.equal(calibrated(short).reach_limited,undefined);
  // A point accepted at its reach, where this engine now reads a fifteenth
  // cheaper: its reach is past the recorded warmup, so the count is not at
  // it, and is not marked (awfy-deltablue's Bun JIT, accepted at 12,565
  // against a reach of 13,378 in #1740's run 2).
  const cheaper=await netCount(jit({settle:0,tiering:[0],settled:[0],warm:28e6,hot:28e6}),JIT,undefined,'row',
    {warmup:13_333,reps:4,per_operation_instructions:30e6,reach_limited:true,source:'table'});
  assert.equal(calibrated(cheaper).recorded!.outcome,'hit');assert.ok(reachOf(28e6)>13_333);
  assert.equal(calibrated(cheaper).reach_limited,undefined);
  // One repetition of 1,000 instructions against empty windows that spread by 2,000 resolves nothing.
  const quiet=jit({settle:0,tiering:[0,2_000],settled:[0,2_000],warm:1_000,hot:1_000});
  const unresolved=await netCount(quiet,JIT,undefined,'row',{warmup:2_000_000,reps:1,per_operation_instructions:1_000,reach_limited:false,source:'table'});
  assert.equal(calibrated(unresolved).recorded!.outcome,'mismatch');assert.match(calibrated(unresolved).recorded!.why!,/under the 20000 its resolution needs/);
});

test('only a settled JIT count that had no usable record writes its point',async()=>{
  const aot=await netCount(jit({settle:0,tiering:[0],settled:[0],warm:1e6,hot:1e6}),AOT);
  assert.equal(settlePointOf(aot),undefined,'an AOT count has no settle point');
  const never=await netCount(jit({settle:0,tiering:[0],settled:[0],warm:30e6,hot:30e6,work:(arm,n)=>arm.endsWith('/work-2')?0.3*n*30e6:0}),JIT);
  assert.ok(calibrated(never).unsettled,'the fixture never settles');
  assert.equal(settlePointOf(never),undefined,'an unsettled count is never a settle point');
});

test('control: a JIT cell settled from the start costs one confirming process',async()=>{
  // The same column with no plateau: its first count is confirmed at once,
  // at the horizon (16 times its warmup of 3,717 would pass it).
  const arms:string[]=[];
  const sample=jit({settle:0,tiering:[0],settled:[0],warm:296_000,hot:296_000});
  const result=await netCount(async(n,warmup,arm,empties,works,primes)=>{arms.push(arm);return sample(n,warmup,arm,empties,works,primes);},JIT);
  assert.deepEqual(arms,['probe-1','probe-16','count-338-3717','count-338-20000']);
  assert.equal(perOperation(result),296_000);
  assert.deepEqual([calibrated(result).reps,calibrated(result).warmup],[338,3717]);
});

test('a confirmation that rises, or moves within a tenth, accepts the count it confirms',async()=>{
  // A rise is a stateful row's legitimate work (event-state), and a tenth is
  // the tolerance: either keeps the lower warmup's count.
  for(const [later,accepted] of [[400_000,true],[270_000,true],[260_000,false]] as const){
    const arms:string[]=[];
    const sample=jit({settle:0,tiering:[0],settled:[0],warm:296_000,hot:296_000,work:(_arm,n,done)=>done>=10_000?n*(later-296_000):0});
    const result=await netCount(async(n,warmup,arm,empties,works,primes)=>{arms.push(arm);return sample(n,warmup,arm,empties,works,primes);},JIT);
    assert.equal(arms[3],'count-338-20000',String(later));
    if(accepted)assert.deepEqual([arms.length,perOperation(result)],[4,296_000],String(later));
    else assert.equal(perOperation(result),later,'a drop past a tenth is read after the longer warmup');
  }
});

test('a confirmation is clamped to the timed path\'s horizon, which never fails it',async()=>{
  // json-stringify-fused's Bun JIT in the cost run of #1703: 22.5M an
  // operation at a warmup of 65, then 19.0M at 1,466, whose sixteenfold
  // confirmation, 23,456 operations, would pass the horizon and the cap.
  assert.deepEqual(confirmationWarmup(1466,18_963_893),{confirming:HORIZON_OPS,least:1466*CONFIRMATION_FLOOR});
  // A horizon closer than half the factor is still the state the timed path measures.
  assert.deepEqual(confirmationWarmup(5000,50_000),{confirming:HORIZON_OPS,least:HORIZON_OPS});
  // A column at 30M an operation until its 100th, 20M until its 2,000th and
  // 15M after: its floor count at 37 is confirmed at 592 and drops, and that
  // one, sized again, at 9,472 and drops again. Its count there is confirmed
  // at the horizon, not at 151,552 operations, 2.3e12 instructions.
  const arms:string[]=[];
  const stepped=jit({settle:100,tiering:[0],settled:[0],warm:30_000_000,hot:15_000_000,
    work:(_arm,n,done)=>Math.max(0,Math.min(done+n,2000)-Math.max(done,100))*5_000_000});
  const result=await netCount(async(n,warmup,arm,empties,works,primes)=>{arms.push(arm);return stepped(n,warmup,arm,empties,works,primes);},JIT);
  assert.deepEqual(arms.filter(arm=>arm.startsWith('count-')).slice(-2),['count-8-9472','count-8-20000']);
  assert.equal(perOperation(result),15_000_000);
  assert.equal(calibrated(result).warmup,9472);
});

test('a regrown count that can reach the horizon within the cap is planned there, and needs no confirmation',async()=>{
  // clbg-k-nucleotide's Java in the cost run at 9d2289f3, its windows as perf
  // wrote them (~/.cache/nts-scratch/1703/cost-final9/out/count/
  // clbg-k-nucleotide-Java/<arm>/perf.csv; count-16-7936's SHA-256 3a260913…):
  // empty-1..3, then work-0..2 (a probe: empty-1, work-1). Its count at 7,936
  // operations read 16.0M an operation in work-1 and 18.7M in work-2, a ratio
  // of 1.1681 against its AOT reference's 0.9998, so it is grown. Planned to
  // keep a sixteenfold confirmation inside the cap, its warmup could be at
  // most 1,563, under the 7,936 it had, and it failed; at the horizon its
  // warmup is 20,000 operations, 3.2e11 instructions, inside the cap.
  const saved:Record<string,{empties:number[];works:number[];primes:number[]}>={
    'probe-1':{empties:[3_498_150],primes:[],works:[132_986_086]},
    'count-1-9':{empties:[11_669_987,63_068,93_047],primes:[40_226_321],works:[43_693_832,44_829_544]},
    'count-16-16':{empties:[6_506_210,70_633,104_030],primes:[680_328_763],works:[581_203_381,508_418_454]},
    'count-16-31':{empties:[15_550_717,262_079,573_468],primes:[592_642_873],works:[526_222_188,477_536_013]},
    'count-16-496':{empties:[275_074,172_879,430_808],primes:[365_858_593],works:[446_948_170,412_977_013]},
    'count-16-7936':{empties:[105_461,29_309,32_078],primes:[255_853_433],works:[255_837_787,298_831_366]},
    // Not run: the count the horizon plan takes, settled at count-16-7936's work-1 operation.
    'count-256-20000':{empties:[30_000,30_000,30_000],primes:[30_000+256*15_987_857],works:[30_000+256*15_987_857,30_000+256*15_987_857]},
  };
  // The row's AOT executable over the same operations, as its saved ratio files read.
  const ratios:Record<string,number>={'31-16':1.0002020539166103,'496-16':1.0000128005346842,'7936-16':0.9997790427584371,'20000-256':0.9997790427584371};
  const reference:Judging={kind:'jit',reference:async(warmup,reps)=>{
    const ratio=ratios[`${warmup}-${reps}`];assert.ok(ratio!==undefined,`no AOT ratio over ${warmup}-${reps}`);return ratio;}};
  const arms:string[]=[];
  const result=await netCount(async(n,warmup,arm)=>{
    arms.push(arm);const windows=saved[arm];assert.ok(windows,'unrecorded process '+arm);
    return {value:value(n,warmup),...windows};
  },reference,undefined,'clbg-k-nucleotide-java');
  assert.deepEqual(arms,['probe-1','count-1-9','count-16-16','count-16-31','count-16-496','count-16-7936','count-256-20000']);
  assert.deepEqual([calibrated(result).reps,calibrated(result).warmup],[256,HORIZON_OPS]);
  near(perOperation(result),15_987_857,1e-6);
  assert.ok(!calibrated(result).counts.at(-1)!.confirming,'accepted at the horizon with no confirmation');
  assert.equal(calibrated(result).reach_limited,undefined,'a count at the horizon is not reach-limited');
  // Control: a column at 25M an operation, still tiering in its first
  // count's second window, cannot reach the horizon within the cap (5e11
  // instructions): it is taken again at its reach, the 16,000 operations the
  // cap allows, settles there, and is accepted with no confirmation, marked.
  const far:string[]=[],tiering=jit({settle:0,tiering:[0],settled:[0],warm:25e6,hot:25e6,
    work:(arm,n,done)=>arm.endsWith('/work-2')&&done<500?0.3*n*25e6:0});
  assert.ok(HORIZON_OPS*25e6>SETTLE_CAP_INSTRUCTIONS);assert.equal(reachOf(25e6),16_000);
  const reached=await netCount(async(n,warmup,arm,empties,works,primes)=>{far.push(arm);return tiering(n,warmup,arm,empties,works,primes);},JIT);
  assert.deepEqual(far,['probe-1','count-4-44','count-64-16000']);
  assert.equal(perOperation(reached),25e6);
  assert.deepEqual(calibrated(reached).reach_limited,{warmup:16_000,reach:16_000,per_operation_instructions:25e6,cap_instructions:SETTLE_CAP_INSTRUCTIONS});
});

test('a confirmation whose own windows disagree does not accept its candidate, whichever way its operation moved',async()=>{
  // awfy-deltablue's Bun JIT in the cost run at 6700cfa4, its windows as perf
  // wrote them (~/.cache/nts-scratch/1703/cost-final14/out/count/
  // awfy-deltablue-bun-jit/<arm>/perf.csv; its net-count.json's SHA-256
  // begins 3dfda95fde53ef72). Its count at 21 operations read 52.8M an
  // operation and settled (1.0494 against its AOT reference's 1.0000); its
  // confirmation at 336 read 72.5M and 52.0M in its two work windows, 0.7164
  // apart, where the row's C++ executable over the same operations reads
  // 0.99988 (pilot6's ratio-336-3.json, nets 43,655,753 and 43,650,480):
  // still tiering. At 6700cfa4 that rise accepted 52.8M; the pilot at the
  // same commit counted the cell at 31.5M. Judged as a count of its own, it
  // is grown to its reach at 72.5M, 5,514 operations, which the capture
  // never ran.
  const saved:Record<string,{empties:number[];works:number[];primes:number[]}>={
    'probe-1':{empties:[4_771_139],primes:[],works:[132_852_258]},
    'count-1-9':{empties:[60_771,24_150,21_617],primes:[62_437_531],works:[54_084_569,92_264_760]},
    'count-3-21':{empties:[1_036_785,1_061_872,22_803],primes:[192_509_958],works:[159_322_786,167_148_754]},
    'count-3-336':{empties:[212_244,24_150,21_617],primes:[211_888_977],works:[217_623_531,155_901_334]},
  };
  const ratios:Record<string,number>={'21-3':1.0000084919889414,'336-3':0.999879214086629};
  // The counterpart that settles there: the C++ executable's own two windows.
  near(43_650_480/43_655_753,ratios['336-3']!,1e-12);
  const reference:Judging={kind:'jit',reference:async(warmup,reps)=>{
    const ratio=ratios[`${warmup}-${reps}`];assert.ok(ratio!==undefined,`no AOT ratio over ${warmup}-${reps}`);return ratio;}};
  const arms:string[]=[];
  await assert.rejects(netCount(async(n,warmup,arm)=>{
    arms.push(arm);const windows=saved[arm];if(!windows)throw Error('unrecorded process '+arm);
    return {value:value(n,warmup),...windows};
  },reference,undefined,'awfy-deltablue-bun-jit'),/^Error: unrecorded process count-48-5514$/);
  assert.deepEqual(arms,['probe-1','count-1-9','count-3-21','count-3-336','count-48-5514']);
  assert.equal(reachOf(217_599_381/3),5514);
});

test('a count planned at its reach whose operation reads dearer there is accepted past its own reach, marked with both',async()=>{
  // awfy-deltablue's Bun JIT in the cost run at 17dd53e2 was planned at the
  // 14,070 operations its count at 13,820 allowed (28.4M an operation), and
  // read 31.0M there, whose reach is 12,888. Here: a column at 25M an
  // operation, still tiering in its first count's second window, is taken
  // again at its reach of 16,000; past its first 1,000 operations each costs
  // 26M, so that count's own reach is 15,384, and it is accepted at 16,000.
  const arms:string[]=[],dearer=jit({settle:1000,tiering:[0],settled:[0],warm:25e6,hot:26e6,
    work:(arm,n,done)=>arm.endsWith('/work-2')&&done<500?0.3*n*25e6:0});
  const result=await netCount(async(n,warmup,arm,empties,works,primes)=>{arms.push(arm);return dearer(n,warmup,arm,empties,works,primes);},JIT);
  assert.deepEqual(arms,['probe-1','count-4-44','count-64-16000']);
  assert.equal(perOperation(result),26e6);assert.equal(reachOf(26e6),15_384);
  const calibration=calibrated(result);
  assert.ok(!calibration.counts.at(-1)!.confirming,'accepted at its reach with no confirmation');
  assert.deepEqual(calibration.reach_limited,{warmup:16_000,reach:15_384,per_operation_instructions:26e6,cap_instructions:SETTLE_CAP_INSTRUCTIONS});
  assert.equal(calibration.reach_limited!.warmup,calibration.warmup,'the mark names the warmup the count took');
  assert.equal(settlePointOf(result)!.reach_limited,true,'and its settle point records it, for a count at the point to mark again');
});

test('a count that neither settles nor can reach the horizon within the cap is taken again at its reach, and accepted there marked',async()=>{
  // awfy-deltablue's Bun JIT in the cost run at 9a1e2367, its windows as perf
  // wrote them (~/.cache/nts-scratch/1703/cost-final10/out/count/
  // awfy-deltablue-bun-jit/<arm>/perf.csv). Its count at 224 operations read
  // 35.5M an operation and settled; its confirmation at 3,584 read 31.1M, a
  // drop, and as a count of its own did not settle (1.1329 against its AOT
  // reference's 0.9998). Its horizon, 6.2e11 instructions, is past the cap,
  // and a confirmable regrowth could warm at most 805, under the 3,584 it had,
  // so it failed. Under its reach its count at 14 operations, unsettled at
  // 85.4M, is taken again at the 4,681 the cap allows there, for which the
  // saved count at 3,584, the nearest warmup observed, stands in; unsettled at
  // 31.1M, it is taken again at its reach there, 12,878 operations.
  const saved:Record<string,{empties:number[];works:number[];primes:number[]}>={
    'probe-1':{empties:[160_370],primes:[],works:[123_858_547]},
    'count-1-9':{empties:[182_057,59_361,58_395],primes:[80_768_265],works:[80_284_742,68_248_316]},
    'count-2-14':{empties:[107_833,94_755,64_860],primes:[155_538_337],works:[170_965_164,129_297_040]},
    'count-32-224':{empties:[89_526,24_150,21_617],primes:[1_479_846_192],works:[1_136_754_480,1_141_961_177]},
    'count-32-3584':{empties:[200_631,24_015,21_568],primes:[1_647_038_668],works:[993_906_363,1_125_990_772]},
    'count-32-4681':{empties:[200_631,24_015,21_568],primes:[1_647_038_668],works:[993_906_363,1_125_990_772]},
    // Not run: the count its reach plans, settled at count-32-3584's work-1 operation.
    'count-512-12878':{empties:[24_000,24_000,24_000],primes:[24_000+512*31_058_823],works:[24_000+512*31_058_823,24_000+512*31_058_823]},
  };
  // The row's AOT executable over the same operations, as its saved ratio files read.
  const ratios:Record<string,number>={'14-2':0.9999241515323966,'224-32':0.9998946916790931,'3584-32':0.9998178569657693,'4681-32':0.9998178569657693,'12878-512':0.9998178569657693};
  const reference:Judging={kind:'jit',reference:async(warmup,reps)=>{
    const ratio=ratios[`${warmup}-${reps}`];assert.ok(ratio!==undefined,`no AOT ratio over ${warmup}-${reps}`);return ratio;}};
  const arms:string[]=[];
  const result=await netCount(async(n,warmup,arm)=>{
    arms.push(arm);const windows=saved[arm];assert.ok(windows,'unrecorded process '+arm);
    return {value:value(n,warmup),...windows};
  },reference,undefined,'awfy-deltablue-bun-jit');
  assert.deepEqual(arms,['probe-1','count-1-9','count-2-14','count-32-4681','count-512-12878']);
  assert.equal(reachOf((170_965_164-94_755)/2),4681);
  assert.equal(reachOf((993_906_363-24_015)/32),12_878);
  assert.deepEqual([calibrated(result).reps,calibrated(result).warmup],[512,12_878]);
  assert.equal(perOperation(result),31_058_823);
  assert.ok(!calibrated(result).counts.at(-1)!.confirming,'accepted at its reach with no confirmation');
  assert.deepEqual(calibrated(result).reach_limited,{warmup:12_878,reach:12_878,per_operation_instructions:31_058_823,cap_instructions:SETTLE_CAP_INSTRUCTIONS});
});

test('a count that never settles is accepted at its reach marked unsettled, never as settled',async()=>{
  // A column at 30M an operation whose second window always reads 1.3 times
  // its first, with no AOT column to say the row drifts: taken again at its
  // reach of 13,333 operations, then larger there, until its next count's
  // 16,384 repetitions would warm past that reach. It can warm no further,
  // so it is accepted there, marked unsettled with both windows and the
  // ratio it was held to, and reach-limited.
  const drifting=jit({settle:0,tiering:[0],settled:[0],warm:30e6,hot:30e6,work:(arm,n)=>arm.endsWith('/work-2')?0.3*n*30e6:0});
  const arms:string[]=[];
  const result=await netCount(async(n,warmup,arm,empties,works,primes)=>{arms.push(arm);return drifting(n,warmup,arm,empties,works,primes);},JIT,undefined,'drifting-node');
  assert.deepEqual(arms,['probe-1','count-4-37','count-64-13333','count-1024-13333']);
  const calibration=calibrated(result);
  assert.deepEqual([calibration.reps,calibration.warmup],[1024,13_333]);assert.equal(perOperation(result),30e6);
  assert.deepEqual(calibration.unsettled,{warmup:13_333,reach:13_333,work_1_per_op:30e6,work_2_per_op:39e6,ratio:1.3,reference:1});
  assert.deepEqual(calibration.reach_limited,{warmup:13_333,reach:13_333,per_operation_instructions:30e6,cap_instructions:SETTLE_CAP_INSTRUCTIONS});
  assert.ok(!('settled' in calibration)&&!calibration.counts.at(-1)!.confirming,'no settled flag, no confirmation');
  // Control: the same column without the drift settles and carries no unsettled mark.
  const steady=await netCount(jit({settle:0,tiering:[0],settled:[0],warm:30e6,hot:30e6}),JIT);
  assert.equal(calibrated(steady).unsettled,undefined);
});

test('a confirmation is clamped to the cap, and a candidate the cap leaves under half its factor is taken again at its reach, marked',async()=>{
  // jetstream-esprima-next-wtb's node in the cost run of #1703: grown to a
  // warmup of 41 planned at 610M an operation, it read 750M there, whose
  // sixteenfold confirmation would take 4.9e11 instructions; the cap
  // confirms it at 533 operations, 13 times its warmup.
  assert.deepEqual(confirmationWarmup(41,750_127_418),{confirming:533,least:41*CONFIRMATION_FLOOR});
  // One operation of 24G instructions confirms at a warmup of 16, 3.84e11;
  // one of 26G at 15, the most the cap allows, still past half the factor.
  const flat=(cost:number)=>jit({settle:0,tiering:[0],settled:[0],warm:cost,hot:cost});
  for(const [cost,confirming] of [[24e9,16],[26e9,15]] as const){
    const arms:string[]=[],sample=flat(cost);
    const result=await netCount(async(n,warmup,arm,empties,works,primes)=>{arms.push(arm);return sample(n,warmup,arm,empties,works,primes);},JIT);
    assert.deepEqual(arms,['probe-1','count-1-1',`count-1-${confirming}`],String(cost));assert.equal(perOperation(result),cost);
    assert.ok(confirming*cost<=SETTLE_CAP_INSTRUCTIONS);
  }
  // A column at 24G an operation for its first 5 and 20G after: its count at
  // a warmup of 1 is confirmed at 16 and drops, and that count, a candidate,
  // could be confirmed within the cap only at 20 operations, under the 128
  // half the factor needs. Not confirmed that close, it is taken again at its
  // reach, those 20 operations, settles there, and is accepted, marked.
  const arms:string[]=[],dropping=jit({settle:5,tiering:[0],settled:[0],warm:24e9,hot:20e9});
  const reached=await netCount(async(n,warmup,arm,empties,works,primes)=>{arms.push(arm);return dropping(n,warmup,arm,empties,works,primes);},JIT,undefined,'dropping-node');
  assert.deepEqual(arms,['probe-1','count-1-1','count-1-16','count-1-20']);
  assert.equal(perOperation(reached),20e9);
  assert.deepEqual(calibrated(reached).reach_limited,{warmup:20,reach:20,per_operation_instructions:20e9,cap_instructions:SETTLE_CAP_INSTRUCTIONS});
  // Control: the same column without the drop has a candidate at a warmup of
  // 1, under the cap at 16 times it, and is accepted.
  assert.equal(perOperation(await netCount(flat(24e9),JIT)),24e9);
});

test('a JIT cell whose cold probe sizes a tiny count is warmed past the floor before it is read',async()=>{
  // objects-node in the cost run before the floor: its probe read a cold
  // first operation, sized a count of 10 repetitions, and warmed it by 10
  // operations, 1.2M instructions. Here the column tiers until its 5000th
  // operation (125k each, 6.25e8 instructions), then runs at 116k: its
  // windows agree either side of that, so only the warmup decides which it
  // reads. The floor warms the count from its own warm operation past the
  // tier-up.
  const arms:string[]=[];
  const sample=jit({settle:5000,tiering:[0],settled:[0],warm:125_000,hot:116_000,cold:12_000_000});
  const result=await netCount(async(n,warmup,arm,empties,works,primes)=>{arms.push(arm);return sample(n,warmup,arm,empties,works,primes);},JIT);
  assert.deepEqual(arms,['probe-1','count-9-92','count-881-8800','count-881-20000']);
  const {warmup}=calibrated(result);
  assert.ok(warmup*perOperation(result)>=WARMUP_FLOOR_INSTRUCTIONS,'warmed past the floor');
  assert.ok(warmup>5000,'past the tier-up');
  assert.equal(perOperation(result),116_000);
});

test('a JIT cell that deoptimizes after its kth operation is read after the deoptimization',async()=>{
  // logical-assignment-node's shape: 1.38M an operation, then 3.0M from its
  // 500th on. The probe sizes 73 repetitions; warmed by 73 operations, all
  // three work windows would end before the 500th and agree at 1.38M. The
  // floor puts the warmup at 798 operations, past the deoptimization.
  const k=500,before=1_380_000,after=3_000_000;
  const arms:string[]=[];
  const sample=jit({settle:0,tiering:[0],settled:[0],warm:before,hot:before,work:(_arm,n,done)=>Math.max(0,done+n-Math.max(done,k))*(after-before)});
  const result=await netCount(async(n,warmup,arm,empties,works,primes)=>{arms.push(arm);return sample(n,warmup,arm,empties,works,primes);},JIT);
  assert.deepEqual(arms,['probe-1','count-73-798','count-73-12768']);
  const {warmup}=calibrated(result);
  assert.ok(warmup*before>=WARMUP_FLOOR_INSTRUCTIONS,'warmed past the floor at its cold operation');
  assert.ok(warmup>=k,'past the deoptimization');
  assert.equal(perOperation(result),after);
});

/**
 * A stateful row: each operation of its second work window costs 30% more
 * than one of its first, in every column, as a growing table's would.
 * `settle` gives a JIT column's tier-up (warm 150k, then hot 100k).
 */
const stateful=(settle:number)=>jit({settle,tiering:[0],settled:[0],warm:150_000,hot:100_000,
  work:(arm,n)=>arm.endsWith('/work-2')?Math.round(0.3*n*100_000):0});

test('a stateful row\'s JIT cell settles against its AOT drift, and is grown only while it still tiers',async()=>{
  // The AOT column's two windows are the row's own drift: 1.3.
  const native=await netCount(stateful(0),AOT);
  assert.equal(native.drift,1.3);
  const reference=heldTo(native.drift);
  // A settled JIT cell drifts as the AOT column does: accepted in its first count process.
  const arms:string[]=[],sample=stateful(0);
  const settled=await netCount(async(n,warmup,arm,empties,works,primes)=>{arms.push(arm);return sample(n,warmup,arm,empties,works,primes);},reference);
  assert.deepEqual(arms,['probe-1','probe-16','count-1000-11000','count-1000-20000']);
  assert.equal(perOperation(settled),100_000);
  // Control: the same row with its tier-up still running through the second
  // work window, past its warmup floor (its probes, all warm, size a count
  // of 667 after 7,334, whose work-2 runs 531 operations warm), drifts 1.13,
  // so it is taken again 16 times larger, at the horizon, and settles.
  const tiering=await netCount(stateful(9200),reference);
  assert.deepEqual(calibrated(tiering).counts.map(count=>[count.reps,count.warmup]),[[667,7334],[10672,20_000]]);
  near(calibrated(tiering).counts[0]!.net_2/calibrated(tiering).counts[0]!.net,1.1320,1e-3);
  assert.equal(perOperation(tiering),100_000);assert.equal(tiering.drift,1.3);
  // With no AOT column to say the row drifts, plain agreement never settles
  // it: grown past the horizon by its repetitions until its next count would
  // pass the cap, it is accepted there marked unsettled, with both
  // per-operation counts and the ratio it was held to.
  for(const [judging,reference] of [[JIT,1],[heldTo(1.6),1.6]] as const){
    const unsettled=calibrated(await netCount(stateful(0),judging,undefined,'map-growing-node'));
    assert.deepEqual([unsettled.reps,unsettled.warmup],[256_000,256_000]);
    assert.deepEqual(unsettled.unsettled,{warmup:256_000,reach:HORIZON_OPS,work_1_per_op:100_000,work_2_per_op:130_000,ratio:1.3,reference});
    assert.equal(unsettled.reach_limited,undefined,'at the horizon it is not cap-limited');
  }
});

test('a stateful row\'s JIT cell is held to its AOT executable over the same operations, not over the AOT count\'s own',async()=>{
  // Each operation past the 2500th costs twice what one before it does, in
  // every column, as a table that doubled would, so how far work-2 drifts
  // from work-1 depends on which operations the windows cover: 1.5 at the
  // AOT count's own 1000 after 1000, whose work-2 crosses the step, and 1 at
  // a JIT count's warmup floor of 11,000, past it.
  const a=100_000,step=2500;
  const cost=(first:number,last:number)=>a*(last-first+1)+a*Math.max(0,last-Math.max(first-1,step));
  const doubling=jit({settle:0,tiering:[0],settled:[0],warm:a,hot:a,work:(_arm,n,done)=>n?cost(done+1,done+n)-n*a:0});
  const native=await netCount(doubling,AOT);
  assert.deepEqual([calibrated(native).reps,calibrated(native).warmup],[1000,1000]);assert.equal(native.drift,1.5);
  // The reference is asked for the JIT count's own warmup and repetitions, and
  // its confirmation's, whose own windows are judged before it confirms,
  // and counts them primed as the JIT count is: work-1 covers operations
  // warmup+reps+1 to warmup+2*reps.
  const asked:[number,number][]=[];
  const ratioAt=(warmup:number,reps:number)=>cost(warmup+2*reps+1,warmup+3*reps)/cost(warmup+reps+1,warmup+2*reps);
  const same:Judging={kind:'jit',reference:async(warmup,reps)=>{asked.push([warmup,reps]);return ratioAt(warmup,reps);}};
  const settled=await netCount(doubling,same);
  assert.deepEqual(calibrated(settled).counts.map(count=>[count.reps,count.warmup,count.reference]),[[1000,11000,1],[1000,20000,1]]);
  assert.deepEqual(asked,[[11000,1000],[20000,1000]]);assert.equal(settled.drift,1);assert.equal(perOperation(settled),2*a);
  // Control: held to the AOT count's own ratio, the same settled column is
  // misjudged by half and grown until it can warm no further, where it is
  // accepted marked unsettled, never as settled.
  const misjudged=calibrated(await netCount(doubling,heldTo(native.drift),undefined,'doubling-node'));
  assert.deepEqual([misjudged.reps,misjudged.warmup,misjudged.unsettled?.ratio,misjudged.unsettled?.reference],[256_000,256_000,1,1.5]);
});

test('a second work window inside the noise is no agreement: the count grows its repetitions',async()=>{
  // The first work window resolves; the second, whose operations cost a
  // twentieth, does not clear ten times the empty windows' 1M spread. Two
  // windows inside the noise would agree by chance, so neither column is
  // judged until both resolve: here the JIT column's row drifts as much.
  for(const settling of [AOT,heldTo(0.05)]){
    const result=await netCount(inProcess((n,warmup,arm)=>({instructions:40_000+(arm.startsWith('count-')&&arm.endsWith('/empty-2')?1_000_000:0)+
      n*(arm.endsWith('/work-2')?5_000:100_000),value:value(n,warmup)})),settling);
    const {counts}=calibrated(result);
    assert.equal(counts[0]!.net_2<PROBE_RESOLUTION*counts[0]!.spread&&counts[0]!.net>=PROBE_RESOLUTION*counts[0]!.spread,true,settling.kind);
    assert.equal(calibrated(result).reps,16*counts[0]!.reps,settling.kind);
    assert.equal(calibrated(result).warmup,calibrated(result).reps,settling.kind);
  }
});

test('a settling word names an AOT column, a JIT column, or a JIT column and its row\'s AOT reference',()=>{
  assert.deepEqual(parseSettling('aot'),{kind:'aot'});
  assert.deepEqual(parseSettling('jit'),{kind:'jit',reference:null});
  assert.deepEqual(parseSettling('jit=/out/count/fib-reference/reference.json'),{kind:'jit',reference:'/out/count/fib-reference/reference.json'});
  for(const word of [undefined,'','JIT','jit=','jit=1.3','jit=reference.json','--'])
    assert.throws(()=>parseSettling(word),/settling must be aot, jit or jit=<an absolute reference path>/);
});

test('control: a quiet count is one probe process a size, one count, and one more sized from its warm operations past the horizon',async()=>{
  // An nts JVM-like column: 50k per cold operation, 33k once warm, quiet
  // threads. The probes size its first count from the cold 50k; that count
  // reads 33k, so it is taken once more, sized to the target and the warmup
  // floor from 33k, past the timed path's horizon, and accepted.
  const arms:string[]=[],sample=jit({settle:1000,tiering:[0,50_000,25_000],settled:[0,50_000,25_000],warm:50_000,hot:33_000});
  const result=await netCount(async(n,warmup,arm,empties,works,primes)=>{arms.push(arm);return sample(n,warmup,arm,empties,works,primes);},JIT);
  assert.deepEqual(arms,['probe-1','probe-16','count-2065-22710','count-3334-33334']);
  assert.deepEqual(Object.keys(result.brackets),arms);
  assert.equal(calibrated(result).counts.length,2);
  near(perOperation(result),33_000,0.001);
});

// strings-node's brackets from a final strings run of #1703 (CPU 6-15), each
// taken by the two-process driver in a process of its own, standing here for
// the windows of one process: the probe's cold empty bracket for each probe's
// empty window, and the three warmup-63 empty brackets for that count's
// empty windows, in any order. That driver took one work bracket a count,
// which stands for each work window, the priming one included. They are
// keyed by repetitions alone: a count's windows stand for that size after
// any warmup.
const stringsNode:Record<string,number>={'probe-1/empty-1':1_256_190,'probe-1/work-1':352_425,
  'probe-16/empty-1':1_256_190,'probe-16/work-1':26_759_401,
  'count-63/empty-1':12_705_391,'count-63/empty-2':14_939_095,'count-63/empty-3':63_601,'count-63/work-0':21_742_205,'count-63/work-1':21_742_205,
  'count-63/work-2':21_742_205,'count-1008/empty-1':106_232,'count-1008/empty-2':91_918,'count-1008/empty-3':99_837,
  'count-1008/work-0':123_897_322,'count-1008/work-1':123_897_322,'count-1008/work-2':123_897_322};
const replayed=(windows:Record<string,number>)=>inProcess((n,warmup,arm)=>{
  const instructions=windows[arm.replace(/^(count-\d+)-\d+\//,'$1/')];assert.ok(instructions!==undefined,'unrecorded window '+arm);
  return {instructions,value:value(n,warmup)};
});

test('a count\'s verdict and value do not depend on the order its empty windows ran in',async()=>{
  // The review of 8b7769c57d: judged against the cold probe's empty bracket,
  // the first and third of these swapped accepted the 63-repetition work
  // bracket at 344,105 instructions per operation. Against their own spread,
  // every order grows it to 1,008 and reads 122,815, which it reads again
  // after the warmup floor that warm operation sets.
  const empties=['count-63/empty-1','count-63/empty-2','count-63/empty-3'].map(arm=>stringsNode[arm]!);
  for(const order of [[0,1,2],[0,2,1],[1,0,2],[1,2,0],[2,0,1],[2,1,0]]){
    const result=await netCount(replayed({...stringsNode,...Object.fromEntries(order.map((from,i)=>[`count-63/empty-${i+1}`,empties[from]!]))}),JIT);
    assert.deepEqual(calibrated(result).counts,[{reps:63,warmup:691,net:9_036_814,net_2:9_036_814,spread:14_875_494},
      {reps:1008,warmup:1008,net:123_797_485,net_2:123_797_485,spread:14_314},
      {reps:1008,warmup:8957,net:123_797_485,net_2:123_797_485,spread:14_314,reference:1},
      {reps:1008,warmup:20_000,net:123_797_485,net_2:123_797_485,spread:14_314,confirming:true,reference:1}],`order ${order}`);
    assert.equal(result.instructions,123_797_485);
    near(perOperation(result),122_815,1e-4);
  }
});

test('a count whose first empty window matches the probe\'s cold one still grows while its empty windows spread',async()=>{
  // The rule the review refused accepted this count at its calibrated size:
  // its first warmed empty sits on the cold probe's, so their gap is
  // nothing. Its second carries a 30M collection, which its net does not
  // clear ten times over, so it is taken again at 16 times the size.
  let collected=false;
  const result=await netCount(inProcess((n,warmup,arm)=>{
    const collection=!collected&&arm.startsWith('count-')&&arm.endsWith('/empty-2');if(collection)collected=true;
    return {instructions:100_000+n*33_000+(collection?30_000_000:0),value:value(n,warmup)};
  }),JIT);
  const {counts,reps}=calibrated(result);
  assert.equal(counts.length,2);assert.equal(counts[0]!.spread,30_000_000);assert.ok(counts[0]!.net<PROBE_RESOLUTION*counts[0]!.spread);
  assert.equal(reps,16*counts[0]!.reps);
  assert.equal(perOperation(result),33_000);
});

test('an outlier in one empty window never moves the count, and a larger one grows it',async()=>{
  // One collection lands in the count's first empty window, as nts JVM's 3.4M did at warmup 4096.
  for(const outlier of [3_400_000,40_000_000]){
    let warmed=0;
    const result=await netCount(inProcess((n,warmup)=>({instructions:40_000+n*33_000+(n===0&&warmup>0&&warmed++===0?outlier:0),
      value:value(n,warmup)})),JIT);
    assert.equal(calibrated(result).counts.length,outlier<COUNT_TARGET_INSTRUCTIONS/PROBE_RESOLUTION?1:2);
    assert.equal(perOperation(result),33_000,'the median empty window is a quiet one');
  }
});

test('a count takes its work windows as measured, and the cold empty window only sizes the probe',async()=>{
  // Every probe's cold empty window carries a 40M collection: the probe grows
  // past it, and the count is judged by its own warmed empty windows alone.
  // Its work windows carry extra instructions, which resolve like any work:
  // the count moves by their share.
  for(const share of [0.3,0.05]){
    const arms:string[]=[];
    const sample=jit({settle:0,tiering:[0],settled:[0],warm:33_000,hot:33_000,
      work:(arm,n)=>arm.startsWith('probe-')&&arm.endsWith('/empty-1')?40_000_000:arm.startsWith('count-')&&arm.includes('/work-')?Math.round(share*n*33_000):0});
    const result=await netCount(async(n,warmup,arm,empties,works,primes)=>{arms.push(arm);return sample(n,warmup,arm,empties,works,primes);},JIT);
    const reps=calibrated(result).reps;
    assert.deepEqual(arms.filter(arm=>!arm.startsWith('probe-')),[`count-${reps}-${calibrated(result).warmup}`],`outlier of ${share}`);
    assert.equal(calibrated(result).counts.length,1);
    near(perOperation(result),33_000*(1+share),0.001);
  }
});

test('work folded to nothing after warmup is an instrument failure that names its column and numbers',async()=>{
  const folded=jit({settle:1,tiering:[0],settled:[0,40_000,20_000],warm:0,hot:0,cold:5_000_000});
  await assert.rejects(netCount(folded,JIT,undefined,'strings-nts--jvm-'),(error:unknown)=>error instanceof CountFailure&&
    /^count driver: strings-nts--jvm- never resolved: its count at 50000000 repetitions \(warmup 50000000\): work windows \d+, \d+ instructions, empty windows \d+, \d+, \d+ \(median \d+, spread 40000\), nets -?\d+, -?\d+, under the 400000 its resolution needs$/.test(error.message));
});

test('a probe that never clears its empty window is an instrument failure that names its numbers',async()=>{
  await assert.rejects(netCount(inProcess((n,warmup)=>({instructions:100_000+(n%2)*50,value:{n,warmup,checksum:'same',nsPerOp:1}})),AOT),
    (error:unknown)=>error instanceof CountFailure&&
      /^count driver: the counted program's probe of 50000000 operations netted 0 instructions, under 10 times its empty window's 100000$/.test(error.message));
  // Control: a program whose answer changes between processes is the program's failure, not the counter's.
  await assert.rejects(netCount(inProcess((n,warmup,arm)=>({instructions:2000+n*6_000_000,
    value:{n,warmup,checksum:arm.startsWith('count-')?'changed':'same',nsPerOp:1}})),AOT),
    (error:unknown)=>!(error instanceof CountFailure)&&/count driver: checksums disagree/.test(String(error)));
});

test('a changed checksum or work request and nonpositive net counts refuse',async()=>{
  for(const mode of ['checksum','work','net'])await assert.rejects(netCount(inProcess((n,warmup,arm)=>({
    instructions:mode==='net'?2000:2000+n*6_000_000,
    value:{n:mode==='work'?n+1:n,warmup,checksum:mode==='checksum'&&arm.startsWith('count-')?'changed':'same',nsPerOp:1},
  })),AOT),/count driver:/);
  // A driver that counted other windows than it was asked is no count.
  await assert.rejects(netCount(async(n,warmup)=>({value:{n,warmup,checksum:'same',nsPerOp:1},works:[2000+n*6_000_000],primes:[],empties:[2000]}),AOT),
    /count driver: driver counted other windows than it was asked/);
});

/**
 * Runs bench.mjs's count mode against a stand-in for perf's control FIFO:
 * every command it writes is recorded and acknowledged as perf does, with
 * "ack\n" and a NUL. Returns the commands and the JSON line it printed.
 */
async function harnessWindows(t:Parameters<typeof testScratch>[0],windows:string|undefined){
  const folder=testScratch(t,'bench-harness-windows'),control=join(folder,'control'),ack=join(folder,'ack');
  assert.equal(spawnSync('mkfifo',[control,ack]).status,0);
  const entry=join(folder,'entry.mjs');
  writeFileSync(entry,`import { measure } from ${JSON.stringify(fileURLToPath(new URL('../../benchmarks/common/bench.mjs',import.meta.url)))};\n`+
    'let calls = 0;\nmeasure(() => ++calls);\n');
  // The stand-in holds both FIFOs open, as perf does, acknowledges each
  // command, and ends at `quit`, which the test sends once the program has.
  const perf=spawn(process.execPath,['-e',`
    const {openSync,readSync,writeSync}=require('node:fs');
    const control=openSync(${JSON.stringify(control)},'r+'),ack=openSync(${JSON.stringify(ack)},'r+'),byte=Buffer.alloc(1),commands=[];
    for(let line='';readSync(control,byte,0,1,null)===1;){
      const next=byte.toString();if(next!=='\\n'){line+=next;continue;}
      if(line==='quit')break;commands.push(line);line='';writeSync(ack,'ack\\n\\0');
    }
    process.stdout.write(JSON.stringify(commands));`],{env:testEnvironment(),stdio:['ignore','pipe','inherit']});
  let commands='';perf.stdout.on('data',(d:Buffer)=>commands+=d);
  const perfEnded=new Promise(resolve=>perf.on('close',resolve));
  const env={...testEnvironment(),NTS_BENCH_COUNT_MODE:'count',NTS_BENCH_COUNT_N:'5',NTS_BENCH_COUNT_WARMUP:'7',
    NTS_BENCH_COUNT_CONTROL:control,NTS_BENCH_COUNT_ACK:ack,...windows===undefined?{}:{NTS_BENCH_COUNT_WINDOWS:windows}};
  const ran=spawnSync(process.execPath,[entry],{env,encoding:'utf8'});
  writeFileSync(control,'quit\n');await perfEnded;
  return {status:ran.status,stderr:ran.stderr,commands:JSON.parse(commands) as string[],
    value:ran.status===0?JSON.parse(ran.stdout.trim().split('\n').at(-1)!):undefined};
}

test('the JS harness counts each named window after one warmup, reports work-1 past a priming window, and one unnamed window when none is named',async t=>{
  // Named: three empty windows of no operation, then two work windows of n.
  const named=await harnessWindows(t,windowNames(3,2).join(','));
  assert.equal(named.status,0,named.stderr);
  assert.deepEqual(named.commands,['enable empty-1','disable empty-1','enable empty-2','disable empty-2','enable empty-3','disable empty-3',
    'enable work-1','disable work-1','enable work-2','disable work-2']);
  // After the checksum's call and 7 warmup calls, the first work window
  // counted calls 9 to 13, and its sink is the one reported; the second ran 14 to 18.
  assert.deepEqual([named.value.n,named.value.warmup,named.value.sink],[5,7,9+10+11+12+13]);
  // Primed: work-0 runs between the empty windows and work-1, calls 9 to 13,
  // and is discarded; work-1, calls 14 to 18, is the one reported.
  const primed=await harnessWindows(t,windowNames(3,2,PRIME_WINDOWS).join(','));
  assert.equal(primed.status,0,primed.stderr);
  assert.deepEqual(primed.commands,['enable empty-1','disable empty-1','enable empty-2','disable empty-2','enable empty-3','disable empty-3',
    'enable work-0','disable work-0','enable work-1','disable work-1','enable work-2','disable work-2']);
  assert.deepEqual([primed.value.n,primed.value.warmup,primed.value.sink],[5,7,14+15+16+17+18]);
  // Unnamed, the single window the layout adapter enables with every event it counts.
  const single=await harnessWindows(t,undefined);
  assert.equal(single.status,0,single.stderr);
  assert.deepEqual(single.commands,['enable','disable']);
  assert.deepEqual([single.value.n,single.value.warmup,single.value.sink],[5,7,9+10+11+12+13]);
  // Windows that name no work, or names perf would not take, are refused before any window.
  for(const bad of ['empty-1,empty-2','empty 1,work-1']){
    const refused=await harnessWindows(t,bad);
    assert.notEqual(refused.status,0);assert.deepEqual(refused.commands,[]);
    assert.match(refused.stderr,/NTS_BENCH_COUNT_WINDOWS/);
  }
});

test('the driver exits with its own status when its instrument fails, so the row is held, not lost',t=>{
  const folder=testScratch(t,'count-driver-exit');
  const driver=fileURLToPath(new URL('./count-driver.ts',import.meta.url));
  const ran=spawnSync(process.execPath,[driver,'4',folder,'aot','--','true'],{encoding:'utf8',env:testEnvironment()});
  assert.equal(ran.status,COUNT_INSTRUMENT_EXIT,ran.stderr);
  assert.match(ran.stderr,/count instrument failed: .*CPU must be outside 4-5/);
  // A column that does not say how it settles is the instrument's failure too, before anything runs.
  const unsaid=spawnSync(process.execPath,[driver,'6',folder,'sideways','--','true'],{encoding:'utf8',env:testEnvironment()});
  assert.equal(unsaid.status,COUNT_INSTRUMENT_EXIT,unsaid.stderr);
  assert.match(unsaid.stderr,/count instrument failed: .*settling must be aot, jit or jit=<an absolute reference path>, not sideways/);
});

test('a counted run that fails is the program\'s only when perf ran it to its end and passed its status through',()=>{
  // perf's own CSV after a program it ran ended, as perf 7.3 writes its named windows on a hybrid CPU.
  const ran='\n<not counted>,,empty-1,0,0.00,,\n2062,,empty-1,10078,100.00,,\n<not counted>,,work-1,0,0.00,,\n2293106,,work-1,1293660,100.00,,\n';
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
  // A launcher's failure to run perf.
  assert.equal(countedRunFailure(status(124),ran),'instrument');
  // A host CPU limit's SIGXCPU, which perf passes through as 152 with its counter line.
  assert.equal(countedRunFailure(status(128+24),ran),'instrument');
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

// An engine reads its tiering flags from its environment (NODE_OPTIONS,
// Bun's BUN_JSC_*, the JVM's JAVA_TOOL_OPTIONS), which a settle identity does
// not hash: a count's program sees none of its caller's.
const ENGINE_FLAGS={NODE_OPTIONS:'--jitless',BUN_JSC_useJIT:'0',JAVA_TOOL_OPTIONS:'-Xint',_JAVA_OPTIONS:'-Xint',JDK_JAVA_OPTIONS:'-Xint'};
test('the counted environment holds no engine flag its caller holds',()=>{
  const counted=countedEnvironment({PATH:'/usr/bin',...ENGINE_FLAGS},'/count');
  for(const name of Object.keys(ENGINE_FLAGS))assert.equal(counted[name],undefined,name);
});

test('a count from its API, as host columns call it, closes its program\'s environment as the command does',async t=>{
  const folder=testScratch(t,'count-driver-closed'),cpu=cpuList(gateCpus(inheritedCpus()))[0]!,report=join(folder,'flags');
  // The program reports the engine flags it received and fails, which ends
  // the count as the program's own outcome once perf has run it to its end.
  const shown=Object.keys(ENGINE_FLAGS).map(name=>`\${${name}-absent}`).join(' ');
  await assert.rejects(countDriver({program:'/bin/sh',args:['-c',`printf %s "${shown}" > "$1"; exit 7`,'sh',report],cwd:folder,
    folder:join(folder,'count'),cpu,env:{...testEnvironment(),...ENGINE_FLAGS},settling:parseSettling('aot')}),
  (error:unknown)=>error instanceof CountedProgramFailed&&/counted run failed \(status 7\)/.test(error.message));
  assert.equal(readFileSync(report,'utf8'),Object.keys(ENGINE_FLAGS).map(()=>'absent').join(' '));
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
    const ran=spawnSync(process.execPath,[driver,String(cpu),join(folder,name),'aot','--',
      '/bin/sh','-c','printf %s "${NTS_HASH_KEY-absent}" > "$1"; exit 7','sh',report],{encoding:'utf8',env});
    assert.notEqual(ran.status,COUNT_INSTRUMENT_EXIT,'perf could not count the program here, so it never ran: '+ran.stderr);
    assert.match(ran.stderr,/counted run failed \(status 7\)/);
    assert.equal(readFileSync(report,'utf8'),COUNT_HASH_KEY,'the key the counted program received with caller key '+name);
  }
});

test('a candidate warmed past the timed path\'s horizon is accepted; one short of it is confirmed',async()=>{
  // The horizon is the timed path's own warmup, read from the harness.
  assert.equal(HORIZON_OPS,TIMED_WARMUP_CALLS);
  const java=readFileSync(fileURLToPath(new URL('../../benchmarks/common/Bench.java',import.meta.url)),'utf8');
  assert.match(java,new RegExp(`static final int TIMED_WARMUP_CALLS = ${TIMED_WARMUP_CALLS};`),'Bench.java warms as bench.mjs does');
  assert.match(java,new RegExp(`static final long TIMED_WARMUP_NS = ${String(TIMED_WARMUP_NS).replace(/\B(?=(\d{3})+$)/g,'_')}L;`));
  // At 50k an operation the floor warms 22,000 operations, past the horizon:
  // one count. At 60k it warms 18,334, short of it: one count and its
  // confirmation, at the horizon itself.
  for(const [cost,expected] of [[50_000,['count-2000-22000']],[60_000,['count-1667-18334','count-1667-20000']]] as const){
    const arms:string[]=[],sample=jit({settle:0,tiering:[0],settled:[0],warm:cost,hot:cost});
    await netCount(async(n,warmup,arm,empties,works,primes)=>{arms.push(arm);return sample(n,warmup,arm,empties,works,primes);},JIT);
    assert.deepEqual(arms.filter(arm=>arm.startsWith('count-')),expected,String(cost));
  }
});

test('each count process is planned from its last estimate of an operation, and a probe plans none',async()=>{
  const plans:[string,number|undefined][]=[],sample=jit({settle:0,tiering:[0],settled:[0],warm:296_000,hot:296_000});
  await netCount(async(n,warmup,arm,empties,works,primes,planned)=>{plans.push([arm,planned]);return sample(n,warmup,arm,empties,works,primes);},JIT);
  assert.deepEqual(plans.filter(([arm])=>arm.startsWith('probe-')).map(([,planned])=>planned),[undefined,undefined]);
  // The confirmation: its checksum call, warmup, priming and work windows at the candidate's own 296k.
  const {confirming:warmup}=confirmationWarmup(3717,296_000);
  assert.equal(warmup,HORIZON_OPS);
  assert.deepEqual(plans.at(-1),[`count-338-${warmup}`,(1+warmup+3*338)*296_000]);
  assert.equal(cpuBound(plans.at(-1)![1]),GUARD_BASE_SECONDS+Math.ceil((1+warmup+3*338)*296_000/500_000_000));
  assert.equal(cpuBound(undefined),GUARD_BASE_SECONDS);
});

/** A supervisor that records what it was asked and returns `result` over a clean exit. */
function supervisor(result:Partial<Awaited<ReturnType<Supervise>>>={}){
  const asked:{command:string;args:readonly string[];options:Parameters<Supervise>[2]}[]=[];
  const supervise:Supervise=async(command,args,options)=>{
    asked.push({command,args,options});
    return {status:0,signal:null,out:'',stdout:'',stderr:'',elapsedMs:1,...result};
  };
  return {asked,supervise};
}
/** A command lifetime that records the closers lent to it and which are still held. */
function lifetime(){
  const held=new Map<number,{name:string;closer:Parameters<Own>[1]}>(),lent:string[]=[];let next=0;
  const own:Own=(name,closer)=>{const id=++next;held.set(id,{name,closer});lent.push(name);return()=>{held.delete(id);};};
  return {own,held,lent};
}
const guardEnv={PATH:'/usr/bin'};

test('a counted process runs under the gate\'s command owner, its group\'s CPU budgeted from its plan and its stillness bounded',async()=>{
  const {asked,supervise}=supervisor({stdout:'{"n":1}\n'}),{own,held,lent}=lifetime();
  const ran=await guardedRun(['perf','stat','--','prog'],'/work',guardEnv,4e11,supervise,own);
  assert.deepEqual(ran,{command:['perf','stat','--','prog'],cwd:'/work',status:0,signal:null,stdout:'{"n":1}\n',stderr:''});
  // Its group is the command's while it runs, under a cancellation signal not raised, and released once it ends.
  const {signal,...options}=asked[0]!.options;
  assert.ok(signal instanceof AbortSignal&&!signal.aborted);
  assert.deepEqual([asked.length,asked[0]!.command,asked[0]!.args,options],[1,'perf',['stat','--','prog'],
    {cwd:'/work',env:guardEnv,pollMs:5000,idleMs:120_000,cpuBudgetSeconds:GUARD_BASE_SECONDS+800,reportLiveness:false}]);
  assert.deepEqual([lent,held.size],[['counted process perf'],0]);
  assert.equal(cpuBound(4e11),920);assert.equal(PARK_SECONDS,120);
  // A program's own failure passes through to the caller's verdict.
  const failed=await guardedRun(['perf'],'/work',guardEnv,undefined,supervisor({status:3,stderr:'boom'}).supervise,lifetime().own);
  assert.deepEqual([failed.status,failed.stderr],[3,'boom']);
  assert.equal(countedRunFailure(failed,'1,,work-1,1,100.00,,'),'program');
});

test('a counted process that parks is the instrument\'s failure, named',async()=>{
  const {supervise}=supervisor({status:null,signal:'SIGTERM',hung:'command NOT RUN (hung): perf; no output, process-group CPU activity or busy thread for 120000 ms'});
  await assert.rejects(guardedRun(['perf'],'/work',guardEnv,4e11,supervise,lifetime().own),(error:unknown)=>error instanceof CountFailure&&
    error.message==='count driver: counted run parked: command NOT RUN (hung): perf; no output, process-group CPU activity or busy thread for 120000 ms');
});

test('a counted process past its CPU budget is the instrument\'s failure, named',async()=>{
  const {supervise}=supervisor({status:null,signal:'SIGTERM',runaway:'command NOT RUN (runaway): perf; process-group user+sys CPU 920.000 s reached its 920 s budget'});
  await assert.rejects(guardedRun(['perf'],'/work',guardEnv,4e11,supervise,lifetime().own),(error:unknown)=>error instanceof CountFailure&&
    error.message==='count driver: counted run passed its CPU bound: command NOT RUN (runaway): perf; process-group user+sys CPU 920.000 s reached its 920 s budget');
});

test('a counted process that could not be run is the instrument\'s failure, named',async()=>{
  const {supervise}=supervisor({status:null,error:Error('spawn perf ENOENT')});
  await assert.rejects(guardedRun(['perf'],'/work',guardEnv,4e11,supervise,lifetime().own),(error:unknown)=>error instanceof CountFailure&&
    error.message==='count driver: counted run could not be run: spawn perf ENOENT');
});

test('an interrupted command stops its counted group through the owner and waits for it to drain',async()=>{
  // The owner settles only once the group has drained; the command's drain waits for that settling.
  let settle!:(result:Awaited<ReturnType<Supervise>>)=>void,seen:AbortSignal|undefined;
  const supervise:Supervise=(_command,_args,options)=>{seen=options.signal;return new Promise(resolve=>{settle=resolve;});};
  const {own,held}=lifetime();
  const running=guardedRun(['perf'],'/work',guardEnv,4e11,supervise,own);
  const closer=[...held.values()][0]!.closer;
  assert.equal(seen?.aborted,false);
  closer.cancel?.({kind:'signal',signal:'SIGINT'});
  assert.equal(seen?.aborted,true);
  let closed=false;const draining=closer.closed!().then(()=>{closed=true;});
  await new Promise(resolve=>setImmediate(resolve));
  assert.equal(closed,false,'the command waits until the owner reports its group drained');
  settle({status:null,signal:'SIGKILL',out:'',stdout:'',stderr:'',elapsedMs:1});
  await draining;
  await assert.rejects(running,(error:unknown)=>error instanceof CountFailure&&
    error.message==='count driver: counted run interrupted: its process group was stopped and has drained');
  assert.equal(held.size,0);
});

/**
 * Runs guardedRun in a command of its own, as nts-bench runs the driver: real
 * perf stat over a node workload that connects to a socket the test owns,
 * writes its pid and twenty fixed-size ticks, then parks until the test
 * releases it, and only then writes ticks 21 to 40 and `done`. The socket is
 * the readiness channel and the barrier: the test acts only on what it has
 * read, while the workload provably waits for it. `interrupt` sends the
 * command SIGINT, as a terminal's Ctrl-C sends it, at the barrier and never
 * releases it; `release` releases it; `refuse` names an event perf refuses
 * before it starts the workload. Returns the command's exit and output,
 * whether the counted group's leader (perf) or the workload still lived at
 * the moment the command exited, and everything the workload wrote. The
 * socket and the command are owned by the test: its cleanup, registered
 * before the socket listens and so before anything that can fail after it,
 * interrupts a launched command still running, which drains its group, and
 * closes the socket even if the drain fails. `environment` and `launch` can
 * inject setup and spawn failures; `observe` is shown the socket server once
 * it exists.
 */
async function countedWorkload(t:Parameters<typeof testScratch>[0],mode:'interrupt'|'release'|'refuse',
  {environment=testEnvironment,launch=spawn,observe=()=>{}}:{
    environment?:()=>NodeJS.ProcessEnv;launch?:(command:string,args:string[],options:SpawnOptions)=>ChildProcess;
    observe?:(server:Server)=>void;
  }={}){
  const folder=testScratch(t,'count-driver-interrupt'),csv=join(folder,'perf.csv');
  // Abstract, so the scratch path's length never limits it: the workload adds the leading NUL an argument cannot carry.
  const name='nts-count-driver-interrupt-'+randomUUID(),address='\0'+name;
  const cpu=cpuList(gateCpus(inheritedCpus()))[0]!,workload=join(folder,'workload.mjs'),entry=join(folder,'entry.mjs');
  writeFileSync(workload,`import {connect} from 'node:net';
const socket=connect('\\0'+process.argv[2]);socket.setEncoding('utf8');
let sink=0,released=false;
const work=()=>{let local=0;for(let i=0;i<60_000_000;i++)local+=i%7;return local;};
const ticks=(from,to)=>{for(let tick=from;tick<=to;tick++){sink+=work();socket.write('tick '+tick+'\\n');}};
socket.on('connect',()=>{socket.write('start '+process.pid+'\\n');ticks(1,20);});
socket.on('data',text=>{if(released||!text.includes('release'))return;released=true;ticks(21,40);socket.end('done '+sink+'\\n');});
// A closed barrier, never released, ends the workload: no fixture leaves it parked.
socket.on('close',()=>{if(!released)process.exit(3);});
socket.on('error',()=>process.exit(4));
`);
  const event=mode==='refuse'?'nts-no-such-event/u':'instructions:u';
  writeFileSync(entry,`import {guardedRun} from ${JSON.stringify(fileURLToPath(new URL('./count-driver.ts',import.meta.url)))};
import {runAsCommand} from ${JSON.stringify(fileURLToPath(new URL('../differential/command-entry/main.ts',import.meta.url)))};
runAsCommand(import.meta.url,async()=>{
  const ran=await guardedRun(['perf','stat','-x,','-o',${JSON.stringify(csv)},'-e',${JSON.stringify(event)},'--','taskset','-c',${JSON.stringify(String(cpu))},
    process.execPath,${JSON.stringify(workload)},${JSON.stringify(name)}],${JSON.stringify(folder)},process.env,4e9);
  process.stdout.write(JSON.stringify({status:ran.status,signal:ran.signal,stderr:ran.stderr})+'\\n');
  return 0;
});
`);
  let written='',connected=0,ended=false,barrier:Socket|undefined,command:ChildProcess|undefined;
  let spawned=false,closed=false,commandFailure:string|undefined;
  let stdout='',stderr='',exit:{status:number|null;signal:NodeJS.Signals|null;alive:string[]}|undefined;
  const server=createServer(socket=>{
    connected++;barrier=socket;socket.setEncoding('utf8');
    socket.on('data',(part:string)=>written+=part);socket.on('end',()=>ended=true);socket.on('error',()=>{});
  });
  observe(server);
  // The socket's owner, before it listens: every later step that fails still ends here.
  t.after(async()=>{
    try{
      if(command&&spawned&&!closed&&exit===undefined){
        command.kill('SIGINT');
        await waitFor('the interrupted count driver to end',()=>exit!==undefined||closed);
      }
    }finally{
      barrier?.destroy();
      await new Promise<void>(resolve=>server.close(()=>resolve()));
    }
  });
  await new Promise<void>((resolve,reject)=>{server.once('error',reject);server.listen(address,resolve);});
  command=launch(process.execPath,[entry],{env:environment(),stdio:['ignore','pipe','pipe']});
  command.once('spawn',()=>{spawned=true;});
  command.on('error',(error:Error)=>{
    commandFailure??=spawned?`count driver process error: ${error.message}`:`count driver failed to spawn: ${error.message}`;
  });
  command.once('close',()=>{
    closed=true;
    if(exit===undefined)commandFailure??='count driver closed without an exit event';
  });
  command.stdout?.on('data',(part:Buffer)=>stdout+=part);command.stderr?.on('data',(part:Buffer)=>stderr+=part);
  // Who of the counted group lived when the command exited: its leader, perf,
  // and the workload, each by the birth the test observed, through the process-stat owner.
  const born:{name:string;pid:number;started:number}[]=[];
  command.on('exit',(status,signal)=>{
    const alive=born.filter(({pid,started})=>{const now=readProcessStat(pid,liveProcessStat,unreadableIsAbsent);return now?.live===true&&now.started===started;});
    exit={status,signal,alive:alive.map(({name})=>name)};
  });
  const failed=()=>commandFailure;
  await waitFor('the count driver to spawn',()=>spawned,{stopped:failed});
  const stopped=()=>commandFailure??(exit===undefined?undefined:`the command exited ${exit.status??exit.signal}: ${stdout}${stderr}`);
  const finished=()=>closed&&exit!==undefined;
  const result=()=>({...exit!,stdout,stderr,written,connected,csv:existsSync(csv)?readFileSync(csv,'utf8'):''});
  if(mode==='refuse'){
    await waitFor('the refused count driver to finish',finished,{stopped:failed});
    return result();
  }
  await waitFor('the workload to park at its barrier',()=>/^tick 20$/m.test(written),{stopped});
  // Parked at the barrier, the workload and perf are alive until the test acts.
  const pid=Number(written.match(/^start (\d+)$/m)![1]),own=readProcessStat(pid,liveProcessStat,unreadableIsAbsent);
  assert.ok(own?.live,'the parked workload was not alive');
  const leader=readProcessStat(own.group,liveProcessStat,unreadableIsAbsent);
  assert.ok(leader?.live,'the counted group had no leader');
  born.push({name:'perf',pid:own.group,started:leader.started},{name:'workload',pid,started:own.started});
  if(mode==='interrupt')command.kill('SIGINT');
  else barrier!.write('release\n');
  await waitFor('the count driver to finish',finished,{stopped:failed});
  if(mode==='release')await waitFor('the workload\'s output to end',()=>ended);
  return result();
}

/**
 * Certifies the fixture's socket once its own cleanup has run: hooks run in
 * the order they are registered, so `certify` registers a check behind
 * countedWorkload's cleanup. The server must have
 * emitted 'close' and stopped listening. A server still listening is named,
 * and closed here, so the file still finishes.
 */
function certifiedSocket(t:Parameters<typeof testScratch>[0]){
  let server:Server|undefined,closed=false;
  const observe=(owned:Server)=>{server=owned;owned.on('close',()=>{closed=true;});};
  const certify=()=>t.after(()=>{
    assert.ok(server,'the fixture never made its socket');
    const listening=server.listening;
    if(listening)server.close();
    assert.equal(listening,false,'the fixture left its socket listening after its cleanup');
    assert.equal(closed,true,'the fixture\'s socket never emitted close');
  });
  return {observe,certify,listening:()=>server?.listening===true};
}

test('an interrupted count leaves no counted process behind: the group drains before the command exits 130',async t=>{
  const socket=certifiedSocket(t),controlSocket=certifiedSocket(t);
  const run=await countedWorkload(t,'interrupt',{observe:socket.observe});
  socket.certify();
  assert.equal(run.status,130,run.stderr);
  // Nothing of the group lived when the command exited, so nothing of it could write after.
  assert.deepEqual(run.alive,[],'the counted group outlived the command');
  assert.match(run.written,/^tick 20$/m);
  assert.doesNotMatch(run.written,/^tick 21$|^done/m,'the workload passed a barrier that was never released');
  // The control: the same workload, released at the same barrier, runs to its end and is counted.
  const control=await countedWorkload(t,'release',{observe:controlSocket.observe});
  controlSocket.certify();
  assert.equal(control.status,0,control.stderr);
  assert.deepEqual(JSON.parse(control.stdout.trim().split('\n').at(-1)!).status,0);
  assert.deepEqual(control.alive,[]);
  assert.match(control.written,/^tick 21$/m);assert.match(control.written,/^tick 40\ndone \d+$/m);
  assert.match(control.csv,/^\d+,,(cpu_(core|atom)\/)?instructions/m,'perf counted the released workload');
});

test('a counted launch perf refuses before its workload starts returns perf\'s status and leaves no handle behind',async t=>{
  // The file's own handles (the runner's pipes) before the fixture opens any.
  const kinds=['FSReqCallback','PipeServerWrap','PipeWrap','ProcessWrap'];
  const open=()=>process.getActiveResourcesInfo().filter(kind=>kinds.includes(kind)).sort();
  const before=open(),socket=certifiedSocket(t);
  const run=await countedWorkload(t,'refuse',{observe:socket.observe});
  socket.certify();
  // The command completes; the counted run's receipt carries perf's refusal.
  assert.equal(run.status,0,run.stderr);
  const receipt=JSON.parse(run.stdout.trim().split('\n').at(-1)!) as {status:number;signal:null;stderr:string};
  assert.ok(receipt.status!==0&&receipt.signal===null,'perf accepted an event that does not exist: '+run.stdout);
  assert.match(receipt.stderr,/event syntax error/);
  assert.equal(run.connected,0,'the workload started though perf refused its event');
  // Registered after the fixture's cleanup, so it runs once that has closed the socket, which
  // certify checks directly. The runner's own pipes may close meanwhile; no kind may grow past
  // what the file held before.
  t.after(()=>{
    const count=(list:string[],kind:string)=>list.filter(one=>one===kind).length,after=open();
    assert.deepEqual(kinds.filter(kind=>count(after,kind)>count(before,kind)),[],`the refused launch left a handle active: ${after} after ${before}`);
  });
});

test('a fixture whose own setup fails once its socket listens reports that failure by name and closes the socket',async t=>{
  // The command's environment fails as testEnvironment does when the gate's temporary filesystem is full.
  const full=Object.assign(Error('ENOSPC: no space left on device, mkdir (the fixture\'s environment)'),{code:'ENOSPC'});
  const socket=certifiedSocket(t);let listeningAtFailure=false;
  await assert.rejects(countedWorkload(t,'release',{observe:socket.observe,environment:()=>{listeningAtFailure=socket.listening();throw full;}}),
    (error:unknown)=>error===full);
  socket.certify();
  assert.equal(listeningAtFailure,true,'the failure came before the socket listened, so it tests nothing');
});

const emfile=Object.assign(new Error('spawn EMFILE'),{code:'EMFILE'});
for(const [name,error,expected] of [
  ['fails to spawn with EMFILE',emfile,/count driver failed to spawn: spawn EMFILE/],
  ['closes without exit',undefined,/count driver closed without an exit event/],
] as const){
  test(`a count driver that ${name} after listen reports the failure and closes the socket`,async t=>{
    const socket=certifiedSocket(t);
    const running=countedWorkload(t,'refuse',{observe:socket.observe,launch:()=>{
      assert.equal(socket.listening(),true,'the driver launch must follow the socket listen');
      const child=new ChildProcess();
      // Like a failed spawn, the child has no stdio and will never emit exit.
      process.nextTick(()=>{
        if(error)child.emit('error',error);
        else child.emit('spawn');
        child.emit('close',1,null);
      });
      return child;
    }});
    socket.certify();
    await assert.rejects(running,expected);
  });
}
