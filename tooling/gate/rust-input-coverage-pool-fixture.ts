// Stand-in coverage workers for the pool's tests (#1773). Each worker runs
// rust-input-coverage-worker-fixture.ts, which answers a capture only when
// released, so a test decides by events, never by timers, what is in flight.
import {Worker} from 'node:worker_threads';
import type {CaptureJob,WorkerData,WorkerMessage,WorkerReply} from './rust-input-coverage-pool.ts';

const STAND_IN=new URL('./rust-input-coverage-worker-fixture.ts',import.meta.url);

/** A capture for a stand-in: `fault` 'error' makes its worker fail it. */
export const standInJob=(file:string,fault=''):CaptureJob=>({file,output:'/nonexistent/'+file,targets:new Map(),
  capture:{raw:fault,cwd:'/',root:'/',observer:null}});
/** A capture still being written, as the step follows one beside the tests. */
export const followedJob=(file:string):CaptureJob=>({...standInJob(file),follow:true});

/**
 * Stand-in workers, with the order captures were handed out, the order they
 * started and how many the pool had in flight at once. Held, a started
 * capture waits for `release` (or `drain`, which releases every held one and
 * each later one as it starts); otherwise each is answered as it starts. The
 * `kill` capture's worker is terminated as it starts, and `kill(file)`
 * terminates a held capture's worker. `started` hears each start.
 */
export function standIns(options:{hold?:boolean;kill?:string;started?:(file:string)=>void}={}){
  const workers:Worker[]=[],exited:Worker[]=[],dispatched:string[]=[],started:string[]=[],closes:string[]=[],lowered=new Set<Worker>();
  const held=new Map<string,{post:(message:{release:string})=>void;worker:Worker}>();
  let inFlight=0,peak=0,hold=options.hold??false;
  const create=(beside=false)=>{
    const worker=new Worker(STAND_IN,{workerData:{lowered:beside} satisfies WorkerData});workers.push(worker);
    if(beside)lowered.add(worker);
    worker.once('exit',()=>exited.push(worker));
    const post=worker.postMessage.bind(worker);
    worker.postMessage=(message:WorkerMessage)=>{
      if('closed' in message)closes.push(message.closed+(message.execution?'':' abandoned'));
      else{dispatched.push(message.file);inFlight++;peak=Math.max(peak,inFlight);}
      post(message);
    };
    // Registered before the pool's own listener, so a result is counted out
    // before the pool hands out the next capture.
    worker.on('message',(reply:WorkerReply)=>{
      if(!('started' in reply)){inFlight--;return;}
      started.push(reply.started);options.started?.(reply.started);
      if(reply.started===options.kill)void worker.terminate();
      else if(hold)held.set(reply.started,{post,worker});
      else post({release:reply.started});
    });
    return worker;
  };
  const release=(file:string)=>{
    const holder=held.get(file);
    if(!holder)throw Error('no held capture '+file);
    held.delete(file);holder.post({release:file});
  };
  const drain=()=>{hold=false;for(const file of [...held.keys()])release(file);};
  /** Terminate the worker holding `file`, as a crash mid-capture would. */
  const kill=(file:string)=>{
    const holder=held.get(file);
    if(!holder)throw Error('no held capture '+file);
    void holder.worker.terminate();
  };
  /** End every worker, as a test's cleanup: a failed assertion leaves no
   * held capture keeping the test process alive. */
  const stop=async()=>{await Promise.all(workers.map(worker=>worker.terminate()));};
  return {create,workers,exited,dispatched,started,closes,held:()=>[...held.keys()].sort(),release,drain,kill,stop,peak:()=>peak,
    alive:()=>workers.length-exited.length,lowered:()=>workers.filter(worker=>lowered.has(worker)&&!exited.includes(worker)).length};
}
