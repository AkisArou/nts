// The one owner of a call to the systemd user manager (systemctl --user,
// busctl --user, and systemd-run --user's transient units). A manager
// unreachable over its bus, or a call ended by a signal, is machine state (a
// UserManagerError, instrument kind user-manager); a manager that answers and
// refuses is evidence against the caller, a failure. sd-bus reports its
// transport errnos only as its clients' text, so this owner, and nothing
// downstream of it, reads those lines.
import {execFile,spawn as spawnChild,spawnSync,type ChildProcessByStdio,type SpawnOptions,type SpawnSyncOptionsWithStringEncoding,type SpawnSyncReturns} from 'node:child_process';
import type {Readable,Writable} from 'node:stream';
import {setTimeout as delay} from 'node:timers/promises';
import {isAbsolute,join} from 'node:path';
import {Worker} from 'node:worker_threads';
import {UserBusUnreachableError,UserManagerSignalError,type UserManagerPhase} from '../differential/command-entry/host-state.ts';
import {hostObservations} from './host-observations.ts';
import type {ManagerEndpoint,ManagerReply,ManagerRequest,SliceState} from './user-manager-peer.ts';
import type {PeerReply,PeerRequest} from './user-manager-peer-worker.ts';
export {UserBusUnreachableError,UserManagerSignalError,UserManagerError,type UserManagerPhase} from '../differential/command-entry/host-state.ts';

export const USER_MANAGER_PROBE_MS=30_000;

function peerEndpoint(env:NodeJS.ProcessEnv):ManagerEndpoint{
  // The private connection receives the manager's unfiltered broadcasts.
  // Canonical gate callers already supply their session bus, where only
  // messages routed to this connection can precede its answer.
  for(const entry of (env.DBUS_SESSION_BUS_ADDRESS??'').split(';')){
    const match=/^unix:(?:[^,]*,)*(path|abstract)=([^,]+)/.exec(entry);
    if(match){
      const address=decodeURIComponent(match[2]!);
      if(match[1]==='abstract'||isAbsolute(address))
        return {path:match[1]==='abstract'?'\x00'+address:address,session:true};
    }
  }
  if(env.XDG_RUNTIME_DIR&&isAbsolute(env.XDG_RUNTIME_DIR))return {path:join(env.XDG_RUNTIME_DIR,'systemd/private'),session:false};
  throw new UserBusUnreachableError('tooling-setup','systemd user manager requires a Unix session bus or an absolute XDG_RUNTIME_DIR');
}

/** The runner's observations are synchronous. Its thread handles network I/O
 * in the same process, so a systemd cgroup sweep cannot kill its bus client. */
export function ownUserManagerPeer(env:NodeJS.ProcessEnv){
  const endpoint=peerEndpoint(env),uid=process.getuid?.(),bound=USER_MANAGER_PROBE_MS;
  if(uid===undefined)throw new UserBusUnreachableError('tooling-setup','systemd user manager authentication requires a Unix uid');
  const worker=new Worker(new URL('./user-manager-peer-worker.ts',import.meta.url),{execArgv:[],workerData:{endpoint,uid,bound}});
  let workerFailure:Error|undefined,closed:Promise<number>|undefined;
  worker.on('error',error=>{workerFailure=error instanceof Error?error:Error(String(error));});
  worker.unref();
  const request=(operation:ManagerRequest,phase:UserManagerPhase):ManagerReply=>{
    const label=operation.kind==='ping'?'receive the cancellation fence':`observe ${operation.unit}`;
    const unavailable=(reason:string)=>new UserBusUnreachableError(phase,`systemd user manager ${label} via ${endpoint.session?'the session bus':endpoint.path}: ${reason}`);
    if(closed||workerFailure)throw unavailable(workerFailure?.message??'peer closed');
    const buffer=new SharedArrayBuffer(4096);
    const flag=new Int32Array(buffer,0,1);
    worker.postMessage({operation,buffer} satisfies PeerRequest);
    if(Atomics.wait(flag,0,0,bound)==='timed-out')throw unavailable(`no reply within ${bound} ms`);
    const reply=JSON.parse(Buffer.from(buffer,4,Atomics.load(flag,0)).toString()) as PeerReply;
    if('error' in reply)throw reply.refused?Error(`systemd user manager ${label}: ${reply.error}`):unavailable(reply.error);
    return reply.value;
  };
  return {
    fence():void{request({kind:'ping'},'tooling-cleanup');},
    slice(unit:string):SliceState{return request({kind:'slice',unit},'tooling-cleanup') as SliceState;},
    active(unit:string):string{return request({kind:'active',unit},'tooling-setup') as string;},
    close():Promise<number>{return closed??=worker.terminate();},
  };
}

/** sd-bus's transport errnos, as its clients print them. A missing socket or
 * runtime directory ("Failed to connect to bus: No such file or directory")
 * is configuration, and stays a failure. */
const TRANSPORT_ERRNO='(?:Transport endpoint is not connected|Connection timed out|Connection refused|Connection reset by peer)';
/** The errnos in systemctl's and busctl's whole-line forms. */
const TRANSPORT=new RegExp(`^(?:Failed to [^:\\n]+|Call failed): ${TRANSPORT_ERRNO}$`,'m');

export type UserManagerCommand='systemctl'|'busctl';
export type UserManagerResult={status:number|null;signal:NodeJS.Signals|null;stdout:string;stderr:string;error?:Error;
  /** This answer followed one bus-unreachable attempt. */
  retried:boolean};
export type UserManagerSpawn=(command:string,args:string[],options:{encoding:'utf8';timeout?:number})=>SpawnSyncReturns<string>;

/** How a call ended, never 'undefined': its exit status or signal, or its spawn error. */
export function userManagerExit(result:Pick<UserManagerResult,'status'|'signal'|'error'>):string{
  if(result.error)return `spawn error: ${result.error.message}`;
  if(result.status===null)return `ended by signal ${result.signal??'(none reported)'}`;
  return `exit status ${result.status}`;
}
/** A refusal's evidence: its stderr, or that it printed none, and how it ended. */
export function userManagerFailure(result:UserManagerResult):string{
  return `${result.stderr.trim()||'no stderr'} (${userManagerExit(result)})`;
}

type HostFault={bus:string}|{signal:string};
/** One attempt's machine-state evidence: a transport errno line, or an end
 * by signal. Undefined when the manager answered, or the call failed for any
 * other reason; our own spawn timeout is a caller's hang guard. */
export function hostFault(result:Pick<UserManagerResult,'status'|'signal'|'stderr'|'error'>):HostFault|undefined{
  if(result.error)return;
  if(result.status===null)return {signal:result.signal??'(none reported)'};
  if(result.status===0)return;
  const line=TRANSPORT.exec(result.stderr)?.[0];
  return line===undefined?undefined:{bus:line};
}
const evidence=(fault:HostFault)=>'bus' in fault?fault.bus:`ended by signal ${fault.signal}`;

/**
 * Runs `command --user args` once, and once more only when the first attempt
 * shows machine state. A second such attempt is a named UserManagerError:
 * the bus, when both attempts name a transport errno, or the signal that
 * ended the second. A call the manager cannot repeat safely (`once`: a
 * StartTransientUnit of a fixed name, whose lost reply may still have
 * created the unit, so that a retry would read "already exists" as a
 * refusal) makes one attempt, and its machine state is the error at once.
 * Any other outcome returns to the caller, which decides what its refusal
 * means.
 */
export function userManager(command:UserManagerCommand,args:readonly string[],
  options:{phase:UserManagerPhase;timeoutMs?:number;once?:boolean},spawn:UserManagerSpawn=spawnSync):UserManagerResult{
  const attempt=(retried:boolean):UserManagerResult=>{
    const result=spawn(command,['--user',...args],{encoding:'utf8',...(options.timeoutMs===undefined?{}:{timeout:options.timeoutMs})});
    return {status:result.status,signal:result.signal,stdout:result.stdout??'',stderr:result.stderr??'',...(result.error?{error:result.error}:{}),retried};
  };
  const first=attempt(false),firstFault=hostFault(first);
  if(firstFault===undefined)return first;
  const call=`${command} --user ${args.join(' ')}`;
  if(options.once){
    if('signal' in firstFault)throw new UserManagerSignalError(options.phase,`user manager call ended by signal ${firstFault.signal} (1 attempt, not repeatable): ${call}`);
    throw new UserBusUnreachableError(options.phase,`systemd user bus unreachable: ${call} (1 attempt, not repeatable): ${firstFault.bus}`);
  }
  const second=attempt(true),secondFault=hostFault(second);
  if(secondFault===undefined)return second;
  if('signal' in secondFault)
    throw new UserManagerSignalError(options.phase,`user manager call ended by signal ${secondFault.signal} (2 attempts): ${call}; first attempt: ${evidence(firstFault)}`);
  if('signal' in firstFault)
    throw new UserManagerSignalError(options.phase,`user manager call ended by signal ${firstFault.signal} (2 attempts): ${call}; then ${secondFault.bus}`);
  throw new UserBusUnreachableError(options.phase,`systemd user bus unreachable: ${call} (2 attempts): ${firstFault.bus}; then ${secondFault.bus}`);
}

/**
 * systemd-run's own failure forms that name a transport errno, as systemd
 * 255 to 262's src/run/run.c prints them (`Failed to start transient %s
 * unit: %s`, `Failed to query unit state: %s`). The start form is all a
 * refused start prints: the payload never ran, so nothing else can be in its
 * output. The query form ends a --wait whose unit's result the manager never
 * returned: what systemd-run then reports is not the payload's status.
 */
const START_REFUSED=new RegExp(`^Failed to start transient [a-z]+ unit: ${TRANSPORT_ERRNO}$`);
const WAIT_LOST=new RegExp(`^Failed to query unit state: ${TRANSPORT_ERRNO}$`);
export type TransientUnitResult={status:number|null;signal:NodeJS.Signals|null;stdout:string;stderr:string;error?:Error};
/** The manager-state evidence of one systemd-run, or undefined when the
 * manager answered and the result is the payload's (or an unknown form,
 * which its caller judges). Never retried: the payload may have run. */
export function transientUnitFault(result:TransientUnitResult):{phase:UserManagerPhase;line:string}|undefined{
  if(result.error||result.status===null||result.status===0&&!result.stderr)return;
  const lines=result.stderr.split('\n').map(line=>line.trimEnd()).filter(Boolean);
  if(lines.length===1&&!result.stdout&&result.status!==0&&START_REFUSED.test(lines[0]!))return {phase:'tooling-setup',line:lines[0]!};
  const last=lines.at(-1);
  if(last!==undefined&&WAIT_LOST.test(last))return {phase:'tooling-cleanup',line:last};
  return;
}
function transientUnitError(args:readonly string[],fault:{phase:UserManagerPhase;line:string}):UserBusUnreachableError{
  const what=fault.phase==='tooling-setup'?'its unit never started':'its unit\'s result was never returned';
  return new UserBusUnreachableError(fault.phase,`systemd user bus unreachable: systemd-run --user ${args.join(' ')}: ${fault.line} (${what})`);
}
export type TransientUnitSpawn=(command:string,args:string[],options:SpawnSyncOptionsWithStringEncoding)=>SpawnSyncReturns<string>;
/** `systemd-run --user args`, synchronously: its result, or the
 * UserBusUnreachableError its own output shows (transientUnitFault). */
export function transientUnit(args:readonly string[],options:Omit<SpawnSyncOptionsWithStringEncoding,'encoding'>={},spawn:TransientUnitSpawn=spawnSync):TransientUnitResult{
  const ran=spawn('systemd-run',['--user',...args],{...options,encoding:'utf8'});
  const result:TransientUnitResult={status:ran.status,signal:ran.signal,stdout:ran.stdout??'',stderr:ran.stderr??'',...(ran.error?{error:ran.error}:{})};
  const fault=transientUnitFault(result);
  if(fault)throw transientUnitError(args,fault);
  return result;
}
export const TRANSIENT_COMPLETION_FD = 3;
type TransientUnitOptions = Omit<SpawnOptions, 'stdio'> & (
  { stdin?: 'pipe'; forwardOutput?: false } | { stdin?: never; forwardOutput: true }
);

function capture(stream: Readable, forward?: Writable): () => string {
  if (forward) {
    const chunks: Buffer[] = [];
    stream.on('data', (chunk: Buffer) => { chunks.push(chunk); });
    stream.pipe(forward, { end: false });
    return () => Buffer.concat(chunks).toString('utf8');
  }
  let text = '';
  stream.setEncoding('utf8').on('data', (chunk: string) => { text += chunk; });
  return () => text;
}

/** `systemd-run --user args` as a child whose output its caller also reads:
 * `ended` settles with its result, or rejects with the
 * UserBusUnreachableError its own output shows (transientUnitFault).
 * A foreground caller inherits stdin and gets byte-for-byte output relays
 * so the owner can still classify manager diagnostics. It can read a
 * payload completion separately on TRANSIENT_COMPLETION_FD. */
export function startTransientUnit(args:readonly string[],options:TransientUnitOptions={}):{child:ChildProcessByStdio<null|Writable,Readable,Readable>;ended:Promise<TransientUnitResult>}{
  const {stdin,forwardOutput,...spawnOptions}=options,argv=['--user',...args];
  const child = forwardOutput
    ? spawnChild('systemd-run', argv, { ...spawnOptions, stdio: ['inherit', 'pipe', 'pipe', 'pipe'] }) as ChildProcessByStdio<null, Readable, Readable>
    : stdin==='pipe'
      ? spawnChild('systemd-run',argv,{...spawnOptions,stdio:['pipe','pipe','pipe']})
      : spawnChild('systemd-run',argv,{...spawnOptions,stdio:['ignore','pipe','pipe']});
  const stdout = capture(child.stdout, forwardOutput ? process.stdout : undefined);
  const stderr = capture(child.stderr, forwardOutput ? process.stderr : undefined);
  let payloadReported = false;
  if (forwardOutput) child.stdio[TRANSIENT_COMPLETION_FD]!.on('data', () => { payloadReported = true; });
  const ended=new Promise<TransientUnitResult>((resolve,reject)=>{
    let error:Error|undefined;
    child.once('error',failure=>{error=failure;});
    child.once('close',(status,signal)=>{
      const result:TransientUnitResult={status,signal,stdout:stdout(),stderr:stderr(),...(error?{error}:{})};
      // The payload owns any output once it has written on its completion
      // pipe. Its caller validates that report against the exit status.
      const fault=payloadReported ? undefined : transientUnitFault(result);
      if(fault)reject(transientUnitError(args,fault));else resolve(result);
    });
  });
  return {child,ended};
}

/** How long a landing waits for the user manager to answer before running a
 * step it did not answer for again, and how often it asks. */
export const USER_MANAGER_LIVENESS_BOUND_MS=10*60_000;
export const USER_MANAGER_LIVENESS_INTERVAL_MS=10_000;
const LIVENESS_CALL_MS=30_000;
export type UserManagerProbe=(signal?:AbortSignal)=>Promise<{answered:boolean;evidence:string}>;
/** One liveness call: the manager answers `systemctl --user show
 * --property=Version` with its version, within its own bound. */
export const userManagerProbe:UserManagerProbe=signal=>new Promise(resolve=>{
  execFile('systemctl',['--user','show','--property=Version','--value'],{encoding:'utf8',timeout:LIVENESS_CALL_MS,...(signal?{signal}:{})},(error,stdout,stderr)=>{
    if(!error&&stdout.trim())resolve({answered:true,evidence:stdout.trim()});
    else resolve({answered:false,evidence:(stderr.trim()||error?.message||'no version').split('\n').at(-1)!});
  });
});
/**
 * Resolves once the user manager answers a liveness call; after
 * `boundMs` without one, a UserBusUnreachableError naming the bound and the
 * last answer, which its caller holds by name (never a pass).
 */
export async function userManagerAnswers(options:{signal?:AbortSignal;boundMs?:number;intervalMs?:number;probe?:UserManagerProbe;now?:()=>number}={}):Promise<void>{
  const bound=options.boundMs??USER_MANAGER_LIVENESS_BOUND_MS,interval=options.intervalMs??USER_MANAGER_LIVENESS_INTERVAL_MS;
  const probe=options.probe??userManagerProbe,now=options.now??hostObservations().now,started=now();
  for(let asked=1;;asked++){
    options.signal?.throwIfAborted();
    const answer=await probe(options.signal);
    if(answer.answered)return;
    if(now()-started+interval>bound)
      throw new UserBusUnreachableError('tooling-setup',`systemd user manager did not answer a liveness call within ${bound/1000} s (${asked} calls): ${answer.evidence}`);
    await delay(interval,undefined,options.signal?{signal:options.signal}:{});
  }
}
