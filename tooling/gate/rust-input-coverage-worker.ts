// One rust-inputs coverage worker (rust-input-coverage-pool.ts): it validates
// the captures its parent hands it, one at a time, each against the declared
// targets the parent sends with it, and writes each capture's own report. A
// followed capture is validated as its observer writes it; its parent sends
// its close, with the replay's finished receipt, once its binary has closed.
// A worker made beside the tests runs below their CPU priority: Linux keeps a
// nice value per thread, and this one lowers only its own.
import {parentPort,workerData} from 'node:worker_threads';
import {getPriority,setPriority} from 'node:os';
import {getHeapStatistics} from 'node:v8';
import {validateRustInputCapture} from './rust-input-validation.ts';
import {BESIDE_TESTS_NICENESS,type WorkerData,type WorkerMessage,type WorkerReply} from './rust-input-coverage-pool.ts';
import type {CaptureArtifact} from './file-input-observer.ts';

if(!parentPort)throw Error('the rust-inputs coverage worker runs in a worker thread');
const port=parentPort;
if((workerData as WorkerData|undefined)?.lowered)setPriority(0,Math.min(19,getPriority(0)+BESIDE_TESTS_NICENESS));
const HEAP_SAMPLE_MS=100;
const heap=()=>{const {used_heap_size,external_memory,malloced_memory}=getHeapStatistics();return used_heap_size+external_memory+malloced_memory;};
const closes=new Map<string,(execution:(CaptureArtifact&{path:string})|null)=>void>();
port.on('message',(message:WorkerMessage)=>{
  if('closed' in message){closes.get(message.closed)?.(message.execution);return;}
  const job=message,reply=(value:WorkerReply)=>port.postMessage(value);
  reply({started:job.file});
  const closed=job.follow?new Promise<(CaptureArtifact&{path:string})|null>(resolve=>{closes.set(job.file,resolve);}):undefined;
  // What this worker's heap holds, at its most while the capture is validated:
  // the history the next run's pool expects this capture's cost from.
  let peakBytes=heap();
  const sampler=setInterval(()=>{peakBytes=Math.max(peakBytes,heap());},HEAP_SAMPLE_MS);
  validateRustInputCapture({capture:job.capture,output:job.output,targets:job.targets,
    ...(job.prepared?{prepared:job.prepared}:{}),...(job.execution?{execution:job.execution}:{}),...(closed?{closed}:{})}).then(
    checked=>reply({file:job.file,repositoryCoverage:checked.repositoryCoverage,counts:{...checked.counts},peakBytes:Math.max(peakBytes,heap())}),
    (error:unknown)=>{
      const failure=error instanceof Error?error:Error(String(error));
      reply({file:job.file,error:{message:failure.message,stack:failure.stack??'',code:(failure as NodeJS.ErrnoException).code??null}});
    }).finally(()=>{clearInterval(sampler);closes.delete(job.file);});
});
