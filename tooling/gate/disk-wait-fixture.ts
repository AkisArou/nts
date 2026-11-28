// A command whose disk is below its floor waits before it writes. This runs a
// real command entry under an owned disk observation, hands its recorded wait
// to the caller once it appears, and then stops the process group it started
// (its own child's group, never one found by search), so a waiting grandchild
// stops with it. The owned capacity is private, so any wait in it is the
// command's.
import {spawn} from 'node:child_process';
import {once} from 'node:events';
import {DiskCapacity,type TemporaryDiskWait} from './disk-capacity.ts';
import {waitFor} from './test-wait.ts';

/** Starts `command`, waits for its disk wait record, hands it to `check`, then stops the command. */
export async function whileWaitingForDisk(command:string,args:readonly string[],options:{cwd?:string;env:NodeJS.ProcessEnv},
  check:(wait:TemporaryDiskWait)=>void):Promise<void>{
  const capacity=new DiskCapacity({env:options.env,pool:null});
  const child=spawn(command,args,{cwd:options.cwd,env:options.env,stdio:['ignore','ignore','pipe'],detached:true}),exited=once(child,'exit');
  let stderr='',stopped:string|undefined;
  child.stderr.on('data',part=>{stderr+=String(part);});
  child.once('exit',code=>{stopped=`the command exited ${code} before waiting for disk: ${stderr}`;});
  try{
    await waitFor('the command waiting for disk',()=>capacity.diskWaits().length>0,{stopped:()=>stopped});
    check(capacity.diskWaits()[0]!);
  }finally{
    try{process.kill(-child.pid!,'SIGKILL');}catch(error){if((error as NodeJS.ErrnoException).code!=='ESRCH')throw error;}
    await exited;
  }
  await waitFor('the departed waiter\'s record to expire',()=>capacity.diskWaits().length===0);
}
