// One owner for a command's child phases, so that a stop of the command stops
// them: every phase starts in a process group of its own, and once the
// command is asked to stop (SIGTERM, SIGINT or SIGHUP through the process's
// one CommandLifetime, or a failure) no phase starts after it, and every
// running phase's group receives the signal the command received. A group
// still alive after PHASE_STOP_GRACE_MS is killed, well inside systemd's
// default stop timeout of 90 seconds.
//
// # Why
//
// A command whose phases run through spawnSync never yields to the entry's
// signal handlers: inner.ts caught SIGTERM, its running cargo was stopped by
// the unit, and `--keep-going` read that stop as a red phase and admitted the
// next one inside the stopping unit (#1115). A phase is a detached child
// here, so a terminal's Ctrl-C reaches only the command; the command passes it
// on, as the same signal, through the group it owns (process-group.ts).
import {spawn,type ChildProcess,type SpawnOptions} from 'node:child_process';
import {registerCommandCloser,type CloseReason,type CommandCloser,type CommandSignal} from '../differential/command-entry/main.ts';
import {ownedProcessGroup} from './process-group.ts';

export const PHASE_STOP_GRACE_MS=45_000;
/** A killed group's members are gone within this, or the phase's drain failed. */
const DRAIN_POLL_MS=100,DRAIN_POLLS_AFTER_KILL=50;

/** A phase's end. `stopped` names the signal the sequence was stopped by, when
 * it was stopped before or while the phase ran; such a phase never started
 * when `started` is false. `error` is a spawn failure. */
export type PhaseResult={started:boolean;status:number|null;signal:NodeJS.Signals|null;stdout:string;stderr:string;stopped?:CommandSignal;error?:Error};
/** `cancel` stops this phase alone, as the sequence's stop would (SIGTERM,
 * then SIGKILL past the grace), leaving the sequence and its other phases
 * running: a phase the command no longer needs. */
export type PhaseOptions={cwd?:string;env:NodeJS.ProcessEnv;capture?:boolean;cancel?:AbortSignal};
type Group={signal(signal:NodeJS.Signals):void;assertEmpty():void};
export type PhaseEffects={
  spawn:(command:string,args:readonly string[],options:SpawnOptions)=>ChildProcess;
  group:(child:ChildProcess)=>Group|undefined;
  register:(name:string,closer:CommandCloser)=>()=>void;
  arm:(callback:()=>void,milliseconds:number)=>()=>void;
  graceMs:number;
};
const liveEffects:PhaseEffects={
  spawn:(command,args,options)=>spawn(command,args,options),group:ownedProcessGroup,register:registerCommandCloser,
  arm:(callback,milliseconds)=>{const timer=setTimeout(callback,milliseconds);return()=>clearTimeout(timer);},
  graceMs:PHASE_STOP_GRACE_MS,
};

type Running={group:Group|undefined;stop:(signal:CommandSignal)=>void;closed:Promise<void>};

export class PhaseSequence{
  readonly #effects:PhaseEffects;
  readonly #running=new Set<Running>();
  readonly #abort=new AbortController();
  #stopped:CommandSignal|undefined;
  readonly #unregister:()=>void;
  constructor(name:string,effects:Partial<PhaseEffects>={}){
    this.#effects={...liveEffects,...effects};
    this.#unregister=this.#effects.register('phase sequence '+name,{
      cancel:reason=>this.stop(reason),
      close:async()=>{await Promise.all([...this.#running].map(running=>running.closed));},
    });
  }
  /** The signal this sequence was stopped by, once it was. */
  get stopped():CommandSignal|undefined{return this.#stopped;}
  /** Aborted at the stop: a wait between phases (a disk admission) ends with it. */
  get signal():AbortSignal{return this.#abort.signal;}
  /** Starts nothing after this; every running phase's group gets `signal`
   * (SIGTERM for a failure), and is killed if it outlives the grace. */
  stop(reason:Exclude<CloseReason,{kind:'completion'}>):void{
    if(this.#stopped)return;
    this.#stopped=reason.kind==='signal'?reason.signal:'SIGTERM';
    this.#abort.abort(Error('stopped by '+this.#stopped));
    for(const running of this.#running)running.stop(this.#stopped);
  }
  /** One phase. After a stop, it spawns nothing and says so. */
  run(command:string,args:readonly string[],options:PhaseOptions):Promise<PhaseResult>{
    if(this.#stopped)return Promise.resolve({started:false,status:null,signal:null,stdout:'',stderr:'',stopped:this.#stopped});
    const capture=options.capture===true;
    const child=this.#effects.spawn(command,args,{cwd:options.cwd,env:options.env,detached:true,stdio:['ignore',capture?'pipe':'inherit',capture?'pipe':'inherit']});
    let stdout='',stderr='',error:Error|undefined,group:Group|undefined,signalled=false,killed=false,disarm=()=>{};
    child.stdout?.setEncoding('utf8').on('data',(part:string)=>{stdout+=part;});
    child.stderr?.setEncoding('utf8').on('data',(part:string)=>{stderr+=part;});
    const send=(signal:NodeJS.Signals)=>{try{group?.signal(signal);}catch(cause){error??=cause as Error;}};
    const kill=()=>{killed=true;send('SIGKILL');};
    let resolveClosed!:()=>void;
    const running:Running={group:undefined,closed:new Promise<void>(done=>{resolveClosed=done;}),stop:signal=>{
      if(signalled||!group)return;
      signalled=true;send(signal);
      disarm=this.#effects.arm(kill,this.#effects.graceMs);
    }};
    const result=new Promise<PhaseResult>(resolve=>{
      child.once('error',cause=>{error??=cause;});
      // What a phase that ended by itself leaves in its group ends with it, as
      // test-profile.ts does. A stopped phase's group keeps its grace to drain:
      // its leader can end before the members still finishing their work.
      child.once('exit',()=>{if(!signalled)kill();});
      child.once('close',(status,signal)=>{
        let after=0;
        const drained=()=>{
          let left:unknown;
          try{group?.assertEmpty();}catch(cause){left=cause;}
          if(left!==undefined&&!(killed&&++after>DRAIN_POLLS_AFTER_KILL)){setTimeout(drained,DRAIN_POLL_MS);return;}
          if(left!==undefined)error??=left as Error;
          disarm();this.#running.delete(running);resolveClosed();
          resolve({started:true,status,signal,stdout,stderr,...(this.#stopped?{stopped:this.#stopped}:{}),...(error?{error}:{})});
        };
        drained();
      });
    });
    // Owned synchronously after spawn, before the event loop can deliver a
    // stop or reap the child; a stop that came during spawn is passed on now.
    try{group=running.group=this.#effects.group(child);}catch(cause){error??=cause as Error;}
    this.#running.add(running);
    if(this.#stopped)running.stop(this.#stopped);
    const cancel=options.cancel;
    if(cancel){
      const cancelled=()=>running.stop('SIGTERM');
      if(cancel.aborted)cancelled();
      else{cancel.addEventListener('abort',cancelled,{once:true});void running.closed.then(()=>cancel.removeEventListener('abort',cancelled));}
    }
    return result;
  }
  /** The command's sequence is over; nothing of it is left to stop. */
  end():void{this.#unregister();}
}

let processSequence:PhaseSequence|undefined;
/** The process's one sequence, for a module whose phases need no other owner. */
export function processPhases():PhaseSequence{return processSequence??=new PhaseSequence('of '+process.argv[1]);}
