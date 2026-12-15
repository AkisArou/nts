// A command's exit decides its result. Silence can only leave it unmeasured.
import {execFileSync,spawn} from "node:child_process";
import {readFileSync,readdirSync,readlinkSync} from "node:fs";
import {basename} from "node:path";
import {StringDecoder} from "node:string_decoder";
import {CommandLiveness,validateCommandPolicy,type CommandPolicy} from "./command-liveness.ts";
import {hostObservations} from "./host-observations.ts";
import {publishHung,publishRunaway,publishToolingFailure,ToolingInstrumentError} from "./step-result.ts";
import {assertProcessGroupIdentity,ownedProcessGroup,waitForObservedGroupEmpty,type ProcessGroupBirth} from './process-group.ts';
import {PHASE_STOP_GRACE_MS} from './phase-sequence.ts';
import {processStat,readProcessStat,readProcessStats,readTaskStats,unreadableIsAbsent,type ProcessStat} from '../differential/process-stat/main.ts';

export {COMMAND_IDLE_GUARD_MS,COMMAND_CPU_BUDGET_SECONDS,COMMAND_STARTUP_BOUND_MS} from "./command-liveness.ts";
export const COMMAND_ACTIVITY_POLL_MS=5000;
/** One case's compile: its command's own CPU, not its children's. Far above any
 * healthy case, since the compile-time tripwire guards modules that are only
 * slow; past it the case timed out, which is its recorded outcome. */
export const COMPILE_CPU_BOUND_SECONDS=10*60;
let ticksPerSecond:number|undefined;
function clockTicks(){
  if(ticksPerSecond!==undefined)return ticksPerSecond;
  const value=Number(execFileSync("getconf",["CLK_TCK"],{encoding:"utf8"}));
  if(!Number.isSafeInteger(value)||value<1)throw new Error("invalid process CPU clock frequency");
  return ticksPerSecond=value;
}

/** Activity's recorded shape: exactly these fields, whatever else a record carries. */
export const processActivityOf=({parent,group,session,cpu,own,started,busy}:ProcessStat)=>({parent,group,session,cpu,own,started,busy});
export function processActivity(text:string){return processActivityOf(processStat(text));}
/** Whether any thread of `pid` is busy: a process's own state is only its main thread's. */
export function threadsBusy(pid:number):boolean {
  let tids:number[];
  try{tids=readdirSync(`/proc/${pid}/task`).map(Number);}catch{return false;}
  // Best effort: an unreadable or malformed thread says nothing about busyness.
  for(const stat of readTaskStats(pid,tids,unreadableIsAbsent).values())if(stat.busy)return true;
  return false;
}
function processAt(pid:number) {
  const record=readProcessStat(pid);return record&&processActivityOf(record);
}

const INACTIVITY_SNAPSHOT_MS=200;
const INACTIVITY_SNAPSHOT_FDS=64;
type UnavailableDiagnostic={unavailable:string};

function diagnosticRead<T>(read:()=>T):T|UnavailableDiagnostic{
  try{return read();}catch(error){return {unavailable:String(error)};}
}

type DescriptorSnapshot={entries:{fd:string;target:string|UnavailableDiagnostic}[];omitted:number;scanIncomplete?:true};
/** Procfs lists an entry whose process or descriptor is going away with an
 * unknown type, and a typed listing (fs.Dir) resolves that type with an lstat
 * that then fails the whole listing. Snapshots list names only. */
function procNames(directory:string):string[]{return readdirSync(directory);}

/** The cap keeps the lowest descriptors, stdio and the runtime's own first,
 * as procfs lists them; a name listing is not in descriptor order. */
function descriptorSnapshot(directory:string,expired:()=>boolean):DescriptorSnapshot{
  const entries:DescriptorSnapshot['entries']=[];
  const names=procNames(directory).sort((a,b)=>Number(a)-Number(b)),omitted=Math.max(0,names.length-INACTIVITY_SNAPSHOT_FDS);
  for(const name of names.slice(0,INACTIVITY_SNAPSHOT_FDS)){
    if(expired())return {entries,omitted,scanIncomplete:true};
    entries.push({fd:name,target:diagnosticRead(()=>readlinkSync(`${directory}/${name}`))});
  }
  return {entries,omitted};
}

const PROCESS_WAIT_ATTEMPTS=3;
/** One status read: the main thread's State and its context-switch counts. */
export type ProcessWaitMark={state:string;voluntary:number;nonvoluntary:number};
export type ProcessWaitRead={before:ProcessWaitMark;wchan:string;after:ProcessWaitMark};
export type ProcessWait={state:string;wchan:string}|{unavailable:string;reads:ProcessWaitRead[]};

function waitMark(status:string):ProcessWaitMark{
  const field=(name:string)=>{
    const value=new RegExp(`^${name}:[ \t]*(.+)$`,'m').exec(status)?.[1];
    if(!value)throw Error(`missing ${name} in status`);
    return value;
  };
  const count=(name:string)=>{
    const value=Number(field(name));
    if(!Number.isSafeInteger(value)||value<0)throw Error(`invalid ${name} in status`);
    return value;
  };
  return {state:field('State'),voluntary:count('voluntary_ctxt_switches'),nonvoluntary:count('nonvoluntary_ctxt_switches')};
}
const sameMark=(a:ProcessWaitMark,b:ProcessWaitMark)=>
  a.state===b.state&&a.voluntary===b.voluntary&&a.nonvoluntary===b.nonvoluntary;

/** A process's state and wait channel at one instant. procfs gives them in
 * separate files, so the process can move between the reads: woken, it pairs
 * a sleep with wchan '0' (the kernel's answer while a task runs); stopped and
 * resumed, it pairs a sleep with do_signal_stop. The status read's context-
 * switch counts order the reads: a task cannot sleep, stop, wake or run
 * without one. Accept a read only when State and both counts are unchanged
 * across it and the wchan agrees with the state: running ⇔ '0', any other
 * state ⇔ a kernel symbol.
 * Known limit: inside __schedule, from deactivate_task to the context switch
 * (under the run-queue lock, with interrupts off), the task is off its queue
 * but its switch is not yet counted, so a wchan read there unwinds the
 * previous switch-out's stack. It can pair a non-running state with that
 * earlier symbol: a well-formed pair, never a sleep with '0'. That is
 * tolerated because wchan is diagnostic text that no caller parses. */
export function processWait(read:(file:'status'|'wchan')=>string,expired:()=>boolean):ProcessWait{
  const reads:ProcessWaitRead[]=[];
  for(let attempt=0;attempt<PROCESS_WAIT_ATTEMPTS&&!(attempt>0&&expired());attempt++){
    const before=waitMark(read('status'));
    const wchan=read('wchan').trim();
    const after=waitMark(read('status'));
    if(sameMark(before,after)&&before.state.startsWith('R')===(wchan==='0'))return {state:before.state,wchan};
    reads.push({before,wchan,after});
  }
  return {unavailable:`no paired read settled (${reads.length} attempted)`,reads};
}

/** The procfs reader processWait takes for a live process. */
export function processWaitReader(pid:number):(file:'status'|'wchan')=>string{
  return file=>readFileSync(`/proc/${pid}/${file}`,'utf8');
}

/** The procfs reads one inactivity snapshot makes, so a test can script each
 * fault. `stat` answers undefined only once the entry is gone and throws any
 * other fault; `survey` reads an unrelated process, whose unreadable record is
 * absent. `pids` lists the processes procfs names. */
export type InactivityProcfs={
  stat(pid:number):ProcessStat|undefined;
  survey(pid:number):ProcessStat|undefined;
  pids():Iterable<number>;
  wait(pid:number,expired:()=>boolean):ProcessWait;
  fds(pid:number,expired:()=>boolean):DescriptorSnapshot;
  cgroup(pid:number):string|undefined;
};

function processCgroup(pid:number):string|undefined{
  return /^0::(\/.*)$/m.exec(readFileSync(`/proc/${pid}/cgroup`,'utf8'))?.[1];
}

export const liveInactivityProcfs:InactivityProcfs={
  stat:pid=>readProcessStat(pid),
  survey:pid=>readProcessStat(pid,undefined,unreadableIsAbsent),
  pids:()=>procNames('/proc').filter(name=>/^\d+$/.test(name)).map(Number),
  wait:(pid,expired)=>processWait(processWaitReader(pid),expired),
  fds:(pid,expired)=>descriptorSnapshot(`/proc/${pid}/fd`,expired),
  cgroup:processCgroup,
};

/** A systemd scope may retain a helper that opened a new session. Observe
 * only an explicitly named launch scope that the owned leader has entered. */
function commandScope(pid:number,command:string,args:readonly string[],procfs:InactivityProcfs):string|undefined{
  if(basename(command)!=='systemd-run'||!args.includes('--scope'))return;
  const unitOption=args.indexOf('--unit');
  const argument=args.find(value=>value.startsWith('--unit='))?.slice('--unit='.length)
    ??(unitOption<0?undefined:args[unitOption+1]);
  if(!argument||!/^[a-zA-Z0-9_.:@-]+$/.test(argument))return;
  const unit=argument.endsWith('.scope')?argument:argument+'.scope';
  const scope=diagnosticRead(()=>procfs.cgroup(pid));
  return typeof scope==='string'&&scope.endsWith('/'+unit)?scope:undefined;
}

/** Evidence only. Read procfs links without opening their targets. A process
 * must still have the sampled birth at the end of its snapshot. Each stage
 * records its own fault beside what it captured: `processes` is always a list,
 * and `unavailable` names the first stage that could not be read. */
export function inactivitySnapshot(birth:ProcessGroupBirth,command:string,args:readonly string[],now:()=>number,
  procfs:InactivityProcfs=liveInactivityProcfs):string{
  const processes:unknown[]=[];
  let unavailable:string|undefined,scope:string|undefined,incomplete=false;
  const fault=(stage:string,error:unknown)=>{unavailable??=`${stage}: ${String(error)}`;};
  const report=()=>JSON.stringify({leader:birth.pid,...(scope===undefined?{}:{scope}),processes,
    ...(incomplete||expired()?{scanIncomplete:true}:{}),
    ...(unavailable!==undefined?{unavailable}:!processes.length?{unavailable:'no live owned process was readable'}:{})});
  // A clock fault ends the capture at once, as an expired deadline would.
  let deadline=Number.NaN;
  const expired=()=>{
    if(Number.isNaN(deadline))return true;
    try{return now()>=deadline;}catch(error){fault('clock unreadable during capture',error);deadline=Number.NaN;return true;}
  };
  try{deadline=now()+INACTIVITY_SNAPSHOT_MS;}catch(error){fault('clock unreadable before capture',error);return report();}
  const expected={started:birth.started,group:birth.pid,session:birth.pid};
  // The fence: a group whose identity changed is another command's, so
  // nothing captured under it is this command's evidence.
  const changed=(stage:string,current:ProcessStat|undefined)=>{
    const refused=diagnosticRead(()=>assertProcessGroupIdentity(birth.pid,expected,current));
    if(!refused)return false;
    processes.length=0;scope=undefined;unavailable=`command group changed ${stage}: ${refused.unavailable}`;
    return true;
  };
  const leader=diagnosticRead(()=>procfs.stat(birth.pid));
  if(leader&&'unavailable' in leader){
    fault('leader stat unreadable before capture',leader.unavailable);
    processes.push({pid:birth.pid,disposition:'stat unreadable before capture',unavailable:leader.unavailable});
  }else if(changed('before capture',leader))return report();
  else if(!leader)processes.push({pid:birth.pid,disposition:'departed before capture'});
  else if(!leader.live)processes.push({pid:birth.pid,comm:leader.comm,state:leader.state,disposition:'exited before capture'});
  const live=leader&&!('unavailable' in leader)&&leader.live?leader:undefined;
  if(live)scope=commandScope(birth.pid,command,args,procfs);
  const belongs=(pid:number,stat:ProcessStat)=>stat.started>=birth.started&&(
    stat.session===birth.pid||scope!==undefined&&diagnosticRead(()=>{
      const path=procfs.cgroup(pid);
      return path===scope||path?.startsWith(scope+'/')===true;
    })===true);
  const capture=(pid:number,observed:ProcessStat)=>{
    const wait=diagnosticRead(()=>procfs.wait(pid,expired));
    // Neither listing starts once the deadline has passed.
    const fds=expired()?{unavailable:'deadline expired before the descriptor listing'}:diagnosticRead(()=>procfs.fds(pid,expired));
    const current=diagnosticRead(()=>procfs.stat(pid));
    if(!current)processes.push({pid,disposition:'departed during capture'});
    else if('unavailable' in current)processes.push({pid,disposition:'stat unreadable during capture',...current});
    else if(current.started!==observed.started)processes.push({pid,disposition:'birth changed during capture'});
    else if(!current.live)processes.push({pid,comm:current.comm,state:current.state,disposition:'exited during capture'});
    else if(!belongs(pid,current))processes.push({pid,disposition:'ownership changed during capture'});
    else processes.push({pid,comm:observed.comm,...('unavailable' in wait?{wait}:wait),fds});
  };
  if(live&&!expired()&&belongs(birth.pid,live))capture(birth.pid,live);
  try{
    if(!expired())for(const pid of procfs.pids()){
      if(expired())break;
      if(pid===birth.pid)continue;
      const observed=procfs.survey(pid);
      if(observed?.live&&belongs(pid,observed))capture(pid,observed);
    }
  }catch(error){incomplete=true;fault('process listing failed during capture',error);}
  const closing=diagnosticRead(()=>procfs.stat(birth.pid));
  if(closing&&'unavailable' in closing)fault('leader stat unreadable after capture',closing.unavailable);
  else changed('during capture',closing);
  return report();
}
/** Read-only identity and counters; a rooted observer gains no signal owner. */
export function commandProcessIdentity(pid:number){return processAt(pid);}
export function commandCpuFrequency():number{return clockTicks();}
type ProcessActivity=ReturnType<typeof processActivity>;
function activitySnapshot(owned:ReadonlySet<number>,roots:ReadonlySet<number>=new Set()):ReadonlyMap<number,ProcessActivity> {
  const pids=readdirSync('/proc').filter(name=>/^\d+$/.test(name)).map(Number);
  const records=readProcessStats(pids,undefined,(pid,error)=>{
    // Unrelated unreadable processes cannot invalidate this command's
    // observer. A missing directly owned observation remains a failure.
    if(owned.has(pid)||roots.has(pid))throw error;
  });
  const selected=new Map<number,ProcessActivity>();
  for(const [pid,record] of records){
    let ancestor=pid;const visited=new Set<number>();
    while(!roots.has(ancestor)&&records.has(ancestor)&&!visited.has(ancestor)){
      visited.add(ancestor);ancestor=records.get(ancestor)!.parent;
    }
    if(owned.has(record.session)||roots.has(ancestor))selected.set(pid,{...processActivityOf(record),busy:record.busy||threadsBusy(pid)});
  }
  return selected;
}

export type ActivityWatch={group:number;started:number;scope?:'descendants';parent?:number;pollMs:number;sample:(cpu:number,own:number,busy:boolean,processOwn:{pid:number;cpu:number})=>void;broken:(error:unknown)=>void};
/** One snapshot per tick for every live command; activity stays group-local. */
export class CommandActivitySampler {
  private readonly watches=new Set<ActivityWatch>();
  private timer:ReturnType<typeof setInterval>|undefined;
  private period:number|undefined;
  private readonly snapshot:typeof activitySnapshot;
  constructor(snapshot=activitySnapshot){this.snapshot=snapshot;}
  watch(watch:ActivityWatch):()=>void {
    if(!Number.isFinite(watch.pollMs)||watch.pollMs<=0)throw new Error("command activity interval must be positive");
    this.watches.add(watch);this.schedule();
    return ()=>{this.watches.delete(watch);this.schedule();};
  }
  private schedule():void {
    const period=this.watches.size?Math.min(...[...this.watches].map(watch=>watch.pollMs)):undefined;
    if(period===this.period)return;
    if(this.timer)clearInterval(this.timer);
    this.period=period;
    this.timer=period===undefined?undefined:setInterval(()=>this.sample(),period);
  }
  sample():void {
    const watches=[...this.watches];
    if(!watches.length)return;
    let records:ReadonlyMap<number,ProcessActivity>;
    try{records=this.snapshot(new Set(watches.filter(watch=>!watch.scope).map(watch=>watch.group)),new Set(watches.filter(watch=>watch.scope==='descendants').map(watch=>watch.group)));}
    catch(error){for(const watch of watches)watch.broken(error);return;}
    const roots=new Set(watches.filter(watch=>watch.scope==='descendants').map(watch=>watch.group));
    type Total={cpu:number;busy:boolean;mostOwn:{pid:number;cpu:number}};
    const sessions=new Map<number,Total>(),trees=new Map<number,Total>();
    const add=(map:Map<number,Total>,key:number,pid:number,record:ProcessActivity)=>{
      const total=map.get(key)??{cpu:0,busy:false,mostOwn:{pid:key,cpu:0}};
      total.cpu+=record.cpu;total.busy ||= record.busy;
      if(record.own>total.mostOwn.cpu)total.mostOwn={pid,cpu:record.own};map.set(key,total);
    };
    for(const [pid,record] of records){
      add(sessions,record.session,pid,record);
      let ancestor=pid;const seen=new Set<number>();
      while(records.has(ancestor)&&!seen.has(ancestor)){
        seen.add(ancestor);if(roots.has(ancestor))add(trees,ancestor,pid,record);
        ancestor=records.get(ancestor)!.parent;
      }
    }
    for(const watch of watches){
      if(!this.watches.has(watch))continue;
      try{
        const leader=records.get(watch.group);
        if(leader&&(leader.started!==watch.started||(!watch.scope&&(leader.group!==watch.group||leader.session!==watch.group))
            ||watch.parent!==undefined&&leader.parent!==watch.parent))throw new Error("command process-group identity changed");
        const total=(watch.scope==='descendants'?trees:sessions).get(watch.group);
        watch.sample(total?.cpu??0,leader?.own??0,total?.busy??false,total?.mostOwn??{pid:watch.group,cpu:0});
      }catch(error){watch.broken(error);}
    }
  }
}
const activitySampler=new CommandActivitySampler();

/** One complete observation capability; fixtures never merge with a live one. */
export type CommandObservations={now:()=>number;frequency:number;initialCpu:(pid:number)=>number;entryReady:()=>boolean;watch:(watch:ActivityWatch)=>()=>void};
export type BoundedEntry={startupMs:number;ready:()=>boolean;stepStartup?:()=>string};
function validateBoundedEntry(value:BoundedEntry|undefined):void{
  if(value!==undefined&&(typeof value.ready!=='function'||!Number.isFinite(value.startupMs)||value.startupMs<=0||
    (value.stepStartup!==undefined&&typeof value.stepStartup!=='function')))throw Error('bounded entry capability is incomplete');
}
export function liveCommandObservations(env:NodeJS.ProcessEnv,boundedEntry?:BoundedEntry):CommandObservations{
  validateBoundedEntry(boundedEntry);
  const host=hostObservations(env);
  return {now:()=>host.now(),frequency:clockTicks(),entryReady:()=>boundedEntry===undefined||boundedEntry.ready(),initialCpu:pid=>processAt(pid)?.cpu??0,watch:watch=>activitySampler.watch(watch)};
}

export type ActiveResult={stdoutRaw?:Buffer;stderrRaw?:Buffer;status:number|null;signal:NodeJS.Signals|null;out:string;stdout:string;stderr:string;error?:Error;hung?:string;runaway?:string;timeout?:string;elapsedMs:number;sampledAtBound?:{pid:number;cpu_s:number}};
type CommandStop={kind:'hung'|'runaway'|'timeout';reason:string;sampledAtBound?:ActiveResult['sampledAtBound']};

/** A bound holds when its signal was sent while the leader still lived and
 * the leader exited from that signal. A send that only cleans up the group
 * supplies no evidence about the leader's exit. */
export function heldCommandStop(decided:CommandStop|undefined,sent:ReadonlySet<NodeJS.Signals>,{status,signal}:Pick<ActiveResult,'status'|'signal'>):CommandStop|undefined{
  return status===null&&signal!==null&&sent.has(signal)?decided:undefined;
}

// `ownCpuSeconds` bounds the command's own CPU, its threads and not its
// children: a case's compile. `eachProcessCpuSeconds` applies the same kind of
// bound independently to every process in a build session (a driver can wait
// while its linker spends CPU). Past it the command is stopped and `timeout` says
// so; nothing is published, because a timeout is the case's outcome, not a hold.
export type ActiveOptions={cwd:string;env:NodeJS.ProcessEnv;input?:string;signal?:AbortSignal;idleMs?:number;pollMs?:number;cpuBudgetSeconds?:number;ownCpuSeconds?:number;eachProcessCpuSeconds?:number;budgetOwner?:CommandPolicy['budgetOwner'];maxBuffer?:number;maxCombinedBuffer?:number;captureBytes?:boolean;observations?:CommandObservations;boundedEntry?:BoundedEntry;
  reportLiveness?:false;drainOnBound?:true;
  onActivity?:(event:{cpu:number;elapsedMs:number;pid:number})=>void};

/** Own one process group while retaining the caller's cgroup and resource caps.
 * Group identity comes from spawn, never from a process search. /proc is read
 * only for activity; termination addresses that one directly owned group.
 */
export function activeCommand(command:string,args:readonly string[],options:ActiveOptions):Promise<ActiveResult>{
  return new Promise((resolve,reject)=>{
    options.signal?.throwIfAborted();
    const stepStartup=options.boundedEntry?.stepStartup;
    const policy:CommandPolicy={...options,startupMs:options.boundedEntry?.startupMs,
      startupOwner:stepStartup===undefined?undefined:'enclosing-step'};
    validateCommandPolicy(policy);
    if(options.maxBuffer!==undefined&&(!Number.isSafeInteger(options.maxBuffer)||options.maxBuffer<1))throw new Error("command capture budget must be a positive integer");
    if(options.maxCombinedBuffer!==undefined&&(!Number.isSafeInteger(options.maxCombinedBuffer)||options.maxCombinedBuffer<1))throw new Error("combined command capture budget must be a positive integer");
    let observations:CommandObservations,liveness:CommandLiveness;
    try{
      validateBoundedEntry(options.boundedEntry);
      observations=options.observations===undefined?liveCommandObservations(options.env,options.boundedEntry):options.observations;
      if(!observations||typeof observations.now!=='function'||typeof observations.watch!=='function'||typeof observations.initialCpu!=='function'||typeof observations.entryReady!=='function')throw Error('command observation capability is incomplete');
      liveness=new CommandLiveness(command,policy,observations.now(),observations.frequency);
    }catch(error){const failure=new ToolingInstrumentError("tooling-setup",`cannot observe command CPU time: ${String(error)}`);publishToolingFailure(failure,options.env);reject(failure);return;}
    const child=spawn(command,args,{cwd:options.cwd,env:options.env,detached:true,stdio:[options.input===undefined?"ignore":"pipe","pipe","pipe"]});
    const stdoutPipe=child.stdout!,stderrPipe=child.stderr!;
    let out="",stdout="",stderr="",error:Error|undefined,instrument:ToolingInstrumentError|undefined;
    let cancelActivity=()=>{},group:ReturnType<typeof ownedProcessGroup>;
    let decided:CommandStop|undefined,held:CommandStop|undefined,leaderDrainAt:number|undefined;
    const sentToLiveLeader=new Set<NodeJS.Signals>();
    let drainTimer:ReturnType<typeof setTimeout>|undefined;
    const sendStop=(signal:NodeJS.Signals)=>{
      if(!group?.signal(signal))return false;
      sentToLiveLeader.add(signal);
      return true;
    };
    const closePipes=()=>{
      child.stdin?.destroy();stdoutPipe.destroy();stderrPipe.destroy();
    };
    const broken=(cause:unknown)=>{
      if(instrument)return;
      instrument=cause instanceof ToolingInstrumentError?cause:new ToolingInstrumentError("tooling-setup",`cannot observe activity for ${command}: ${String(cause)}`);
      publishToolingFailure(instrument,options.env);
      cancelActivity();
      try{group?.signal('SIGKILL');}catch(error){instrument=new ToolingInstrumentError("tooling-cleanup",`${instrument.message}; ${String(error)}`);publishToolingFailure(instrument,options.env);}
      closePipes();
    };
    const raw:{out:Buffer[];err:Buffer[]}|undefined=options.captureBytes?{out:[],err:[]}:undefined;
    let stdoutBytes=0,stderrBytes=0;
    const stdoutDecoder=new StringDecoder("utf8"),stderrDecoder=new StringDecoder("utf8");
    const output=(part:Buffer,standard:boolean)=>{
      try{
        const now=observations.now();liveness.output(now);
        if(leaderDrainAt!==undefined)leaderDrainAt=now;
        const retained=standard?(stdoutBytes+=part.length):(stderrBytes+=part.length);
        if(options.maxBuffer!==undefined&&retained>options.maxBuffer)throw new Error(`command ${standard?"stdout":"stderr"} exceeded its ${options.maxBuffer} byte capture budget`);
        if(options.maxCombinedBuffer!==undefined&&stdoutBytes+stderrBytes>options.maxCombinedBuffer)throw new Error(`command output exceeded its ${options.maxCombinedBuffer} byte capture budget`);
        if(raw)(standard?raw.out:raw.err).push(Buffer.from(part));
        const text=(standard?stdoutDecoder:stderrDecoder).write(part);
        if(standard)stdout+=text;else stderr+=text;
        out+=text;
        if(part.length)options.onActivity?.({cpu:liveness.cpu,elapsedMs:liveness.elapsed(now),pid:child.pid!});
      }catch(error){broken(error);}
    };
    stdoutPipe.on("data",part=>output(part,true));
    stderrPipe.on("data",part=>output(part,false));
    // A child can exit before reading the question. Keep its actual exit.
    child.stdin?.on("error",caught=>{
      if(!['EPIPE','ECONNRESET','ERR_STREAM_DESTROYED'].includes((caught as NodeJS.ErrnoException).code??''))broken(caught);
    });
    child.on("error",caught=>{error=caught;});
    const finishGroup=()=>{
      clearTimeout(drainTimer);
      try{group?.signal('SIGKILL');}catch(cause){
        instrument=new ToolingInstrumentError("tooling-cleanup",`cannot finish command group for ${command}: ${String(cause)}`);
        publishToolingFailure(instrument,options.env);
      }
    };
    const abort=()=>{
      cancelActivity();finishGroup();closePipes();
    };
    // Inherited pipes can keep close pending after the leader exits. Finish
    // its owned group on exit, then retain close for draining captured output.
    child.on("exit",(status,signal)=>{
      finishGroup();
      if(instrument)return;
      try{
        leaderDrainAt=observations.now();
        held=heldCommandStop(decided,sentToLiveLeader,{status,signal});
        if(held?.kind==='hung'&&options.reportLiveness!==false)publishHung(held.reason,options.env);
        if(held?.kind==='runaway'&&options.reportLiveness!==false)publishRunaway(held.reason,options.env);
        if(held&&signal==='SIGKILL')closePipes();
      }catch(cause){broken(cause);}
    });
    child.on("close",(status,signal)=>{
      options.signal?.removeEventListener('abort',abort);
      cancelActivity();
      finishGroup();
      // The cancellation owner can release resources used by the command
      // only after its whole group has drained, including redirected pipes.
      if(options.signal&&group)void waitForObservedGroupEmpty(group.observation).then(()=>complete(status,signal)).catch(reject);
      else complete(status,signal);
    });
    const complete=(status:number|null,signal:NodeJS.Signals|null)=>{
      const stdoutTail=stdoutDecoder.end(),stderrTail=stderrDecoder.end();
      stdout+=stdoutTail;stderr+=stderrTail;out+=stdoutTail+stderrTail;
      let elapsedMs=0;
      try{elapsedMs=liveness.elapsed(observations.now());}catch(error){
        instrument=new ToolingInstrumentError("tooling-setup",`cannot observe activity for ${command}: ${String(error)}`);
        publishToolingFailure(instrument,options.env);
      }
      if(instrument)reject(instrument);
      else resolve({status,signal,out,stdout,stderr,error,
        hung:held?.kind==='hung'?held.reason:undefined,runaway:held?.kind==='runaway'?held.reason:undefined,
        timeout:held?.kind==='timeout'?held.reason:undefined,elapsedMs,...(held?.sampledAtBound?{sampledAtBound:held.sampledAtBound}:{}),
        ...(raw?{stdoutRaw:Buffer.concat(raw.out),stderrRaw:Buffer.concat(raw.err)}:{})});
    };
    if(!child.pid)return; // spawn's error/close events retain their ordinary meaning.
    try{
      // Capture birth identity synchronously, before the event loop can reap a
      // fast child. Descendants can retain this group after its leader exits.
      group=ownedProcessGroup(child);
      if(!group)throw new Error("spawned command has no owned process group");
      liveness.baseline(observations.initialCpu(child.pid));
      cancelActivity=observations.watch({group:child.pid,started:group.started,pollMs:options.pollMs??COMMAND_ACTIVITY_POLL_MS,broken,sample:(measured,own,busy,processOwn)=>{
        try{
          const now=observations.now(),previous=liveness.cpu;
          if(leaderDrainAt!==undefined){
            // An escaped helper can retain the capture pipes after the owned
            // group has been finished. This bounds the output drain.
            if(now-leaderDrainAt>=liveness.idle)
              broken(new ToolingInstrumentError('tooling-cleanup',`command ${command} exited but its output pipes did not drain within ${liveness.idle} ms of inactivity`));
            return;
          }
          if(decided)return;
          const decision=liveness.sample({now,cpu:measured,own,busy,processOwn,entered:observations.entryReady()});
          if(decision){
            if(decision.kind==='startup'){broken(new ToolingInstrumentError('tooling-setup',decision.reason));return;}
            if(decision.kind==='startup-delay'){
              process.stderr.write(`${decision.reason}: ${stepStartup?.()??command}\n`);
              return;
            }
            const sampledAtBound=decision.kind==='timeout'
              ?(options.eachProcessCpuSeconds===undefined
                ?{pid:child.pid!,cpu_s:own/observations.frequency}
                :{pid:processOwn.pid,cpu_s:processOwn.cpu/observations.frequency})
              :undefined;
            const reason=decision.kind==='hung'
              ?decision.reason+'; command inactivity snapshot: '+inactivitySnapshot(group!.observation,command,args,observations.now)
              :decision.reason;
            decided={kind:decision.kind,reason,sampledAtBound};
            if(options.drainOnBound){
              // The waited-child recorder handles TERM and publishes before
              // exiting. Keep the existing group kill as a drain fallback.
              if(!sendStop('SIGTERM'))return;
              drainTimer=setTimeout(()=>{try{sendStop('SIGKILL');}catch(cause){broken(cause);}},PHASE_STOP_GRACE_MS);
            }else sendStop('SIGKILL');
            return;
          }
          if(previous!==liveness.cpu)options.onActivity?.({cpu:liveness.cpu,elapsedMs:liveness.elapsed(now),pid:child.pid!});
        }catch(error){broken(error);}
      }});
      options.signal?.addEventListener('abort',abort,{once:true});
      if(options.signal?.aborted){abort();return;}
      child.stdin?.end(options.input);
    }catch(error){broken(error);}
  });
}

/** An incomplete command is never a compiler, oracle or runtime observation. */
export class CommandNotMeasuredError extends Error {
  readonly kind:"hung"|"runaway";
  readonly result:ActiveResult;
  constructor(result:ActiveResult){
    const reason=result.runaway??result.hung;
    if(!reason)throw new Error("command completed without a liveness failure");
    super(reason);this.name="CommandNotMeasuredError";
    this.kind=result.runaway?"runaway":"hung";this.result=result;
  }
}
