// Test infrastructure only. A test's transient unit starts through the user
// manager's owner (user-manager.ts), so a manager that never answered is the
// UserManagerError the tooling runner holds a file for, never an assertion
// about systemd-run's exit status. What the unit's payload did stays the
// test's to judge.
import {spawnSync,type SpawnOptions} from 'node:child_process';
import {randomUUID} from 'node:crypto';
import {getPriority} from 'node:os';
import {readFileSync} from 'node:fs';
import {fileURLToPath} from 'node:url';
import {setTimeout as poll} from 'node:timers/promises';
import {runAsCommand} from '../differential/command-entry/main.ts';
import {startTransientUnit,userManager,userManagerExit,UserBusUnreachableError,UserManagerError,UserManagerSignalError,type TransientUnitResult,type UserManagerCommand,type UserManagerPhase,type UserManagerResult} from './user-manager.ts';
import {spawnTest} from './test-wait.ts';
import {testEnvironment} from './test-environment.ts';
import {oomRank,oomScoreProperty,priorityOf,rankOfSlice} from './ranks.ts';
import {commandAfterPrefixes} from './shell-commands.ts';
import {fixtureLauncherCpu,fixtureUnitNow,fixtureUnitObservation,TestUnitBudget,TEST_UNIT_CPU_SECONDS,type UnitState} from './test-unit-guard.ts';
import {requireOwnUnit,requirePlacement} from './scopes/bound-slice.ts';
import {temporaryScopeBinding} from './run-temporary-receipt.ts';

function unitOptions(args:readonly string[]):readonly string[]{
  const {at}=commandAfterPrefixes(['systemd-run',...args]);
  const separator=args.indexOf('--');
  return args.slice(0,separator<0?at-1:Math.min(separator,at-1));
}

/** The slice a unit's `--slice` names, as a unit name. */
function unitSlice(options:readonly string[]):string|undefined{
  const atSlice=options.findLastIndex(arg=>arg==='--slice'||arg.startsWith('--slice='));
  const slice=atSlice<0?undefined:options[atSlice]==='--slice'?options[atSlice+1]:options[atSlice]!.slice('--slice='.length);
  return slice===undefined||slice.endsWith('.slice')?slice:slice+'.slice';
}

function rankedTestUnit(args:readonly string[],options:readonly string[],niceReason?:string):readonly string[]{
  const priority=testUnitPriority(options,undefined,niceReason);
  // A scope keeps the client's process. The manager forks a service and
  // needs the destination rank, or the launcher's rank when none was named.
  if(options.includes('--scope'))return args;
  const slice=unitSlice(options);
  const rank=slice===undefined?undefined:rankOfSlice(slice);
  return [`--property=${oomScoreProperty(rank??oomRank(priorityOf()))}`,...priority,...args];
}

/**
 * A fixture service runs at the priority of the test that starts it, unless
 * its options name a `Nice` of their own and the caller supplies a reason.
 * The manager would otherwise fork it at its own default. Nice governs
 * competition within a CPU group. An explicit nested CPUWeight can also
 * activate cgroup scheduling below the run slice (#1552). In the shared
 * group observed in #1522, Nice=19 beside the landing's nice-0 files made
 * inner.test.ts's 0.2 s stop take past 20 s. A scope keeps the client's
 * process and its priority.
 */
export function testUnitPriority(options:readonly string[],own?:number,niceReason?:string):readonly string[]{
  const explicit=options.some((arg,at)=>/^(?:--property=|-p=?)Nice=/.test(arg)
    || (arg.startsWith('Nice=')&&(options[at-1]==='-p'||options[at-1]==='--property')));
  if(explicit&&!niceReason?.trim())throw Error('fixture unit with an explicit Nice property requires a niceReason');
  if(explicit||options.includes('--scope'))return [];
  return [`--property=Nice=${own??getPriority()}`];
}

/** Capture the manager's answer, including when the test only needs its status. */
export function testUserManager(command:UserManagerCommand,args:readonly string[],
  options:{env?:NodeJS.ProcessEnv;phase?:UserManagerPhase;once?:boolean}={}):UserManagerResult{
  const {env=testEnvironment(),phase=args[0]==='stop'||args[0]==='kill'?'tooling-cleanup':'tooling-setup',once}=options;
  return userManager(command,args,{phase,once},(file,argv)=>
    spawnTest(file,argv,{env,encoding:'utf8'},[file,...argv].join(' ')));
}

/** The empty slice that keeps a fixture unit loaded for its accounting
 * (retainAccounting), by the unit's Description. */
export const accountingHolder=(owner:string):string=>'ntsfixturecpu'+owner.slice(-36).replaceAll('-','')+'.slice';
type UnitAllowance={seconds:number;reason:string};
type UnitOptions={cpuAllowance?:UnitAllowance;maxBuffer?:number;niceReason?:string};
type UnitLaunch={unit:string;owner:string;callingUnit:string;holder:string;waits:boolean;noBlock:boolean;args:readonly string[];cpuSeconds:number};
function unitLaunch(args:readonly string[],allowance:UnitAllowance|undefined,niceReason:string|undefined,env:NodeJS.ProcessEnv):UnitLaunch{
  const options=unitOptions(args),scope=options.includes('--scope');
  if(options.some(arg=>/^(?:--property=|-p=?)?RuntimeMax(?:Sec|USec)=/.test(arg)))
    throw Error('test units use the shared CPU and inactivity guard instead of a RuntimeMaxSec property');
  const at=options.findIndex(arg=>arg==='--unit'||arg.startsWith('--unit='));
  const name=at<0?undefined:options[at]==='--unit'?options[at+1]:options[at]!.slice('--unit='.length);
  if(!name||!/^[a-zA-Z0-9_:.-]+$/.test(name))throw Error('test fixture unit needs an explicit name');
  if(allowance&&!allowance.reason.trim())throw Error(`fixture unit ${name} needs a reason for its CPU allowance`);
  const cpuSeconds=allowance?.seconds??TEST_UNIT_CPU_SECONDS;
  if(!Number.isFinite(cpuSeconds)||cpuSeconds<=0)throw Error(`fixture unit ${name} needs a positive CPU allowance`);
  const suffix=scope?'.scope':'.service';
  const unit=name.endsWith(suffix)?name:name+suffix;
  const rankedArgs=rankedTestUnit(args,options,niceReason);
  const owner='nts test fixture '+randomUUID();
  const callingUnit=requireOwnUnit(),slice=unitSlice(options);
  // A missing slice the unit names would be created implicitly and outlive the test.
  if(slice!==undefined)requirePlacement(slice,'join');
  const holder=accountingHolder(owner);
  const waits=scope||options.includes('--wait')||options.includes('--pipe');
  // Waiting for the launch client is separate from the unit's lifetime.
  // The manager stops the fixture even if the caller and its client die.
  const ownership=temporaryScopeBinding(unit,callingUnit,{slice,env});
  return {unit,owner,callingUnit,holder,waits,noBlock:options.includes('--no-block'),
    args:[`--description=${owner}`,...ownership,...rankedArgs],cpuSeconds};
}

type TerminalCpu={kind:'accounted';cpuUsec:number}|{kind:'CPUUsageNSec-unavailable'};
type ServiceExit={result:string;code:number;status:number};
type TerminalUnit={activeState:string;subState:string;invocation:string;cpu:TerminalCpu;service?:ServiceExit};
type ManagerState=UnitState&{owner:string;subState:string;jobPending:boolean;invocation?:string;cpu?:TerminalCpu;service?:ServiceExit};
function managerState(unit:string,env:NodeJS.ProcessEnv):ManagerState{
  const shown=testUserManager('systemctl',['show',unit,'--all','-p','LoadState','-p','ActiveState','-p','SubState','-p','Job','-p','ControlGroup',
    '-p','Description','-p','InvocationID','-p','CPUUsageNSec','-p','Result','-p','ExecMainCode','-p','ExecMainStatus'],{env});
  if(shown.status!==0)throw Error(shown.stderr.trim()||userManagerExit(shown));
  const field=(name:string)=>{
    const value=shown.stdout.split('\n').find(row=>row.startsWith(name+'='));
    if(value===undefined)throw Error(`manager lacks ${name} for ${unit}`);
    return value.slice(name.length+1);
  };
  const invocation=/^InvocationID=([a-f0-9]{32})$/m.exec(shown.stdout)?.[1];
  // systemctl --all prints the manager's UINT64_MAX sentinel as [not set].
  const cpuText=/^CPUUsageNSec=(.+)$/m.exec(shown.stdout)?.[1];
  const cpuNs=cpuText&&/^\d+$/.test(cpuText)?Number(cpuText):NaN;
  const cpu:TerminalCpu|undefined=cpuText==='[not set]'?{kind:'CPUUsageNSec-unavailable'}:
    Number.isSafeInteger(cpuNs)?{kind:'accounted',cpuUsec:cpuNs/1000}:undefined;
  const result=/^Result=(.+)$/m.exec(shown.stdout)?.[1];
  const code=/^ExecMainCode=(\d+)$/m.exec(shown.stdout)?.[1];
  const status=/^ExecMainStatus=(\d+)$/m.exec(shown.stdout)?.[1];
  return {loadState:field('LoadState'),activeState:field('ActiveState'),group:field('ControlGroup'),
    owner:field('Description'),subState:field('SubState'),jobPending:field('Job')!=='',
    ...(invocation&&!/^0+$/.test(invocation)?{invocation}:{}),
    ...(result&&code&&status?{service:{result,code:Number(code),status:Number(status)}}:{}),
    ...(cpu?{cpu}:{})};
}

function checkedManager(command:UserManagerCommand,args:readonly string[],env:NodeJS.ProcessEnv,once=false):void{
  const ran=testUserManager(command,args,{env,once});
  if(ran.status!==0||ran.error)throw Error(ran.stderr.trim()||userManagerExit(ran));
}

// An ordering dependency keeps the exact unit loaded after its cgroup goes
// away. The empty slice only retains accounting and never hosts the fixture.
function retainAccounting({unit,holder,callingUnit}:UnitLaunch,env:NodeJS.ProcessEnv):()=>void{
  const release=()=>checkedManager('systemctl',['stop',holder],env);
  try{
    checkedManager('busctl',['call','org.freedesktop.systemd1','/org/freedesktop/systemd1','org.freedesktop.systemd1.Manager',
      'StartTransientUnit','ssa(sv)a(sa(sv))',holder,'fail','4',
      'After','as','2',callingUnit,unit,'BindsTo','as','1',callingUnit,
      'CollectMode','s','inactive-or-failed','StopWhenUnneeded','b','false','0'],env,true);
    checkedManager('systemctl',['start',holder],env);
  }catch(error){
    const what=`fixture unit ${unit}: retaining CPU accounting`;
    const primary=error instanceof UserManagerError?error.within(what):Error(`${what}: ${String(error)}`,{cause:error});
    throw cleanupError(primary,`releasing ${holder}`,()=>{
      if(managerState(holder,env).loadState==='loaded')release();
    });
  }
  return release;
}

type LauncherActivity={pending:boolean;pid?:number;output:number;tooMuchOutput:boolean;answer?:TransientUnitResult;failure?:unknown};
type MonitorOptions={handOff?:boolean;entered?:()=>void;reportUnavailable?:boolean};
async function monitorUnit(launch:UnitLaunch,env:NodeJS.ProcessEnv,activity:()=>LauncherActivity,
  launcherClosed:Promise<void>,now:()=>number,{handOff,entered,reportUnavailable}:MonitorOptions={}):Promise<TerminalUnit|undefined>{
  const {unit,owner,cpuSeconds}=launch,manager=()=>managerState(unit,env);
  const budget=new TestUnitBudget(cpuSeconds,now());
  const wake=new AbortController();
  void launcherClosed.then(()=>wake.abort());
  let observed:ReturnType<typeof fixtureUnitObservation>,launcherCpu=0,invocation:string|undefined;
  try{
    for(;;){
      const state=activity();
      if(state.failure!==undefined)throw state.failure;
      if(state.tooMuchOutput)throw Error('output exceeded its capture limit');
      const work=observed?.sample();
      let queuedStart=false;
      if(!observed||!work||!state.pending){
        if(handOff&&!state.pending&&state.answer?.status===0)return;
        const status=manager();
        if(status.owner===owner){
          if(invocation&&invocation!==status.invocation)throw Error('owned invocation changed before accounting completed');
          if(!invocation&&status.invocation){invocation=status.invocation;entered?.();}
          if(!observed&&status.group)observed=fixtureUnitObservation(unit,status.group,manager);
          // A no-block launch can be accepted while its start job is still
          // waiting and systemd has allocated neither an invocation nor a cgroup.
          queuedStart=launch.noBlock&&status.activeState==='inactive'&&status.jobPending&&!invocation;
          const terminal=status.activeState==='inactive'||status.activeState==='failed'||status.subState==='exited';
          if(terminal&&!state.pending&&!queuedStart){
            if(!invocation||!status.cpu)throw Error('terminal CPUUsageNSec is unavailable for the owned invocation');
            switch(status.cpu.kind){
              case 'accounted': {
                const reason=budget.cpuLimit(status.cpu.cpuUsec);
                if(reason)throw Error(reason);
                break;
              }
              case 'CPUUsageNSec-unavailable':
                if(!reportUnavailable)throw Error('terminal CPUUsageNSec is unavailable for the owned invocation');
                break;
              default: status.cpu satisfies never;
            }
            // Waiting callers judge the service exit. A start-only caller
            // joins the accounting observation through its completion promise.
            const service=launch.waits?status.service:undefined;
            return {activeState:status.activeState,subState:status.subState,invocation,cpu:status.cpu,...(service?{service}:{})};
          }
        }else if(invocation||(!state.pending&&launch.waits&&state.answer?.status===0)){
          throw Error('terminal CPUUsageNSec lacks the owned invocation');
        }else if(!state.pending&&state.answer?.status!==0){
          return; // the retained unit was never launched
        }
      }
      let launchProgress=false;
      if(!observed&&state.pending){
        const launcher=fixtureLauncherCpu(state.pid);
        launchProgress=launcher.runnable||launcher.cpu>launcherCpu;
        launcherCpu=launcher.cpu;
      }
      const reason=budget.sample(now(),state.output,work,launchProgress);
      if(reason)throw Error(observed&&!work?`cgroup departed before accounting completed; ${reason}`:
        observed?reason:queuedStart?`start job did not enter its cgroup; ${reason}`:`launcher did not enter its cgroup; ${reason}`);
      if(state.pending){
        try{await poll(observed?1000:200,undefined,{signal:wake.signal});}
        catch(error){if(!wake.signal.aborted)throw error;}
      }else await poll(200,undefined,{ref:launch.waits||launch.noBlock});
    }
  }catch(error){
    if(error instanceof UserManagerError)throw error.within(`fixture unit ${unit}`);
    throw Error(`fixture unit ${unit}: ${error instanceof Error?error.message:String(error)}`,{cause:error});
  }
}

function stopOwnedUnit({unit,owner}:UnitLaunch,env:NodeJS.ProcessEnv):void{
  if(managerState(unit,env).owner===owner)checkedManager('systemctl',['stop',unit],env);
}

function cleanupError(primary:unknown,what:string,cleanup:()=>void):unknown{
  try{cleanup();return primary;}
  catch(error){
    if(primary===undefined)return Error(`${what}: ${String(error)}`,{cause:error});
    const message=`${String(primary)}; ${what}: ${String(error)}`;
    return primary instanceof UserManagerError
      ?primary.within(`${what} also failed (${String(error)})`)
      :new AggregateError([primary,error],message);
  }
}

type SyncOptions=UnitOptions&{env?:NodeJS.ProcessEnv;cwd?:string|URL;now?:()=>number};
type ObservedUnit=TransientUnitResult&{terminal?:TerminalUnit};
type SpawnedUnit=ObservedUnit&{completion?:Promise<TerminalUnit>};
type UnitReply={result:Omit<ObservedUnit,'error'>&{error?:string}}|{failure:string;phase?:UserManagerPhase;managerSignal?:boolean};
const COMMAND=fileURLToPath(import.meta.url);

/** Synchronous fixtures use a private supervisor. A successful --no-block
 * launch also exposes completion after its terminal observation and cleanup. */
export function spawnTestUnit(args:readonly string[],options:SyncOptions={},what?:string):SpawnedUnit{
  const {env=testEnvironment(),cwd,maxBuffer=2**20,cpuAllowance,niceReason,now=fixtureUnitNow}=options;
  const launch=unitLaunch(args,cpuAllowance,niceReason,env);
  const release=retainAccounting(launch,env);
  let handedOff=false,primary:unknown;
  try{
    const ran=spawnSync(process.execPath,[COMMAND],{env,cwd,encoding:'utf8',
      input:JSON.stringify({launch,maxBuffer,env}),maxBuffer:12*maxBuffer+65536});
    if(ran.error||ran.status!==0)throw Error(`fixture unit ${launch.unit} supervisor${what?` (${what})`:''}: ${userManagerExit(ran)}\n${ran.stderr}`);
    const reply=JSON.parse(ran.stdout) as UnitReply;
    if('failure' in reply){
      if(reply.phase)throw reply.managerSignal?new UserManagerSignalError(reply.phase,reply.failure):new UserBusUnreachableError(reply.phase,reply.failure);
      throw Error(reply.failure);
    }
    const {error,...fields}=reply.result;
    const result={...fields,...(error?{error:Error(error)}:{})};
    if(!launch.waits&&result.status===0){
      handedOff=true;
      const state=()=>({pending:false,output:0,tooMuchOutput:false,answer:result});
      const completion=monitorUnit(launch,env,state,Promise.resolve(),now,{reportUnavailable:launch.noBlock})
        .then(outcome=>{
          if(!outcome)throw Error(`fixture unit ${launch.unit}: missing terminal state after launch`);
          return outcome;
        })
        .then(outcome=>{release();return outcome;},failure=>{
          const stopped=cleanupError(failure,`stopping ${launch.unit}`,()=>stopOwnedUnit(launch,env));
          throw cleanupError(stopped,`releasing ${launch.holder}`,release);
        });
      if(launch.noBlock){
        // The caller can still be waiting on readiness when the monitor fails.
        // Observe the rejection now and let the caller join the original promise.
        void completion.catch(()=>{});
        return {...result,completion};
      }
    }
    return result;
  }catch(error){primary=error;throw error;}
  finally{
    if(!handedOff){
      const failure=cleanupError(primary,`releasing ${launch.holder}`,release);
      if(failure!==undefined&&failure!==primary)throw failure;
    }
  }
}

type StartOptions=Omit<SpawnOptions,'stdio'>&UnitOptions&{stdin?:'pipe'};
type StartedUnit=Omit<ReturnType<typeof startTransientUnit>,'ended'>&{ended:Promise<ObservedUnit>;holder:string;stopped():string|undefined};
/** `systemd-run --user args` as a child whose output the test reads as it
 * comes; `ended` rejects with the manager's fault, or settles with the result. */
export function startTestUnit(args:readonly string[],options:StartOptions={},now=fixtureUnitNow):StartedUnit{
  const {cpuAllowance,niceReason,...spawnOptions}=options;
  return startGuardedUnit(unitLaunch(args,cpuAllowance,niceReason,spawnOptions.env??testEnvironment()),spawnOptions,now);
}

function startGuardedUnit(launch:UnitLaunch,options:Omit<StartOptions,'cpuAllowance'|'niceReason'>,now:()=>number,outerAccounting=false):StartedUnit{
  const {maxBuffer,env=testEnvironment(),...spawnOptions}=options;
  const release=outerAccounting?()=>{}:retainAccounting(launch,env);
  let client:ReturnType<typeof startTransientUnit>;
  try{client=startTransientUnit(launch.args,{...spawnOptions,env});}
  catch(error){throw cleanupError(error,`releasing ${launch.holder}`,release);}
  const {child,ended:result}=client;
  let pending=true,stdout=0,stderr=0;
  child.stdout.on('data',(text:string)=>{stdout+=Buffer.byteLength(text);});
  child.stderr.on('data',(text:string)=>{stderr+=Buffer.byteLength(text);});
  let answer:TransientUnitResult|undefined,launchFailure:unknown,terminal:TransientUnitResult|undefined,fault:unknown;
  const closed=result.then(value=>{answer=value;},error=>{launchFailure=error;}).finally(()=>{pending=false;});
  const activity=()=>({pending,...(child.pid===undefined?{}:{pid:child.pid}),output:stdout+stderr,
    tooMuchOutput:maxBuffer!==undefined&&Math.max(stdout,stderr)>maxBuffer,
    ...(answer?{answer}:{}),...(launchFailure===undefined?{}:{failure:launchFailure})});
  const guard=(async()=>{
    let primary:unknown,entered=false;
    try{
      const observed=await monitorUnit(launch,env,activity,closed,now,{handOff:outerAccounting&&!launch.waits,entered:()=>{entered=true;}});
      const ended=await result;
      return ended.status!==0&&observed?.service?{...ended,terminal:observed}:ended;
    }catch(error){
      primary=error;
      if(entered)primary=cleanupError(primary,`stopping ${launch.unit}`,()=>stopOwnedUnit(launch,env));
      const needsJoin=pending;
      if(pending){
        primary=cleanupError(primary,`terminating the launcher for ${launch.unit}`,()=>{
          // Until scope entry this is just our systemd-run client. No unit
          // may exist to stop, and only the direct child owns these pipes.
          try{if(child.exitCode===null&&child.signalCode===null)child.kill('SIGKILL');}
          finally{child.stdin?.destroy();child.stdout.destroy();child.stderr.destroy();}
        });
        await closed;
      }
      if(!entered||needsJoin){
        // A start request can have reached the manager before the client died.
        primary=cleanupError(primary,`stopping ${launch.unit} after launcher exit`,()=>stopOwnedUnit(launch,env));
      }
      throw primary;
    }finally{
      const failure=cleanupError(primary,`releasing ${launch.holder}`,release);
      if(failure!==undefined&&failure!==primary)throw failure;
    }
  })();
  void guard.catch(error=>{fault=error;});
  const ended=(launch.waits||outerAccounting?guard:Promise.race([result,guard])).then(value=>{
    if(value.error&&!outerAccounting)throw value.error;
    terminal=value;return value;
  });
  void ended.catch(error=>{fault=error;});
  const stopped=()=>{
    if(fault!==undefined)throw fault;
    if(terminal)return terminal.stderr.trim()||terminal.stdout.trim()||`unit exited ${terminal.status??terminal.signal}`;
    return undefined;
  };
  return {child,ended,stopped,holder:launch.holder};
}

runAsCommand(import.meta.url,async()=>{
  const {launch,maxBuffer,env}=JSON.parse(readFileSync(0,'utf8')) as
    {launch:UnitLaunch;maxBuffer:number;env:NodeJS.ProcessEnv};
  let reply:UnitReply;
  try{
    const {error,...result}=await startGuardedUnit(launch,{env,maxBuffer},fixtureUnitNow,true).ended;
    reply={result:{...result,...(error?{error:error.message}:{})}};
  }catch(error){
    reply={failure:error instanceof Error?error.message:String(error),...(error instanceof UserManagerError?
      {phase:error.phase,managerSignal:error instanceof UserManagerSignalError}:{})};
  }
  process.stdout.write(JSON.stringify(reply));
  return 0;
});
