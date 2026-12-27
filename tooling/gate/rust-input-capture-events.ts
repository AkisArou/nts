// What a traced tests.mjs tells the rust-inputs step about its captures as
// they happen (#1807), so the step validates each one while its binary runs
// rather than after the slowest has finished. tests.mjs announces a test
// binary's capture when the binary starts (with the receipt its replay was
// prepared under), and its close (with the finished receipt, or null when the
// replay could not finish one); Cargo's capture is announced complete once its
// doctests have run.
//
// An announcement only decides when a capture is validated, never what is
// validated: the run's manifest stays the authority, and a capture the step
// never heard of, or one whose announcement it could not use, is validated from
// its file once the tests end (rust-input-coverage.ts's coverageOfCaptures).
// So a tests.mjs without the channel, as the `tests` step runs it, announces
// nothing, and an announcement that is lost costs time, never a result.
import type {CaptureArtifact} from './file-input-observer.ts';

type Receipt=CaptureArtifact&{path:string};
export type CaptureEvent={kind:'capture-open';file:string;prepared:Receipt}
  |{kind:'capture-closed';file:string;execution:Receipt|null}
  |{kind:'capture-complete';file:string};

const CAPTURE=/^(?:cargo|binary-\d+)\.raw\.gz$/;
function receipt(value:unknown):Receipt|undefined{
  if(!value||typeof value!=='object')return;
  const {path,sha256,bytes}=value as Record<string,unknown>;
  return typeof path==='string'&&path.startsWith('/')&&typeof sha256==='string'&&/^[0-9a-f]{64}$/.test(sha256)&&Number.isSafeInteger(bytes)&&Number(bytes)>0
    ?{path,sha256,bytes:Number(bytes)}:undefined;
}
/** An announcement, or undefined for anything that is not one. */
export function captureEvent(value:unknown):CaptureEvent|undefined{
  if(!value||typeof value!=='object')return;
  const row=value as Record<string,unknown>,file=row.file;
  if(typeof file!=='string'||!CAPTURE.test(file))return;
  if(row.kind==='capture-open'){const prepared=receipt(row.prepared);return prepared&&file!=='cargo.raw.gz'?{kind:row.kind,file,prepared}:undefined;}
  if(row.kind==='capture-closed'){
    if(row.execution===null)return {kind:row.kind,file,execution:null};
    const execution=receipt(row.execution);return execution?{kind:row.kind,file,execution}:undefined;
  }
  if(row.kind==='capture-complete')return file==='cargo.raw.gz'?{kind:row.kind,file}:undefined;
  return;
}

/**
 * The announcer of a process started with an IPC channel, else none. The
 * channel never keeps the process alive, and a send that fails is dropped:
 * its capture is then validated from its file.
 */
export function captureAnnouncer(owner:NodeJS.Process=process):((event:CaptureEvent)=>void)|undefined{
  const send=owner.send?.bind(owner);
  if(!send||!owner.channel)return;
  owner.channel.unref();
  return event=>{
    try{send(event,undefined,{},()=>{});}
    catch{/* a closed channel: the step validates this capture from its file */}
  };
}
