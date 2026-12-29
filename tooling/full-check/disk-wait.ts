// A full-check run that waits for disk: main's code reclaims the approved
// kinds while it waits, and its receipt and status say what that did.
import {DiskCapacity,RECLAIM_AGAIN_MS,describeDiskWait,type TemporaryDiskWait} from '../gate/disk-capacity.ts';
import {describeReclamation} from '../gate/disk-reclamation.ts';
import type {HostObservations} from '../gate/host-observations.ts';

const message=(error:unknown)=>error instanceof Error?error.message:String(error);

/** What the supervisor's own reclamation on the wait's filesystem did. */
export type WaitReclamation={at:string;removed:{root:string;kind:string;allocatedBytes:number}[];kept:{root:string;reason:string}[]};
/** A wait whose filesystem names no declared anchor says why in `unplaced`.
 * Every field beside the wait is optional and additive: supervisors of other
 * revisions write and read this receipt across a handoff. */
export type ReportedDiskWait=TemporaryDiskWait&{unplaced?:string;reclamation?:WaitReclamation;
  /** Set when its supervisor was named no reclaim capability: nothing reclaims while it waits. */
  unreclaimed?:'no reclaim capability'};

/** The full check's reclamation while its candidate waits for disk: main's
 * code reclaims the approved kinds on the wait's filesystem through
 * `capacity` (the machine's pool), on that filesystem's first wait and at
 * most every RECLAIM_AGAIN_MS after, as a waiting admission does. Held trees
 * and current build output stay by reclamation's own guards. */
export function waitReclaimer(capacity:()=>DiskCapacity,clock:Pick<HostObservations,'now'|'wallNow'>,log:(line:string)=>void){
  const reclaimedAt=new Map<string,number>();
  return (wait:TemporaryDiskWait,filesystem:string):WaitReclamation|undefined=>{
    const last=reclaimedAt.get(filesystem);
    if(last!==undefined&&clock.now()-last<RECLAIM_AGAIN_MS)return undefined;
    reclaimedAt.set(filesystem,clock.now());
    try{
      const report=capacity().reclaim(wait.path);
      if(!report)return undefined;
      log(`full check disk reclamation on ${filesystem} for ${wait.what}:${describeReclamation(report)||' nothing to reclaim'}`);
      return {at:new Date(clock.wallNow()).toISOString(),
        removed:report.removed.map(({root,kind,allocatedBytes})=>({root,kind,allocatedBytes})),
        kept:report.kept.map(({root,reason})=>({root,reason}))};
    }catch(error){
      log(`full check disk reclamation on ${filesystem} for ${wait.what} failed: ${message(error)}`);
      return undefined;
    }
  };
}

/** The filesystem a wait waits on, by its DISK_FLOORS anchor: the one its
 * writer recorded, else this boot's mapping of its device. A device no
 * declared floor maps is named, never placed on '/'. */
export function waitAnchor(wait:TemporaryDiskWait,anchorOf:(device:string)=>string|undefined):{anchor:string}|{unplaced:string}{
  if(wait.anchor)return {anchor:wait.anchor};
  if(wait.device===undefined)return {unplaced:'its writer recorded no device (historical)'};
  const anchor=anchorOf(wait.device);
  return anchor?{anchor}:{unplaced:`device ${wait.device} maps to no declared disk floor (DISK_FLOORS)`};
}

const gibText=(bytes:number)=>(bytes/2**30).toFixed(1)+' GiB';

export function describeFullCheckDiskWait(wait:ReportedDiskWait):string{
  const filesystem=`filesystem ${wait.mount??'unknown (historical)'}, device ${wait.device??'unknown (historical)'}`;
  const reclaimed=wait.reclamation;
  const reclamation=reclaimed?`; reclaimed ${gibText(reclaimed.removed.reduce((sum,row)=>sum+row.allocatedBytes,0))} in ${reclaimed.removed.length} removal(s) at ${reclaimed.at}`
    +`${reclaimed.kept.length?`, kept ${reclaimed.kept.length}: ${reclaimed.kept.slice(0,3).map(row=>`${row.root} (${row.reason})`).join(', ')}${reclaimed.kept.length>3?', ...':''}`:''}`
    : wait.unreclaimed?`; ${wait.unreclaimed}`:'';
  return `${describeDiskWait(wait)}; ${filesystem}; since ${wait.since}${wait.unplaced?` (${wait.unplaced})`:''}${reclamation}`;
}
