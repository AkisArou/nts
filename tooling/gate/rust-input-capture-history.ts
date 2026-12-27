// What validating each rust-inputs capture held (#1807), kept so the step's
// coverage pool can expect a capture's final cost before the capture exists.
// A capture followed beside the tests starts while its observer has written
// almost nothing, and the pool's start check does not run again as it grows:
// so its cost is what its last validations held, not its size so far.
//
// The history lives beside the scheduling history of the run's target
// (`rust-input-captures-v1.json` in NTS_GATE_COSTS_DIR), keyed by the capture's
// Cargo target source (Cargo's own capture as `cargo`), with the compressed
// raw bytes and the validating worker's peak of its last KEPT_PEAKS
// validations. Like the scheduling history it is an optimization: a missing or
// unreadable history only makes the pool expect more, and never changes what
// is validated or decided. A run the gate did not start (no
// NTS_GATE_COSTS_DIR) neither reads nor writes one.
import {readFileSync} from 'node:fs';
import {join} from 'node:path';
import {durableRecord} from './durable-record.ts';
import {withStateWrite} from './state-file.ts';
import {KEPT_PEAKS} from './step-scheduling.ts';
import {captureCost,WORKER_BASE_BYTES} from './rust-input-coverage-pool.ts';
import type {RustInputCapture} from './rust-input-validation.ts';

export const CAPTURE_HISTORY_NAME='rust-input-captures-v1.json';
const VERSION=1;
/** One validation: its capture's compressed raw bytes and the most its worker's heap held. */
export type CaptureSample={rawBytes:number;peakBytes:number};
export type CaptureHistory=ReadonlyMap<string,readonly CaptureSample[]>;
export type CaptureObservation=CaptureSample&{key:string};

/**
 * The largest heap a capture's validation has been measured to hold, as the
 * worker measures it (#1807, #1773's retained a0405ca0 wide trace: 466 MB for
 * its largest working set): what a followed capture expects with no history.
 */
export const MEASURED_VALIDATOR_PEAK_BYTES=466e6;

/** A capture's key: its Cargo target's source, or `cargo` for Cargo's own. */
export const captureKey=(capture:Pick<RustInputCapture,'target'>)=>capture.target?.source??'cargo';

/** The history of a gate run's target, or none for a run the gate did not start. */
export function captureHistoryFile(env:NodeJS.ProcessEnv=process.env):string|undefined{
  return env.NTS_GATE_COSTS_DIR?join(env.NTS_GATE_COSTS_DIR,CAPTURE_HISTORY_NAME):undefined;
}

const sample=(value:unknown):value is CaptureSample=>{
  const row=value as Partial<CaptureSample>|null;
  return Boolean(row)&&typeof row==='object'&&Object.keys(row!).length===2&&Number.isSafeInteger(row!.rawBytes)&&row!.rawBytes!>0
    &&Number.isSafeInteger(row!.peakBytes)&&row!.peakBytes!>0;
};
/** The history in `file`; empty when it is missing or unreadable. */
export function readCaptureHistory(file:string|undefined):CaptureHistory{
  if(!file)return new Map();
  let value:unknown;
  try{value=JSON.parse(readFileSync(file,'utf8'));}catch{return new Map();}
  const row=value as {version?:unknown;captures?:unknown}|null;
  if(!row||typeof row!=='object'||row.version!==VERSION||!row.captures||typeof row.captures!=='object'||Array.isArray(row.captures))return new Map();
  const history=new Map<string,CaptureSample[]>();
  for(const [key,samples] of Object.entries(row.captures)){
    if(!key||!Array.isArray(samples)||!samples.length||samples.length>KEPT_PEAKS||!samples.every(sample))return new Map();
    history.set(key,samples.map(({rawBytes,peakBytes})=>({rawBytes,peakBytes})));
  }
  return history;
}

/** Adds a run's validations to the history in `file`, under its lock. A failure is observation-only, returned as a warning. */
export function writeCaptureHistory(file:string,observations:readonly CaptureObservation[]):string|undefined{
  if(!observations.length)return;
  try{
    if(!observations.every(row=>row.key&&sample({rawBytes:row.rawBytes,peakBytes:row.peakBytes})))throw Error('invalid capture observation');
    withStateWrite(file,VERSION,()=>{
      const history=new Map(readCaptureHistory(file));
      for(const {key,rawBytes,peakBytes} of observations)history.set(key,[...(history.get(key)??[]),{rawBytes,peakBytes}].slice(-KEPT_PEAKS));
      durableRecord(file,{version:VERSION,captures:Object.fromEntries([...history].sort(([a],[b])=>a<b?-1:a>b?1:0))});
    });
    return;
  }
  catch(error){return error instanceof Error?error.message:String(error);}
}

/** How a capture's expected cost was decided. */
export type CostRule='history'|'largest-history'|'measured'|'raw-size';
/**
 * What validating a capture is expected to hold at most, start to end: its
 * worker's own cost and the heap its last validations held, scaled up by its
 * raw when that is known and larger than theirs. A capture with no history
 * expects, once complete, what its raw's size gives (captureCost), and while
 * it is followed, the largest validation the history holds, or with no
 * history at all the largest one measured.
 */
export function expectedCaptureCost(history:CaptureHistory,key:string,rawBytes?:number):{bytes:number;rule:CostRule}{
  const own=history.get(key);
  if(own){
    const peak=Math.max(...own.map(row=>rawBytes===undefined?row.peakBytes:row.peakBytes*Math.max(1,rawBytes/row.rawBytes)));
    return {bytes:WORKER_BASE_BYTES+peak,rule:'history'};
  }
  if(rawBytes!==undefined)return {bytes:captureCost(rawBytes),rule:'raw-size'};
  const largest=Math.max(0,...[...history.values()].flat().map(row=>row.peakBytes));
  return largest?{bytes:WORKER_BASE_BYTES+largest,rule:'largest-history'}:{bytes:WORKER_BASE_BYTES+MEASURED_VALIDATOR_PEAK_BYTES,rule:'measured'};
}
