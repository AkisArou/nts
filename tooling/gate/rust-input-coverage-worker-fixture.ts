// The coverage worker's stand-in (#1773), driven by
// rust-input-coverage-pool-fixture.ts. It reports each capture as started and
// answers it only when its test releases it, so a test decides what is in
// flight by messages, never by timers. A capture whose raw is 'error' is
// answered with a disk-full failure.
import {parentPort} from 'node:worker_threads';
import type {CaptureJob,WorkerReply} from './rust-input-coverage-pool.ts';

if(!parentPort)throw Error('the coverage pool stand-in runs as a worker');
const port=parentPort,held=new Map<string,CaptureJob>();
port.on('message',(message:CaptureJob|{release:string})=>{
  if('release' in message){
    const job=held.get(message.release);
    if(!job)throw Error('released a capture this stand-in does not hold: '+message.release);
    held.delete(message.release);
    const reply:WorkerReply=job.capture.raw==='error'
      ?{file:job.file,error:{message:'unreadable raw',stack:'',code:'ENOSPC'}}
      :{file:job.file,repositoryCoverage:'complete',counts:{}};
    port.postMessage(reply);
    return;
  }
  held.set(message.file,message);
  const started:WorkerReply={started:message.file};
  port.postMessage(started);
});
