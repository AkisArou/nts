// A child that writes what its owner removes once the owner's drain ends: the
// owner's signal reaches it, and the drain waits for it to close, within a
// bound. tests.mjs owns its traced Cargo build and its Rust test replays (each
// file observer writes its capture), an observer's owner owns its image
// reader, and rust-inputs owns tests.mjs (which writes the trace).
import type {ChildProcess} from 'node:child_process';

/** How long a producer told to stop has to drain before it is killed. */
export const PRODUCER_STOP_MS=30_000;

export type Producer={
  /** Pass the owner's signal on, once; a producer that has exited is left alone. */
  stop(signal:NodeJS.Signals):void;
  /**
   * Resolves once the producer has closed. One that has not closed `boundMs`
   * after this is asked is killed, and this rejects naming it: what it wrote
   * is incomplete, and a descendant may still hold its output.
   */
  joined(boundMs?:number):Promise<void>;
};

/** Own `child` from its spawn: its close is observed from the start. */
export function producer(child:ChildProcess,name:string):Producer{
  let exited=child.exitCode!==null||child.signalCode!==null,stopped:NodeJS.Signals|undefined;
  const exit=new Promise<void>(resolve=>{
    if(exited)resolve();
    child.once('exit',()=>{exited=true;resolve();});child.once('error',()=>resolve());
  });
  const closed=new Promise<void>(resolve=>{child.once('close',()=>resolve());child.once('error',()=>resolve());});
  return {
    stop(signal){
      if(stopped)return;
      stopped=signal;
      if(!exited)child.kill(signal);
    },
    async joined(boundMs=PRODUCER_STOP_MS){
      let timer:NodeJS.Timeout|undefined;
      const late=new Promise<'late'>(resolve=>{timer=setTimeout(resolve,boundMs,'late');});
      try{if(await Promise.race([closed,late])!=='late')return;}
      finally{clearTimeout(timer);}
      const running=!exited;
      if(running)child.kill('SIGKILL');
      await exit;
      throw Error(`${name}: not closed ${boundMs/1000} s after ${stopped?'its '+stopped:'its owner ended'}; `
        +(running?'killed':'it exited, and a descendant still holds its output'));
    },
  };
}

/**
 * Join `owned` within its bound, then what only its end lets drain (an
 * observer's image reader, whose only writer it is). Each failure is named,
 * and neither hides the other.
 */
export async function joinedThen(owned:Producer,after?:()=>Promise<void>,boundMs?:number):Promise<void>{
  const failures:unknown[]=[];
  try{await owned.joined(boundMs);}catch(error){failures.push(error);}
  try{await after?.();}catch(error){failures.push(error);}
  if(failures.length===1)throw failures[0];
  if(failures.length)throw new AggregateError(failures,failures.map(String).join('; '));
}
