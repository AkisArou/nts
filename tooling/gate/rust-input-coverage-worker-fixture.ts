// The coverage worker's stand-in (#1773), driven by
// rust-input-coverage-pool-fixture.ts. It reports each capture as started and
// answers it only when its test releases it, so a test decides what is in
// flight by messages, never by timers. A capture whose raw is 'error' is
// answered with a disk-full failure, and one whose raw is 'error-followed'
// only while it is followed. A followed capture is answered once it is
// both released and closed: with `closed: 1` in its counts, or, abandoned, with
// a failure; a worker made beside the tests says so in its counts.
import {parentPort,workerData} from 'node:worker_threads';
import type {CaptureJob,WorkerData,WorkerMessage,WorkerReply} from './rust-input-coverage-pool.ts';

if(!parentPort)throw Error('the coverage pool stand-in runs as a worker');
const port=parentPort,held=new Map<string,CaptureJob>(),released=new Set<string>(),closes=new Map<string,unknown>();
const lowered=(workerData as WorkerData|undefined)?.lowered?1:0;
const answer=(file:string)=>{
  const job=held.get(file);
  if(!job||!released.has(file)||job.follow&&!closes.has(file))return;
  held.delete(file);released.delete(file);
  const closed=closes.get(file);closes.delete(file);
  const reply:WorkerReply=job.capture.raw==='error'||job.capture.raw==='error-followed'&&job.follow
    ?{file:job.file,error:{message:'unreadable raw',stack:'',code:'ENOSPC'}}
    :job.follow&&closed===null?{file:job.file,error:{message:'its replay was abandoned before its receipt',stack:'',code:null}}
    :{file:job.file,repositoryCoverage:'complete',counts:{...(job.follow?{closed:1}:{}),lowered},peakBytes:1};
  port.postMessage(reply);
};
port.on('message',(message:WorkerMessage|{release:string})=>{
  if('closed' in message){closes.set(message.closed,message.execution);answer(message.closed);return;}
  if('release' in message){
    if(!held.has(message.release))throw Error('released a capture this stand-in does not hold: '+message.release);
    released.add(message.release);answer(message.release);
    return;
  }
  held.set(message.file,message);
  const started:WorkerReply={started:message.file};
  port.postMessage(started);
});
