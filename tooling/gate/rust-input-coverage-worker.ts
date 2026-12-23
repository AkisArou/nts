// One rust-inputs coverage worker (rust-input-coverage-pool.ts): it validates
// the captures its parent hands it, one at a time, each against the declared
// targets the parent sends with it, and writes each capture's own report.
import {parentPort} from 'node:worker_threads';
import {validateRustInputCapture} from './rust-input-validation.ts';
import type {CaptureJob,WorkerReply} from './rust-input-coverage-pool.ts';

if(!parentPort)throw Error('the rust-inputs coverage worker runs in a worker thread');
const port=parentPort;
port.on('message',(job:CaptureJob)=>{
  const reply=(message:WorkerReply)=>port.postMessage(message);
  reply({started:job.file});
  validateRustInputCapture({capture:job.capture,output:job.output,targets:job.targets,...(job.execution?{execution:job.execution}:{})}).then(
    checked=>reply({file:job.file,repositoryCoverage:checked.repositoryCoverage,counts:{...checked.counts}}),
    (error:unknown)=>{
      const failure=error instanceof Error?error:Error(String(error));
      reply({file:job.file,error:{message:failure.message,stack:failure.stack??'',code:(failure as NodeJS.ErrnoException).code??null}});
    });
});
