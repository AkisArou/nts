// One definition of --count for native and host columns. A replay uses the
// recorded work size, with the same warmup and empty subtraction.
import assert from 'node:assert/strict';
import {spawn,spawnSync} from 'node:child_process';
import {closeSync,existsSync,mkdirSync,openSync,readFileSync,rmSync} from 'node:fs';
import {basename,join} from 'node:path';
import {durableRecord} from '../gate/durable-record.ts';
import {FIXED_AMBIENT,hostEnvironment} from '../gate/host-environment.ts';
import {runAsCommand} from '../differential/command-entry/main.ts';

export const COUNT_INSTRUMENT='instruction-calibrated-empty-subtracted-v1';
// Count enough work to amortize residual counter resolution, without making
// the chosen work depend on machine load. The existing driver bound remains.
export const COUNT_TARGET_INSTRUCTIONS=100_000_000;
const MAX_REPETITIONS=50_000_000;
/** Private request from the native-count launcher to the executable's count owner. */
export const COUNT_REPLAY_REQUEST='NTS_BENCH_COUNT_REPS';
// A probe resolves when its net is at least this many empty brackets: node's
// empty bracket moved by up to about 1.5 times itself between processes, so a
// resolved probe's estimate is off by a bounded share, not by its sign.
export const PROBE_RESOLUTION=10;
const PROBE_GROWTH=16;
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
type Bracket={instructions:number;value:Value;receipt?:unknown};
type Sample=(n:number,warmup:number,arm:string)=>Promise<Bracket>;
/** The counter itself could not measure this column: an instrument failure,
 * not an outcome of the counted program. */
export class CountFailure extends Error{}
function positive(value:number,what:string):number{
  assert.ok(Number.isSafeInteger(value)&&value>0,'count driver: invalid '+what);return value;
}
const COUNTER_EVENT=/^(?:cpu_(?:core|atom)\/instructions\/u|instructions:u)$/;
export function instructionCount(csv:string):number{
  const counters=csv.split('\n').map(line=>line.split(',').map(field=>field.trim()))
    .filter(fields=>COUNTER_EVENT.test(fields[2]??'')&&fields[0]!=='<not counted>');
  assert.ok(counters.length===1&&/^\d+$/.test(counters[0]![0]!)&&Number(counters[0]![4])>=99,'count driver: instructions must run on one pinned PMU');
  return positive(Number(counters[0]![0]),'raw instructions');
}
/**
 * Whose failure a counted run's nonzero status is. The run is
 * `timeout ... perf stat ... -- taskset -c N program`, and only a status perf
 * passed through from a program it counted is the program's own outcome.
 * Every other one is the instrument's or the host's, and holds: timeout's
 * expiry (124) or its failure to run a command (125-127); a wrapper ended by
 * a signal; a SIGKILL (137), which a program never sends itself, so the
 * kernel's OOM killer or timeout's -k sent it; and a perf that wrote no
 * counter line, which never ran the program to its end (an event it could
 * not open, a busy counter, a usage error). perf writes its counter line,
 * `<not counted>` included, whenever the program it ran has ended.
 */
export function countedRunFailure(receipt:{status:number|null;signal:NodeJS.Signals|null},csv:string|null):'program'|'instrument'{
  if(receipt.signal!==null||receipt.status===null)return 'instrument';
  if(receipt.status>=124&&receipt.status<=127||receipt.status===128+9)return 'instrument';
  const ran=csv?.split('\n').some(line=>COUNTER_EVENT.test(line.split(',')[2]?.trim()??''))??false;
  return ran?'program':'instrument';
}
export function fixedRepetitions(value:unknown,what:string):number{
  assert.ok(typeof value==='number'&&Number.isSafeInteger(value)&&value>0&&value<=MAX_REPETITIONS,
    'count driver: '+what+' must be a whole number from 1 to '+MAX_REPETITIONS);
  return value;
}

export function replayRepetitions(raw:string|undefined,program:string):number|undefined{
  if(raw===undefined)return undefined;
  const request:unknown=JSON.parse(raw);
  assert.ok(request!==null&&typeof request==='object'&&!Array.isArray(request),'count driver: invalid replay request');
  const entries=Object.entries(request);
  assert.ok(entries.length>0,'count driver: empty replay request');
  const reps=new Map(entries.map(([name,value])=>{
    assert.match(name,/^[A-Za-z0-9][A-Za-z0-9_.-]*\.nts(?:llvm)?$/,'count driver: invalid replay executable '+name);
    return [name,fixedRepetitions(value,name+' repetitions')];
  }));
  return reps.get(basename(program));
}

async function calibrate(take:Sample){
  // An empty bracket is not empty: a JIT's own threads run inside it, and
  // what they add moves between processes by as much as the bracket itself.
  // The probe grows until its net clears that floor PROBE_RESOLUTION times
  // over, so its noise moves the per-operation estimate by a bounded share
  // and never makes it nonpositive.
  const probeEmpty=await take(0,0,'probe-empty'),floor=probeEmpty.instructions;
  let probeOperations=1,probeNet=0;
  for(;;){
    const probe=await take(probeOperations,0,'probe-'+probeOperations);
    probeNet=probe.instructions-floor;
    if(probeNet>0&&probeNet>=PROBE_RESOLUTION*floor)break;
    if(probeOperations>=MAX_REPETITIONS)throw new CountFailure(`count driver: a probe of ${probeOperations} operations netted ${probeNet} instructions, `+
      `under ${PROBE_RESOLUTION} times its empty bracket's ${floor}`);
    probeOperations=Math.min(MAX_REPETITIONS,probeOperations*PROBE_GROWTH);
  }
  const perOperation=probeNet/probeOperations;
  const reps=Math.min(MAX_REPETITIONS,Math.max(1,Math.ceil(COUNT_TARGET_INSTRUCTIONS/perOperation)));
  return {reps,warmup:reps,target_instructions:COUNT_TARGET_INSTRUCTIONS,probe_operations:probeOperations,per_operation_instructions:perOperation};
}

export async function netCount(sample:Sample,replay?:number){
  const brackets:Record<string,Bracket>={};
  const take=async(n:number,warmup:number,arm:string)=>{
    const row=await sample(n,warmup,arm);positive(row.instructions,'raw instructions');
    assert.equal(row.value.n,n,'count driver: driver changed the requested work');
    assert.equal(row.value.warmup,warmup,'count driver: driver changed the requested warmup');
    assert.ok(typeof row.value.checksum==='string'&&row.value.checksum.length>0,'count driver: driver named no checksum');
    const empty=brackets['probe-empty']??brackets['empty'];
    if(empty)assert.equal(row.value.checksum,empty.value.checksum,'count driver: checksums disagree');
    brackets[arm]=row;return row;
  };
  const calibration=replay===undefined?await calibrate(take):{
    reps:fixedRepetitions(replay,'replay repetitions'),warmup:replay,replay:true
  };
  const {reps}=calibration;
  // Replay takes both brackets at the original warmup, so a stateful row
  // covers the same events as the count it is compared against.
  const empty=await take(0,reps,'empty'),work=await take(reps,reps,'work');
  const instructions=positive(work.instructions-empty.instructions,'empty-subtracted instructions');
  assert.ok(Number.isFinite(work.value.nsPerOp)&&work.value.nsPerOp>0,'count driver: invalid driver timing');
  return {instrument:COUNT_INSTRUMENT,instructions,counted:work.value,calibration,brackets};
}

function capture(command:string[],cwd:string,env:NodeJS.ProcessEnv){
  return new Promise<{command:string[];cwd:string;status:number|null;signal:NodeJS.Signals|null;stdout:string;stderr:string}>((resolve,reject)=>{
    const child=spawn(command[0]!,command.slice(1),{cwd,env,stdio:['ignore','pipe','pipe']});
    let stdout='',stderr='';child.stdout.on('data',part=>{stdout+=part;});child.stderr.on('data',part=>{stderr+=part;});
    child.once('error',reject);child.once('close',(status,signal)=>resolve({command,cwd,status,signal,stdout,stderr}));
  });
}
export async function countDriver(options:{program:string;args:string[];cwd:string;folder:string;cpu:number;env:NodeJS.ProcessEnv;replay?:number}){
  const {program,args,cwd,folder,cpu,replay}=options;
  assert.ok(Number.isSafeInteger(cpu)&&cpu>=0&&![4,5].includes(cpu),'count driver: CPU must be outside 4-5');
  mkdirSync(folder,{recursive:true});
  const environment={...options.env};delete environment.NTS_BENCH_STARTUP;
  for(const name of Object.keys(environment))if(name.startsWith('NTS_BENCH_COUNT_'))delete environment[name];
  const result=await netCount(async(n,warmup,arm)=>{
    const directory=join(folder,arm);mkdirSync(directory,{recursive:true});
    const control=join(directory,'control'),ack=join(directory,'ack'),csv=join(directory,'perf.csv');
    for(const path of [control,ack,csv])rmSync(path,{force:true});
    const made=spawnSync('mkfifo',[control,ack],{env:environment,encoding:'utf8',timeout:120_000});
    assert.equal(made.status,0,'count driver: mkfifo failed: '+(made.error?.message??made.stderr));
    const held=[openSync(control,'r+'),openSync(ack,'r+')];
    try{
      const env={...environment,NTS_BENCH_COUNT_MODE:'count',NTS_BENCH_COUNT_N:String(n),NTS_BENCH_COUNT_WARMUP:String(warmup),
        NTS_BENCH_COUNT_CONTROL:control,NTS_BENCH_COUNT_ACK:ack};
      const event=cpu<16?'cpu_core/instructions/u':'instructions:u';
      const receipt=await capture(['timeout','-k','5','120','perf','stat','-D','-1','--control',`fifo:${control},${ack}`,'-x,','-o',csv,
        '-e',event,'--','taskset','-c',String(cpu),program,...args],cwd,env);
      if(receipt.status!==0){
        const why=`count driver: counted run failed (status ${receipt.status}${receipt.signal?`, signal ${receipt.signal}`:''}): ${receipt.stderr||receipt.signal}`;
        throw countedRunFailure(receipt,existsSync(csv)?readFileSync(csv,'utf8'):null)==='program'?new CountedProgramFailed(why):new CountFailure(why);
      }
      const line=receipt.stdout.trim().split('\n').at(-1);assert.ok(line,'count driver: driver printed nothing');
      const value=JSON.parse(line) as Value;
      return {instructions:instructionCount(readFileSync(csv,'utf8')),value,receipt};
    }finally{held.forEach(closeSync);}
  },replay);
  durableRecord(join(folder,'net-count.json'),result);return result;
}

runAsCommand(import.meta.url,async()=>{
  const [cpu,folder,separator,program,...args]=process.argv.slice(2);
  assert.ok(cpu&&/^\d+$/.test(cpu)&&folder&&separator==='--'&&program,'usage: count-driver.ts <cpu> <folder> -- <program> [args...]');
  const env=countedEnvironment(process.env,folder);
  try{
    const replay=replayRepetitions(process.env[COUNT_REPLAY_REQUEST],program);
    console.log(JSON.stringify(await countDriver({cpu:Number(cpu),folder,program,args,cwd:process.cwd(),env,replay})));
    return 0;
  }
  catch(error){
    if(error instanceof CountedProgramFailed)throw error;
    console.error(`count instrument failed: ${error instanceof Error?error.stack??error.message:String(error)}`);
    return COUNT_INSTRUMENT_EXIT;
  }
});
