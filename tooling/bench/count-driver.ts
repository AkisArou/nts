// One definition of --count for native and host columns. A replay uses the
// recorded warmup and work size, with the same empty subtraction.
import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {closeSync,existsSync,mkdirSync,openSync,readFileSync,rmSync} from 'node:fs';
import {basename,dirname,join} from 'node:path';
import {durableRecord} from '../gate/durable-record.ts';
import {cpuList,performanceCpus} from '../gate/affinity.ts';
import {FIXED_AMBIENT,hostEnvironment} from '../gate/host-environment.ts';
import {registerCommandCloser,runAsCommand} from '../differential/command-entry/main.ts';
import {TIMED_WARMUP_CALLS} from '../../benchmarks/common/bench.mjs';
import {activeCommand,COMMAND_ACTIVITY_POLL_MS} from '../gate/active-command.ts';
import {parseSettleSpec,recordedSettle,SETTLE_SPEC_VARIABLE,settleIdentity,writeSettle,type Settled,type SettleHost,type SettleSpec} from './count-settle.ts';
import {hostObservations} from '../gate/host-observations.ts';

export const COUNT_INSTRUMENT='instruction-calibrated-empty-subtracted-v1';
// Count enough work to amortize residual counter resolution, without making
// the chosen work depend on machine load. The existing driver bound remains.
export const COUNT_TARGET_INSTRUCTIONS=100_000_000;
const MAX_REPETITIONS=50_000_000;
/** Private request from the native-count launcher to the executable's count owner: each executable's warmup and repetitions. */
export const COUNT_REPLAY_REQUEST='NTS_BENCH_COUNT_REPS';
// A probe or count resolves when its net is at least this many times the
// spread of its empty brackets, which subtraction cannot remove: a JIT's own
// threads add one-sided work to a bracket, a tier-up transient or a sporadic
// collection, so a resolved estimate is off by a bounded share, not by its
// sign.
export const PROBE_RESOLUTION=10;
/** Empty brackets per size: their median is subtracted, their spread resolves. */
export const EMPTY_BRACKETS=3;
const PROBE_GROWTH=16;
/**
 * A JIT count is settled when its per-operation count no longer moves with
 * more warmup. A candidate is a count whose second work window's net over its
 * first is within 1/SETTLE_TOLERANCE of its row's AOT reference's over the
 * same operations (until then it is taken again larger). A candidate warmed
 * by fewer than HORIZON_OPS operations is then confirmed by one more process
 * at SETTLE_CONFIRMATION times its warmup, clamped as below, and the same
 * repetitions; one
 * warmed past them is accepted. Agreement between two windows at one warmup cannot tell a cold
 * plateau from a settled column: number-format-significant's nts JVM read
 * 3.85M instructions an operation at a warmup of 304 in both windows, and
 * 286k after 3,909. A confirmation that drops by more than 1/SETTLE_TOLERANCE
 * shows the candidate was cold: it is judged as a count of its own, and once
 * a candidate, confirmed in turn. A rise, or a change within the tolerance,
 * accepts the candidate: a stateful row's work legitimately rises with the
 * operations before it (event-state). A confirmation is judged by its own windows first: one
 * that does not settle, whichever way its operation moved, is judged as a
 * count of its own: awfy-deltablue's Bun JIT, settled at 52.8M an operation
 * after 21, read 72.5M after 336 with work windows 0.716 apart against its
 * AOT reference's 0.9999, still tiering, and its cell counted 31.5M once settled. HORIZON_OPS is the timed path's own
 * warmup (bench.mjs and Bench.java warm TIMED_WARMUP_CALLS calls): a count
 * warmed past it is at least as warm as the timing it stands beside, so a
 * plateau beyond it would mislead that timing too, which no count can fix.
 *
 * The warmup floor (WARMUP_FLOOR_INSTRUCTIONS) counts instructions, which a
 * cold operation meets at once, while tier-up thresholds count operations:
 * the confirmation's factor, not the floor, is what spans a plateau. A
 * confirmation is warmed SETTLE_CONFIRMATION times its candidate's warmup,
 * clamped to HORIZON_OPS, the state the timed path measures, and to the
 * operations SETTLE_CAP_INSTRUCTIONS allows at the candidate's own
 * operation: jetstream-esprima-next-wtb's node, at 750M instructions an
 * operation after 41, is confirmed at 533 operations rather than 656.
 *
 * A column's reach (reachOf) is the warmest count the instrument takes: the
 * horizon, or the operations SETTLE_CAP_INSTRUCTIONS allows at its operation
 * if fewer. A count at its reach that settles is accepted, with no
 * confirmation: at the horizon it is the state the timed path measures, and
 * short of it, the best measurement within the cap, which the count marks
 * reach-limited (cap-limited) with its reach and operation. A candidate whose
 * confirmation the cap leaves under CONFIRMATION_FLOOR times its warmup, short
 * of the horizon, is not confirmed that close to it, which could not tell a
 * cold plateau from a settled one: it is taken again at its reach. A count
 * that has not settled is taken again at its reach, or past it only by its
 * own repetitions: awfy-deltablue's Bun JIT, unsettled at 31.1M an operation
 * after 3,584, whose reach is 12,878, could neither be confirmed nor grown
 * under the old plan, and failed. One that can grow no further, its next
 * count past the cap or its repetitions at MAX_REPETITIONS, is taken again
 * at its reach if it is short of it; at its reach it is accepted marked
 * unsettled (Unsettled), with its windows and the ratio it was held to, and
 * is never a reference. A count that never resolves is a named failure.
 *
 * A JIT cell whose settle point is recorded for its identity (count-settle.ts:
 * the instrument's bytes, its row and column, the counted program's and every
 * declared input's bytes, its arguments, the host CPU) counts once at that
 * point's warmup and repetitions, with no probe and no confirmation. The
 * point was confirmed for exactly what runs, so the confirmation would
 * repeat a known measurement. The hit keeps the whole settle judgment: it
 * must resolve, its windows must settle against the row's AOT reference, and
 * its operation must not read more than 1/SETTLE_TOLERANCE above the
 * recorded one, which a cold plateau at a stale point would. A hit that fails
 * any of them is kept in the calibration with its reason, and the full
 * protocol above runs after it. A hit is marked reach-limited exactly when
 * the count its point records was: a point confirmed short of its reach is
 * not at its reach, whatever the hit's own operation allows.
 */
export const SETTLE_TOLERANCE=10;
export const SETTLE_CONFIRMATION=16;
export const HORIZON_OPS:number=TIMED_WARMUP_CALLS;
export const SETTLE_CAP_INSTRUCTIONS=400_000_000_000;
/** The least share of SETTLE_CONFIRMATION a clamped confirmation keeps: half its factor. */
export const CONFIRMATION_FLOOR=SETTLE_CONFIRMATION/2;
/** A column's reach: the warmest count the instrument takes at `warm` instructions an operation. */
export const reachOf=(warm:number)=>Math.min(HORIZON_OPS,Math.floor(SETTLE_CAP_INSTRUCTIONS/warm));
/**
 * The mark a count accepted at its reach short of the horizon carries in its
 * calibration: the warmup it took, and its reach at the operation it measured.
 * A count is planned at the reach of the count before it, so a count whose
 * operation reads dearer than that one's is at or past its own reach.
 */
export type ReachLimited={warmup:number;reach:number;per_operation_instructions:number;cap_instructions:number};
/**
 * The mark a count that never settled carries, accepted at its reach because
 * it can warm no further: its warmup and reach, its two work windows an
 * operation, their ratio and the ratio it was held to. It is never settled and
 * never a reference: no band cohort, base or head takes it.
 */
export type Unsettled={warmup:number;reach:number;work_1_per_op:number;work_2_per_op:number;ratio:number;reference:number};
/**
 * The warmup a candidate warmed `warmup` operations of `warm` instructions is
 * confirmed at, and the least the cap may leave it before it is taken again at its reach.
 */
export function confirmationWarmup(warmup:number,warm:number):{confirming:number;least:number}{
  return {confirming:Math.min(warmup*SETTLE_CONFIRMATION,HORIZON_OPS,Math.floor(SETTLE_CAP_INSTRUCTIONS/warm)),
    least:Math.min(warmup*CONFIRMATION_FLOOR,HORIZON_OPS)};
}
/**
 * The least warmup a JIT count is taken after, in instructions of its own
 * warm operations: the timed path's order (bench.mjs and Bench.java warm
 * 20,000 calls or 300 ms), so a count measures no colder a state than the
 * timing beside it. A cold probe sizes a JIT column's repetitions from
 * operations that parse and compile, so objects' node column was once
 * counted after a warmup of 10 operations, 1.2M instructions.
 */
export const WARMUP_FLOOR_INSTRUCTIONS=1_000_000_000;
/** The share a JIT count is sized past its target and floor by, so that a slightly warmer estimate does not ask again. */
const SIZING_SLACK=1+1/PROBE_RESOLUTION;
/**
 * How a counted column is accepted once its count resolves, as its caller
 * names it. An AOT column (nts C, f64, LLVM, C++, ScriptC) has nothing to
 * tier, so resolution alone accepts it. A JIT column (node, Bun, Java, nts
 * JVM) is settled when its work-2/work-1 ratio is within 1/SETTLE_TOLERANCE
 * of its row's AOT executable's at the same warmup and repetitions: a
 * stateful row's per-operation work legitimately moves from one window to the
 * next, by an amount that depends on which operations the windows cover.
 * `reference` is that executable's description (nts-bench's
 * `Counting::reference`: program, arguments and directory, in a folder that
 * keeps its counts); without one, the ratio is held to 1.
 */
export type Settling={kind:'aot'}|{kind:'jit';reference:string|null};
/** A settling from its command-line word: `aot`, `jit`, or `jit=<the reference's absolute path>`. */
export function parseSettling(word:string|undefined):Settling{
  if(word==='aot')return {kind:'aot'};
  if(word==='jit')return {kind:'jit',reference:null};
  const reference=/^jit=(\/.+)$/.exec(word??'')?.[1];
  assert.ok(reference!==undefined,'count driver: settling must be aot, jit or jit=<an absolute reference path>, not '+word);
  return {kind:'jit',reference};
}
/** A JIT column's reference ratio at a count's warmup and repetitions. */
export type Reference=(warmup:number,reps:number)=>Promise<number>;
/** How netCount judges a resolved count: an AOT column accepts it; a JIT column settles against its reference, or against 1. */
export type Judging={kind:'aot'}|{kind:'jit';reference:Reference|null};
/**
 * The driver's exit status when the count instrument failed, not the counted
 * program: an unusable calibration, a counter that did not count, an answer
 * outside the driver contract. nts-bench (count_driver_failed) holds such a
 * row as the instrument's; the program's own failure keeps its outcome.
 */
export const COUNT_INSTRUMENT_EXIT=3;
/**
 * The process hash key every counted program runs under. A program with keyed
 * table hashing draws a fresh secret key each run, and with it every table's
 * probe placement, so a count of that work would move from run to run. Under
 * one fixed key the same program does the same work every time. Only the
 * counted bracket sets it: the gate refuses a caller's key, and nts-bench
 * strips one from timed runs.
 */
export const COUNT_HASH_KEY='6e74732d636f756e';
/**
 * A counted program's whole environment. These are benchmark programs, not
 * tooling children: only declared host tools, fixed ambient values, this
 * counter's own temporary and the count's hash key cross over, the key last so
 * that no caller's key reaches a count.
 */
export function countedEnvironment(launcher:NodeJS.ProcessEnv,folder:string):NodeJS.ProcessEnv{
  return {...hostEnvironment(launcher),...FIXED_AMBIENT,TMPDIR:folder,NTS_HASH_KEY:COUNT_HASH_KEY};
}
/** The counted program itself failed: its outcome, never the instrument's. */
export class CountedProgramFailed extends Error {}
type Value={checksum:string;n:number;warmup:number;nsPerOp:number;[key:string]:unknown};
/**
 * One counted process: its warmup, then its windows, each counted alone. Its
 * empty windows run the work windows' path with no operation, before them, so
 * nothing the work changes reaches them; its priming windows and then its work
 * windows each run the same n operations, one after the other.
 */
type Windows={value:Value;works:number[];primes:number[];empties:number[];receipt?:unknown};
/**
 * Runs one counted process: `warmup` operations, `empties` empty windows, then
 * `primes` priming windows and `works` work windows of `n` operations each.
 */
/**
 * One count process. `planned` is the instructions the driver expects it to
 * run, from its last estimate of an operation, which sizes the process's CPU
 * bound (CountGuard); a probe, whose operation is not yet known, plans none.
 */
type Sample=(n:number,warmup:number,arm:string,empties:number,works:number,primes:number,planned?:number)=>Promise<Windows>;
/** The windows a process counts, in order: a priming window is work-0, and the harness runs it as a work window. */
export const windowNames=(empties:number,works:number,primes:0|1=0)=>[...Array.from({length:empties},(_,i)=>`empty-${i+1}`),
  ...(primes?['work-0']:[]),...Array.from({length:works},(_,i)=>`work-${i+1}`)];
/** A count's work windows: the first is the count, the second judges whether a JIT column settled. */
export const WORK_WINDOWS=2;
/**
 * A JIT count's priming window, work-0: n operations after the empty windows
 * and before work-1, counted and discarded, so that work-1 follows a work
 * window exactly as work-2 does and the two are the same experiment. The
 * transition out of the empty windows lands in it: json-parse-typed's Bun JIT
 * at 16 operations read 136.7M, 95.7M and 94.9M an operation in three work
 * windows, its first carrying 41M an operation the next two did not (#1703).
 * It runs after the warmup rather than out of it: a warmup shortened by n
 * would leave a count whose warmup is its repetitions with none, and its
 * empty windows cold. An AOT count judges no ratio, so it takes none, and a
 * native count runs exactly the process it ran before.
 */
export const PRIME_WINDOWS=1;
/** The counter itself could not measure this column: an instrument failure,
 * not an outcome of the counted program. */
export class CountFailure extends Error{}
function positive(value:number,what:string):number{
  assert.ok(Number.isSafeInteger(value)&&value>0,'count driver: invalid '+what);return value;
}
/**
 * Each named window's instructions, from perf's CSV: one counted line a
 * window, on one PMU for its whole window. A window perf multiplexed (under
 * 99% running), or one it did not count, would be a scaled or missing count,
 * so either refuses by name.
 */
export function windowCounts(csv:string,names:readonly string[]):number[]{
  const lines=csv.split('\n').map(line=>line.split(',').map(field=>field.trim()));
  return names.map(name=>{
    const counted=lines.filter(fields=>fields[2]===name&&fields[0]!=='<not counted>');
    assert.ok(counted.length===1&&/^\d+$/.test(counted[0]![0]!),`count driver: window ${name} was not counted on one PMU`);
    assert.ok(Number(counted[0]![4])>=99,`count driver: window ${name} ran ${counted[0]![4]}% of its time on its PMU, so its count is scaled`);
    return positive(Number(counted[0]![0]),`${name} instructions`);
  });
}
/**
 * Whose failure a counted run's nonzero status is. The run is
 * `perf stat ... -- taskset -c N program` under CountGuard, and only a status
 * perf passed through from a program it counted is the program's own
 * outcome. Every other one is the instrument's or the host's, and holds: a
 * launcher's failure to run a command (124-127); perf ended by a signal; a
 * SIGKILL (137), which a program never sends itself, so the kernel's OOM
 * killer sent it; a SIGXCPU (152), which only a CPU limit the host set
 * sends; and a perf that wrote no counter line, which never ran the
 * program to its end (an event it could not open, a busy counter, a usage
 * error). perf writes its counter line, `<not counted>` included, whenever
 * the program it ran has ended.
 */
export function countedRunFailure(receipt:{status:number|null;signal:NodeJS.Signals|null},csv:string|null):'program'|'instrument'{
  if(receipt.signal!==null||receipt.status===null)return 'instrument';
  if(receipt.status>=124&&receipt.status<=127||receipt.status===128+9||receipt.status===128+24)return 'instrument';
  const ran=csv?.split('\n').some(line=>/^(?:empty|work)-\d+$/.test(line.split(',')[2]?.trim()??''))??false;
  return ran?'program':'instrument';
}
export function fixedRepetitions(value:unknown,what:string):number{
  assert.ok(typeof value==='number'&&Number.isSafeInteger(value)&&value>0&&value<=MAX_REPETITIONS,
    'count driver: '+what+' must be a whole number from 1 to '+MAX_REPETITIONS);
  return value;
}

const plainObject=(value:unknown):value is Record<string,unknown>=>value!==null&&typeof value==='object'&&!Array.isArray(value);
/**
 * The repetitions a native executable replays (COUNT_REPLAY_REQUEST: its
 * basename to its recorded repetitions). A native column is AOT, warmed by
 * its own repetitions, so they name its whole process.
 */
export function replayRepetitions(raw:string|undefined,program:string):number|undefined{
  if(raw===undefined)return undefined;
  const request:unknown=JSON.parse(raw);
  assert.ok(plainObject(request),'count driver: invalid replay request');
  const entries=Object.entries(request);
  assert.ok(entries.length>0,'count driver: empty replay request');
  const reps=new Map(entries.map(([name,value])=>{
    assert.match(name,/^[A-Za-z0-9][A-Za-z0-9_.-]*\.nts(?:llvm)?$/,'count driver: invalid replay executable '+name);
    return [name,fixedRepetitions(value,name+' repetitions')];
  }));
  return reps.get(basename(program));
}

/**
 * One count's process at `reps` repetitions after `warmup` operations, with
 * `primes` priming windows (PRIME_WINDOWS). A count at a recorded settle
 * point is its own arm, `recorded-…`, so a fallback count at the same size
 * keeps its own folder and windows beside it.
 */
const countProcess=(sample:Sample,reps:number,warmup:number,primes:number,perOperation?:number,kind:'count'|'recorded'='count')=>
  sample(reps,warmup,`${kind}-${reps}-${warmup}`,EMPTY_BRACKETS,WORK_WINDOWS,primes,
    perOperation===undefined?undefined:Math.ceil((1+warmup+(primes+WORK_WINDOWS)*reps)*perOperation));
/** One count: its work windows and its empty windows, all in one process after one warmup. */
type Sized={reps:number;warmup:number;value:Value;works:number[];empties:number[];empty:number;spread:number;
  net:number;net2:number;drift:number};
function measured(reps:number,warmup:number,windows:Windows):Sized{
  const sorted=[...windows.empties].sort((a,b)=>a-b),empty=sorted[(sorted.length-1)>>1]!;
  const [net,net2]=windows.works.map(work=>work-empty) as [number,number];
  return {reps,warmup,value:windows.value,works:windows.works,empties:windows.empties,empty,spread:sorted.at(-1)!-sorted[0]!,
    net,net2,drift:net2/net};
}
/** At least PROBE_RESOLUTION times the empty windows' spread, and at least one instruction's resolution. */
const resolution=(sized:Sized)=>PROBE_RESOLUTION*Math.max(sized.spread,1);
/** Both work windows resolve: two windows inside the noise would agree by chance. */
const resolved=(sized:Sized)=>sized.net>=resolution(sized)&&sized.net2>=resolution(sized);
/** The ratio a JIT count's drift is held to: its row's AOT reference's over the same operations, or 1 with none. */
const heldTo=async(judging:Judging&{kind:'jit'},sized:Sized)=>judging.reference?judging.reference(sized.warmup,sized.reps):1;
const settles=(sized:Sized,ratio:number)=>Math.abs(sized.drift-ratio)*SETTLE_TOLERANCE<=ratio;
/** A confirmation's first work window an operation is more than 1/SETTLE_TOLERANCE under its candidate's: the candidate was cold. */
const dropsFrom=(candidate:Sized,confirmation:Sized)=>
  confirmation.net/confirmation.reps*SETTLE_TOLERANCE<candidate.net/candidate.reps*(SETTLE_TOLERANCE-1);
function numbers(what:string,sized:Sized):string{
  return `${what} at ${sized.reps} repetitions (warmup ${sized.warmup}): work windows ${sized.works.join(', ')} instructions, `+
    `empty windows ${sized.empties.join(', ')} (median ${sized.empty}, spread ${sized.spread}), nets ${sized.net}, ${sized.net2}`;
}

type Probe={operations:number;perOperation:number;reps:number};
/** How a count was judged: as AOT, or as JIT against its row's AOT reference or against 1. */
export type SettlingRecord={kind:'aot'}|{kind:'jit';reference:'aot'|'none'};
const settlingRecord=(judging:Judging):SettlingRecord=>judging.kind==='aot'?judging:{kind:'jit',reference:judging.reference?'aot':'none'};
/** One count process's size and nets, and for a JIT count the ratio it was held to. */
export type CountTaken={reps:number;warmup:number;net:number;net_2:number;spread:number;reference?:number;
  /** Set on a count that confirms the candidate before it, at its confirmationWarmup. */
  confirming?:true;
  /** Set on a count taken at its recorded settle point. */
  recorded?:true};
/**
 * How a JIT count met its recorded settle point (count-settle.ts): accepted
 * at it (hit), counted at it and judged unsettled, unresolved or colder
 * (mismatch, with why), or none was recorded (miss). countDriver adds the
 * identity it was looked up under.
 */
export type RecordedSettle={outcome:'hit'|'mismatch'|'miss';why?:string;identity?:string;source?:'store'|'table';point?:Settled};
/** How a count chose its size: replayed, or calibrated by its probe, with every count it took until one resolved and settled. */
export type CountCalibration={reps:number;warmup:number;empty_brackets:number;settling:SettlingRecord;replay:true;reference?:number}|{reps:number;
  warmup:number;empty_brackets:number;settling:SettlingRecord;target_instructions:number;warmup_floor_instructions:number;probe_operations:number;
  per_operation_instructions:number;counts:CountTaken[];reach_limited?:ReachLimited;unsettled?:Unsettled;recorded?:RecordedSettle};
async function calibrate(take:Sample,name:string):Promise<Probe>{
  // The probe runs cold, one process a size: an empty window, then
  // 1, 16, 256, … operations, until their net is PROBE_RESOLUTION times that
  // empty window, which sizes the count to COUNT_TARGET_INSTRUCTIONS. Its
  // empty window sizes the probe only: a cold process is a different
  // experiment from a count's warmed one, so it never judges a count.
  for(let operations=1;;operations=Math.min(MAX_REPETITIONS,operations*PROBE_GROWTH)){
    const probe=await take(operations,0,'probe-'+operations,1,1,0),floor=probe.empties[0]!,net=probe.works[0]!-floor;
    if(net>0&&net>=PROBE_RESOLUTION*floor){
      const perOperation=net/operations;
      return {operations,perOperation,reps:Math.min(MAX_REPETITIONS,Math.max(1,Math.ceil(COUNT_TARGET_INSTRUCTIONS/perOperation)))};
    }
    if(operations>=MAX_REPETITIONS)throw new CountFailure(`count driver: ${name}'s probe of ${operations} operations netted ${net} instructions, `+
      `under ${PROBE_RESOLUTION} times its empty window's ${floor}`);
  }
}

/** A recorded settle point and where it was read from, for netCount. */
export type Recorded=Settled&{source:'store'|'table'};
export async function netCount(sample:Sample,judging:Judging,replay?:number,name='the counted program',recorded?:Recorded){
  const processes:Record<string,Windows>={};
  let first:Value|undefined;
  const take=async(n:number,warmup:number,arm:string,empties:number,works:number,primes:number,planned?:number)=>{
    const windows=await sample(n,warmup,arm,empties,works,primes,planned);
    assert.ok(windows.empties?.length===empties&&windows.primes?.length===primes&&windows.works?.length===works,
      'count driver: driver counted other windows than it was asked');
    [...windows.primes,...windows.works].forEach(work=>positive(work,'work instructions'));
    windows.empties.forEach(empty=>positive(empty,'empty instructions'));
    assert.equal(windows.value.n,n,'count driver: driver changed the requested work');
    assert.equal(windows.value.warmup,warmup,'count driver: driver changed the requested warmup');
    assert.ok(typeof windows.value.checksum==='string'&&windows.value.checksum.length>0,'count driver: driver named no checksum');
    if(first)assert.equal(windows.value.checksum,first.checksum,'count driver: checksums disagree');
    // Each process keeps its own windows and receipt: an arm is never taken twice.
    assert.ok(!(arm in processes),`count driver: arm ${arm} taken twice`);
    first??=windows.value;processes[arm]=windows;return windows;
  };
  // How the recorded settle point fared, carried by whichever count is accepted.
  let settleMark:RecordedSettle|undefined;
  const accept=(count:Sized,calibration:CountCalibration)=>{
    assert.ok(Number.isFinite(count.value.nsPerOp)&&count.value.nsPerOp>0,'count driver: invalid driver timing');
    if(settleMark&&!('replay' in calibration))calibration={...calibration,recorded:settleMark};
    return {instrument:COUNT_INSTRUMENT,instructions:count.net,drift:count.drift,counted:count.value,calibration,brackets:processes};
  };
  // A count is one process: one warmup, then EMPTY_BRACKETS empty windows,
  // then, for a JIT column, the priming window (PRIME_WINDOWS), then
  // WORK_WINDOWS work windows of the same n operations. The first work window
  // is the count: it covers the same operations as a replay at the same size
  // does, and the empty windows run none, so a stateful row's work covers the
  // same events whichever count it is compared with. The count's noise is only what those empty windows show: their
  // median is subtracted from each work window, and the count resolves once
  // both nets are PROBE_RESOLUTION times their spread, so neither a JIT's
  // threads, a tier-up nor a collection in one of them can move it by more
  // than 1/PROBE_RESOLUTION, whichever order they ran in. A JIT column's
  // second work window then says whether it has settled (Settling).
  const settling=settlingRecord(judging),primes=judging.kind==='jit'?PRIME_WINDOWS:0;
  // The last estimate of an operation's instructions, which plans each
  // count process's CPU bound: the probe's, then each resolved count's own.
  let estimate:number|undefined;
  const counted=async(reps:number,warmup:number,kind:'count'|'recorded'='count')=>
    measured(reps,warmup,await countProcess(take,reps,warmup,primes,estimate,kind));
  if(replay!==undefined){
    // A replay is a native count at its recorded size, warmed by its own
    // repetitions. It cannot grow, and only a net with no work fails it.
    assert.equal(judging.kind,'aot','count driver: a replay is an AOT count');
    const reps=fixedRepetitions(replay,'replay repetitions'),count=await counted(reps,reps);
    if(count.net<=0)throw new CountFailure(`count driver: ${name}'s replay netted no work: ${numbers('its count',count)}`);
    return accept(count,{reps,warmup:reps,empty_brackets:EMPTY_BRACKETS,settling,replay:true});
  }
  // A count that does not resolve is taken again PROBE_GROWTH times larger,
  // until it does or reaches MAX_REPETITIONS; its warmup is never smaller
  // than its repetitions, so an AOT column's warmup is its repetitions. A JIT
  // count that resolves but has not settled is taken again with PROBE_GROWTH
  // times the repetitions and at least PROBE_GROWTH times the warmup: a
  // longer warmup lets a tier-up finish, and a longer window amortizes what
  // no warmup removes, such as a collection the warmup left due, which is
  // steady-state work. It fails by name once its next warmup could not be
  // confirmed within SETTLE_CAP_INSTRUCTIONS. One whose windows agree is a
  // candidate, confirmed by the next count (Settling).
  // A JIT count is sized twice: first from the cold probe, its warmup at
  // least WARMUP_FLOOR_INSTRUCTIONS of the probe's operations, and once it
  // resolves, from its own warm operations, which a cold probe overstates:
  // one whose repetitions or warmup are short of COUNT_TARGET_INSTRUCTIONS or
  // WARMUP_FLOOR_INSTRUCTIONS of them is taken again sized to both, with a
  // tenth to spare (SIZING_SLACK) so that the next count's own estimate does
  // not ask for another. An AOT count is sized by its probe alone.
  const counts:CountTaken[]=[];
  // The limit mark of a count accepted at `warmup` whose operation is `warm`.
  const limitOf=(warmup:number,warm:number)=>{
    const reach=reachOf(warm);
    return reach<HORIZON_OPS?{reach_limited:{warmup,reach,per_operation_instructions:warm,cap_instructions:SETTLE_CAP_INSTRUCTIONS}}:{};
  };
  if(recorded!==undefined&&judging.kind==='jit'){
    // A recorded settle point: one count there, judged in full (above).
    const {warmup,reps}=recorded,point:Settled={warmup,reps,per_operation_instructions:recorded.per_operation_instructions,reach_limited:recorded.reach_limited};
    estimate=point.per_operation_instructions;
    const count=await counted(fixedRepetitions(reps,'recorded repetitions'),positive(warmup,'recorded warmup'),'recorded');
    const taken:CountTaken={reps,warmup,net:count.net,net_2:count.net2,spread:count.spread,recorded:true};
    counts.push(taken);
    const warm=count.net/reps;
    let why:string|undefined;
    if(!resolved(count))why=`its nets ${count.net} and ${count.net2} are under the ${resolution(count)} its resolution needs`;
    else if(!settles(count,taken.reference=await heldTo(judging,count)))
      why=`its work windows drift ${count.drift} against the ${taken.reference} it is held to`;
    else if(warm*SETTLE_TOLERANCE>point.per_operation_instructions*(SETTLE_TOLERANCE+1))
      why=`its operation reads ${warm} instructions, past a tenth over the recorded ${point.per_operation_instructions}`;
    if(why===undefined){
      // Reach-limited, as the full protocol marks it, only at or past this
      // count's own reach, and only where the recorded point was accepted so:
      // a point confirmed short of its reach is never marked, and neither is
      // one whose engine now reaches past it.
      settleMark={outcome:'hit',source:recorded.source,point};
      return accept(count,{reps,warmup,empty_brackets:EMPTY_BRACKETS,settling,target_instructions:COUNT_TARGET_INSTRUCTIONS,
        warmup_floor_instructions:WARMUP_FLOOR_INSTRUCTIONS,probe_operations:0,per_operation_instructions:point.per_operation_instructions,
        counts,...(point.reach_limited&&warmup>=reachOf(warm)?limitOf(warmup,warm):{})});
    }
    settleMark={outcome:'mismatch',why,source:recorded.source,point};
    estimate=undefined;
  }
  const probe=await calibrate(take,name);
  estimate=probe.perOperation;
  const floor=(perOperation:number)=>judging.kind==='jit'?Math.ceil(SIZING_SLACK*WARMUP_FLOOR_INSTRUCTIONS/perOperation):0;
  // A candidate awaits its confirmation: the next count, at
  // its confirmationWarmup and the same repetitions.
  let candidate:{count:Sized;calibration:CountCalibration}|undefined;
  for(let reps=probe.reps,warmup=Math.max(probe.reps,floor(probe.perOperation));;){
    const count=await counted(reps,warmup);
    const taken:CountTaken={reps,warmup,net:count.net,net_2:count.net2,spread:count.spread,...(candidate?{confirming:true as const}:{})};
    counts.push(taken);
    const calibration={reps,warmup,empty_brackets:EMPTY_BRACKETS,settling,target_instructions:COUNT_TARGET_INSTRUCTIONS,
      warmup_floor_instructions:judging.kind==='jit'?WARMUP_FLOOR_INSTRUCTIONS:0,
      probe_operations:probe.operations,per_operation_instructions:probe.perOperation,counts};
    if(candidate){
      // A confirmation accepts its candidate only once its own work windows
      // settle, before it is compared with the candidate, and then only if it
      // does not drop. One that does not resolve, does not settle or drops is
      // judged as a count of its own: a warmer process whose windows still
      // disagree is still tiering, whichever way its operation moved.
      if(judging.kind==='jit'&&resolved(count)&&settles(count,taken.reference=await heldTo(judging,count))&&
        !dropsFrom(candidate.count,count))return accept(candidate.count,candidate.calibration);
      candidate=undefined;
    }
    if(!resolved(count)){
      if(reps>=MAX_REPETITIONS)throw new CountFailure(`count driver: ${name} never resolved: ${numbers('its count',count)}, `+
        `under the ${resolution(count)} its resolution needs`);
      reps=Math.min(MAX_REPETITIONS,reps*PROBE_GROWTH);warmup=Math.max(warmup,reps);continue;
    }
    if(judging.kind==='aot')return accept(count,calibration);
    const warm=count.net/reps;estimate=warm;
    if((reps*warm<COUNT_TARGET_INSTRUCTIONS&&reps<MAX_REPETITIONS)||warmup*warm<WARMUP_FLOOR_INSTRUCTIONS){
      reps=Math.max(reps,Math.min(MAX_REPETITIONS,Math.ceil(SIZING_SLACK*COUNT_TARGET_INSTRUCTIONS/warm)));
      warmup=Math.max(warmup,reps,floor(warm));
      continue;
    }
    const ratio=taken.reference??await heldTo(judging,count);
    taken.reference=ratio;
    const reach=reachOf(warm);
    // A count at its reach short of the horizon is marked reach-limited.
    const limited=limitOf(warmup,warm);
    if(settles(count,ratio)){
      if(warmup>=reach)return accept(count,{...calibration,...limited});
      const {confirming,least}=confirmationWarmup(warmup,warm);
      if(confirming<least){warmup=reach;continue;}
      candidate={count,calibration};warmup=confirming;continue;
    }
    // Grown, it is taken again sixteen times larger at its reach, or past it
    // only by its repetitions, while the cap allows. One that can grow no
    // further is taken again at its reach if it is short of it, and at its
    // reach is accepted marked unsettled: never as settled.
    const larger=Math.min(MAX_REPETITIONS,reps*PROBE_GROWTH),next=Math.max(warmup,reach,larger);
    if(reps<MAX_REPETITIONS&&next*warm<=SETTLE_CAP_INSTRUCTIONS){reps=larger;warmup=next;continue;}
    if(warmup<reach){warmup=reach;continue;}
    return accept(count,{...calibration,...limited,unsettled:{warmup,reach,work_1_per_op:warm,work_2_per_op:count.net2/reps,ratio:count.drift,reference:ratio}});
  }
}

/**
 * CountGuard: a counted process is bounded by the CPU time its planned work
 * needs, never by wall time, which load stretches: event-loop-files' node
 * confirmation was once ended by a 120 s wall bound before its first window.
 * Its process group's CPU budget is GUARD_BASE_SECONDS plus its planned
 * instructions at GUARD_FLOOR_RATE, a rate every column counted runs well
 * above, read from the group's user+sys time every COMMAND_ACTIVITY_POLL_MS
 * (5 s). A process that parks, its CPU time, output and threads still for
 * PARK_SECONDS of wall, is ended too. The gate's command owner (activeCommand) holds both bounds,
 * the process group and the activity it reads.
 */
export const GUARD_BASE_SECONDS=120;
export const GUARD_FLOOR_RATE=500_000_000;
export const PARK_SECONDS=120;
/** The CPU seconds a counted process may use: GUARD_BASE_SECONDS plus its planned instructions at GUARD_FLOOR_RATE. */
export const cpuBound=(planned:number|undefined)=>GUARD_BASE_SECONDS+Math.ceil((planned??0)/GUARD_FLOOR_RATE);
/** How a counted process is run: the gate's command owner, activeCommand. */
export type Supervise=typeof activeCommand;
/** How a counted process's group joins the command's lifetime: registerCommandCloser. */
export type Own=typeof registerCommandCloser;
/**
 * Runs one counted process as a process group of its own under the gate's
 * command owner, bounded by CountGuard: the group's CPU time at
 * cpuBound(planned), and its CPU time standing still, with no output and no
 * busy thread, for PARK_SECONDS. Either bound is the instrument's failure.
 * The group lives no longer than the command: a closer, registered before the
 * group is spawned, aborts it when the command is interrupted (SIGINT,
 * SIGTERM, SIGHUP) or ends, and the command's drain awaits the owner's
 * settling, which follows the group's own empty, before the command exits.
 * The owner kills the group through its own spawn handle at once: an
 * interrupted count is discarded, so a gentler signal would save nothing,
 * and a killed group can spend no more CPU time for a bound to police.
 */
export async function guardedRun(command:readonly string[],cwd:string,env:NodeJS.ProcessEnv,planned:number|undefined,
  supervise:Supervise=activeCommand,own:Own=registerCommandCloser){
  const stop=new AbortController();
  let settled!:()=>void;const drained=new Promise<void>(resolve=>{settled=resolve;});
  const release=own(`counted process ${command[0]}`,{cancel:()=>stop.abort(),close:()=>stop.abort(),closed:()=>drained});
  let result:Awaited<ReturnType<Supervise>>;
  try{result=await supervise(command[0]!,command.slice(1),{cwd,env,signal:stop.signal,pollMs:COMMAND_ACTIVITY_POLL_MS,idleMs:PARK_SECONDS*1000,cpuBudgetSeconds:cpuBound(planned),reportLiveness:false});}
  catch(error){if(stop.signal.aborted)throw new CountFailure('count driver: counted run interrupted before it started');throw error;}
  finally{settled();release();}
  if(stop.signal.aborted)throw new CountFailure('count driver: counted run interrupted: its process group was stopped and has drained');
  if(result.hung!==undefined)throw new CountFailure(`count driver: counted run parked: ${result.hung}`);
  if(result.runaway!==undefined)throw new CountFailure(`count driver: counted run passed its CPU bound: ${result.runaway}`);
  if(result.error!==undefined)throw new CountFailure(`count driver: counted run could not be run: ${result.error.message}`);
  return {command:[...command],cwd,status:result.status,signal:result.signal,stdout:result.stdout,stderr:result.stderr};
}
/**
 * perf's event for one window on `cpu`: the counter of that core's own kind,
 * given the kernel's performance cores (affinity.ts, performanceCpus). A
 * machine whose cores are all the same names none, and its counter is cpu.
 */
export function instructionEvent(cpu:number,window:string,performance:string|undefined):string{
  const pmu=performance===undefined?'cpu':cpuList(performance).includes(cpu)?'cpu_core':'cpu_atom';
  return `${pmu}/instructions,name=${window}/u`;
}
/** A Sample that runs `program` under perf, one process an arm, each in its own folder under `folder`. */
function perfSample(program:string,args:string[],cwd:string,folder:string,cpu:number,environment:NodeJS.ProcessEnv):Sample{
  return async(n,warmup,arm,empties,works,primes,planned)=>{
    const directory=join(folder,arm);mkdirSync(directory,{recursive:true});
    const control=join(directory,'control'),ack=join(directory,'ack'),csv=join(directory,'perf.csv');
    for(const path of [control,ack,csv])rmSync(path,{force:true});
    const made=spawnSync('mkfifo',[control,ack],{env:environment,encoding:'utf8',timeout:120_000});
    assert.equal(made.status,0,'count driver: mkfifo failed: '+(made.error?.message??made.stderr));
    const held=[openSync(control,'r+'),openSync(ack,'r+')];
    try{
      // One instruction event a window, named for it and enabled by name, so
      // perf reports each window's own count.
      const names=windowNames(empties,works,primes===1?1:0);
      assert.equal(names.length,empties+primes+works,'count driver: at most one priming window');
      const env={...environment,NTS_BENCH_COUNT_MODE:'count',NTS_BENCH_COUNT_N:String(n),NTS_BENCH_COUNT_WARMUP:String(warmup),
        NTS_BENCH_COUNT_WINDOWS:names.join(','),NTS_BENCH_COUNT_CONTROL:control,NTS_BENCH_COUNT_ACK:ack};
      const performance=performanceCpus(),events=names.flatMap(window=>['-e',instructionEvent(cpu,window,performance)]);
      const receipt=await guardedRun(['perf','stat','-D','-1','--control',`fifo:${control},${ack}`,
        '-x,','-o',csv,...events,'--','taskset','-c',String(cpu),program,...args],cwd,env,planned);
      if(receipt.status!==0){
        const why=`count driver: counted run failed (status ${receipt.status}${receipt.signal?`, signal ${receipt.signal}`:''}): ${receipt.stderr||receipt.signal}`;
        throw countedRunFailure(receipt,existsSync(csv)?readFileSync(csv,'utf8'):null)==='program'?new CountedProgramFailed(why):new CountFailure(why);
      }
      const line=receipt.stdout.trim().split('\n').at(-1);assert.ok(line,'count driver: driver printed nothing');
      const value=JSON.parse(line) as Value,counts=windowCounts(readFileSync(csv,'utf8'),names);
      return {value,works:counts.slice(empties+primes),primes:counts.slice(empties,empties+primes),empties:counts.slice(0,empties),receipt};
    }finally{held.forEach(closeSync);}
  };
}
/**
 * The row's AOT reference, counted at a JIT count's own warmup and
 * repetitions in the folder its description sits in, under the environment
 * its own count ran with, once a size: a later JIT column of the row at the
 * same size reads the kept ratio. Its failure, even its program's, is the
 * JIT column's instrument failing.
 */
export function aotReference(path:string,cpu:number,launcher:NodeJS.ProcessEnv):Reference{
  const named:unknown=JSON.parse(readFileSync(path,'utf8'));
  assert.ok(plainObject(named)&&typeof named.program==='string'&&typeof named.cwd==='string'&&Array.isArray(named.args)&&
    named.args.every(arg=>typeof arg==='string'),'count driver: invalid AOT reference '+path);
  const program=named.program,args=named.args as string[],folder=dirname(path);
  const sample=perfSample(program,args,named.cwd,folder,cpu,countedEnvironment(launcher,folder));
  // Its last count's operation plans the next one's CPU bound (CountGuard).
  let estimate:number|undefined;
  return async(warmup,reps)=>{
    const kept=join(folder,`ratio-${warmup}-${reps}.json`);
    if(existsSync(kept)){
      const recorded=JSON.parse(readFileSync(kept,'utf8')) as {ratio:number;net:number;reps:number};
      estimate=recorded.net/recorded.reps;return recorded.ratio;
    }
    let count:Sized;
    // Primed as the JIT count it judges is, so both cover the same operations.
    try{count=measured(reps,warmup,await countProcess(sample,reps,warmup,PRIME_WINDOWS,estimate));}
    catch(error){throw new CountFailure(`count driver: the row's AOT reference ${program} could not count: ${error instanceof Error?error.message:String(error)}`);}
    if(!resolved(count))throw new CountFailure(`count driver: the row's AOT reference ${program} did not resolve: ${numbers('its count',count)}, `+
      `under the ${resolution(count)} its resolution needs`);
    durableRecord(kept,{program,warmup,reps,ratio:count.drift,net:count.net,net_2:count.net2,spread:count.spread});
    estimate=count.net/reps;
    return count.drift;
  };
}
/**
 * The settle point a JIT count writes to its store: the warmup, repetitions
 * and operation it was accepted at, when its recorded point was missing or
 * failed and it settled. A hit, a replay, an AOT count and a count marked
 * unsettled write none.
 */
export function settlePointOf(result:{instructions:number;calibration:CountCalibration}):Settled|undefined{
  const {calibration}=result;
  if(!('counts' in calibration)||calibration.settling.kind!=='jit'||calibration.unsettled!==undefined||calibration.recorded?.outcome==='hit')return undefined;
  return {warmup:calibration.warmup,reps:calibration.reps,per_operation_instructions:result.instructions/calibration.reps,
    reach_limited:calibration.reach_limited!==undefined};
}
/**
 * Counts one column. A JIT column that declares its identity (`settle`: its
 * spec, and the host capability its identity observes)
 * looks up its recorded settle point, counts once there when it has one, and
 * writes the point it settled at to its own store when it had none or its
 * recorded one failed (count-settle.ts). An unsettled count writes nothing.
 */
export async function countDriver(options:{program:string;args:string[];cwd:string;folder:string;cpu:number;env:NodeJS.ProcessEnv;
  settling:Settling;replay?:number;settle?:{spec:SettleSpec;host:SettleHost}}){
  const {program,args,cwd,folder,cpu,settling,replay,settle}=options;
  assert.ok(Number.isSafeInteger(cpu)&&cpu>=0&&![4,5].includes(cpu),'count driver: CPU must be outside 4-5');
  mkdirSync(folder,{recursive:true});
  // The counted program's environment is closed (countedEnvironment), whoever
  // calls: an engine flag a caller's shell holds (NODE_OPTIONS, BUN_JSC_*,
  // JAVA_TOOL_OPTIONS) never reaches a count, nor so a settle identity.
  const environment=countedEnvironment(options.env,folder);
  const judging:Judging=settling.kind==='aot'?settling:
    {kind:'jit',reference:settling.reference===null?null:aotReference(settling.reference,cpu,environment)};
  const identity=settle&&settling.kind==='jit'&&replay===undefined?settleIdentity(settle.spec,program,args,cwd,environment,settle.host):undefined;
  const recorded=identity&&recordedSettle(settle!.spec,identity.identity);
  const result=await netCount(perfSample(program,args,cwd,folder,cpu,environment),judging,replay,basename(folder),recorded);
  const {calibration}=result;
  if(identity&&'counts' in calibration){
    calibration.recorded={...(calibration.recorded??{outcome:'miss'}),identity:identity.identity};
    const point=settlePointOf(result);
    if(point)writeSettle(settle!.spec,identity,point);
  }
  durableRecord(join(folder,'net-count.json'),result);return result;
}

runAsCommand(import.meta.url,async()=>{
  const [cpu,folder,word,separator,program,...args]=process.argv.slice(2);
  assert.ok(cpu&&/^\d+$/.test(cpu)&&folder&&separator==='--'&&program,
    'usage: count-driver.ts <cpu> <folder> <aot|jit|jit=reference> -- <program> [args...]');
  try{
    const settling=parseSettling(word);
    const replay=replayRepetitions(process.env[COUNT_REPLAY_REQUEST],program);
    const spec=process.env[SETTLE_SPEC_VARIABLE],settle=spec===undefined?undefined:{spec:parseSettleSpec(spec),host:hostObservations()};
    console.log(JSON.stringify(await countDriver({cpu:Number(cpu),folder,program,args,cwd:process.cwd(),env:hostEnvironment(process.env),settling,replay,settle})));
    return 0;
  }
  catch(error){
    if(error instanceof CountedProgramFailed)throw error;
    console.error(`count instrument failed: ${error instanceof Error?error.stack??error.message:String(error)}`);
    return COUNT_INSTRUMENT_EXIT;
  }
});
