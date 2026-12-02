// Test infrastructure only. A test's transient unit starts through the user
// manager's owner (user-manager.ts), so a manager that never answered is the
// UserManagerError the tooling runner holds a file for, never an assertion
// about systemd-run's exit status. What the unit's payload did stays the
// test's to judge.
import {spawnSync,type SpawnOptions,type SpawnSyncOptionsWithStringEncoding} from 'node:child_process';
import {startTransientUnit,transientUnit,userManager,type TransientUnitResult,type UserManagerCommand,type UserManagerPhase,type UserManagerResult} from './user-manager.ts';
import {TEST_HANG_MS,testProcessResult} from './test-wait.ts';
import {testEnvironment} from './test-environment.ts';
import {oomRank,oomScoreProperty,priorityOf,rankOfSlice} from './ranks.ts';
import {commandAfterPrefixes} from './shell-commands.ts';

function rankedTestUnit(args:readonly string[]):readonly string[]{
  const {at}=commandAfterPrefixes(['systemd-run',...args]);
  const separator=args.indexOf('--');
  const options=args.slice(0,separator<0?at-1:Math.min(separator,at-1));
  // A scope keeps the client's process. The manager forks a service and
  // needs the destination rank, or the launcher's rank when none was named.
  if(options.includes('--scope'))return args;
  const atSlice=options.findLastIndex(arg=>arg==='--slice'||arg.startsWith('--slice='));
  const slice=atSlice<0?undefined:options[atSlice]==='--slice'?options[atSlice+1]:options[atSlice]!.slice('--slice='.length);
  const rank=slice===undefined?undefined:rankOfSlice(slice.endsWith('.slice')?slice:slice+'.slice');
  return [`--property=${oomScoreProperty(rank??oomRank(priorityOf()))}`,...args];
}

/** Capture the manager's answer, including when the test only needs its status. */
export function testUserManager(command:UserManagerCommand,args:readonly string[],
  options:{env?:NodeJS.ProcessEnv;phase?:UserManagerPhase;once?:boolean}={}):UserManagerResult{
  const {env=testEnvironment(),phase=args[0]==='stop'||args[0]==='kill'?'tooling-cleanup':'tooling-setup',once}=options;
  return userManager(command,args,{phase,timeoutMs:TEST_HANG_MS,once},(file,argv,spawnOptions)=>
    testProcessResult(spawnSync(file,argv,{...spawnOptions,env}),[file,...argv].join(' ')));
}

/** `systemd-run --user args`, waited for under the shared test hang guard. */
export function spawnTestUnit(args:readonly string[],options:Omit<SpawnSyncOptionsWithStringEncoding,'encoding'|'timeout'>={},
  what=['systemd-run',...args.filter(arg=>arg.startsWith('--unit=')).slice(0,1)].join(' ')):TransientUnitResult{
  return transientUnit(rankedTestUnit(args),{...options,env:options.env??testEnvironment(),timeout:TEST_HANG_MS},
    (command,argv,spawnOptions)=>testProcessResult(spawnSync(command,argv,spawnOptions),what));
}

/** `systemd-run --user args` as a child whose output the test reads as it
 * comes; `ended` rejects with the manager's fault, or settles with the result. */
export function startTestUnit(args:readonly string[],options:Omit<SpawnOptions,'stdio'>&{stdin?:'pipe'}={}):
  ReturnType<typeof startTransientUnit>&{stopped():string|undefined}{
  const {child,ended:result}=startTransientUnit(rankedTestUnit(args),{...options,env:options.env??testEnvironment()});
  let terminal:TransientUnitResult|undefined,fault:unknown;
  const ended=result.then(answer=>{
    if(answer.error)throw answer.error;
    terminal=answer;
    return answer;
  });
  void ended.catch(error=>{fault=error;});
  const stopped=()=>{
    if(fault!==undefined)throw fault;
    if(terminal)return terminal.stderr.trim()||terminal.stdout.trim()||`unit exited ${terminal.status??terminal.signal}`;
    return undefined;
  };
  return {child,ended,stopped};
}
