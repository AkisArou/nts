// Git owns the task's checkout; this separate record owns who holds it: the
// task's worker is attached, or has detached. Presence decides no disk
// admission. Reclamation may offer a detached tree's Cargo output, and still
// proves the tree unused before removing it.
//
// The record is written in its version-1 shape, which every presence reader
// since its introduction parses: a culprit or wide probe at an older commit
// runs its own reader over these records. Version 2 (a detach still waiting
// for its worker to drain) is read, and rewritten as version 1 by
// `migrateWorkerPresence`. Readers never repair state. Unknown state
// protects the tree as attached.
import {lstatSync,readFileSync,rmSync} from 'node:fs';
import {durableRecord} from '../gate/durable-record.ts';
import {assertStateVersion} from '../gate/state-version.ts';

/** `diagnostic` with `recordedBranch`: the record is sound and names another
 * branch than the one checked out. `pool.ts record` repairs only that. */
export type WorkerPresence={state:'attached'|'detached';detachedAt:number|null;diagnostic?:string;recordedBranch?:string;unpublished?:true};
type PresenceRecord={version:1;branch:string;dev:number;ino:number;state:'attached'|'detached';detachedAt:number|null};
/** The version-2 record, read only to be migrated. */
type PendingRecord={version:2;branch:string;dev:number;ino:number;state:'attached'|'detached'|'detach-pending';detachedAt:number|null;
  detachRequest?:{at?:unknown};pendingReason?:string};
/** The newest version a reader here understands; the writer writes version 1. */
const READ_VERSION=2;
export const workerPresenceFile=(tree:string):string=>tree+'.worker.json';
const time=(value:unknown)=>Number.isSafeInteger(value)&&Number(value)>=0;

type PresenceStat={uid:number;dev:number;ino:number;isFile():boolean;isDirectory():boolean;isSymbolicLink():boolean};
export type PresenceStore={
  uid():number|undefined;
  stat(path:string):PresenceStat;
  read(path:string,encoding:'utf8'):string;
  record:typeof durableRecord;
  remove(path:string):void;
};
const livePresenceStore:PresenceStore={uid:()=>process.getuid?.(),stat:lstatSync,read:readFileSync,record:durableRecord,
  remove:path=>rmSync(path,{force:true})};

type Read={presence?:WorkerPresence;migrate?:{branch:string;state:'attached'|'detached';at:number}};
function read(tree:string,branch:string|null,store:PresenceStore):Read{
  const file=workerPresenceFile(tree);
  let recordedBranch:string|undefined;
  try{
    let stat;
    try{stat=store.stat(file);}catch(error){
      if((error as NodeJS.ErrnoException).code==='ENOENT')return {presence:branch===null?undefined:{state:'attached',detachedAt:null,unpublished:true}};
      throw error;
    }
    if(!stat.isFile()||stat.isSymbolicLink()||stat.uid!==store.uid())throw Error('not an owned regular record');
    const row=JSON.parse(store.read(file,'utf8')) as PresenceRecord|PendingRecord;
    assertStateVersion(row,READ_VERSION,file);
    if(![1,2].includes(row?.version)||typeof row.branch!=='string'||!row.branch||!Number.isSafeInteger(row.dev)||!Number.isSafeInteger(row.ino))throw Error('invalid worker presence');
    const root=store.stat(tree);
    if(!root.isDirectory()||root.isSymbolicLink()||root.dev!==row.dev||root.ino!==row.ino)throw Error('worker presence belongs to another worktree');
    const recorded=branch===row.branch?{}:{recordedBranch:row.branch};
    if(branch!==null&&row.branch!==branch){
      recordedBranch=row.branch;
      throw Error('branch changed without presence publication: record names '+row.branch+', tree holds '+branch+'; `pool.ts record '+tree+'` makes the record follow it');
    }
    if(row.state==='detach-pending'){
      // A detach its requester asked for: it no longer waits on anything.
      const at=row.version===2&&time(row.detachRequest?.at)?Number(row.detachRequest!.at):null;
      if(at===null)throw Error('invalid worker presence');
      return {presence:{state:'detached',detachedAt:at,...recorded},migrate:{branch:row.branch,state:'detached',at}};
    }
    if(!['attached','detached'].includes(row.state)||!(row.state==='detached'?time(row.detachedAt):row.detachedAt===null))throw Error('invalid worker presence');
    return {presence:{state:row.state,detachedAt:row.detachedAt,...recorded},...(row.version===2?{migrate:{branch:row.branch,state:row.state,at:row.detachedAt??0}}:{})};
  }catch(error){return {presence:{state:'attached',detachedAt:null,recordedBranch,diagnostic:file+': '+(error instanceof Error?error.message:String(error))}};}
}

/** Checked-out branches without a record retain the legacy attached default. */
export function workerPresence(tree:string,branch:string,store?:PresenceStore):WorkerPresence;
export function workerPresence(tree:string,branch:string|null,store?:PresenceStore):WorkerPresence|undefined;
export function workerPresence(tree:string,branch:string|null,store=livePresenceStore):WorkerPresence|undefined{return read(tree,branch,store).presence;}

/** Caller holds the pool operation owner. `now` is when a detach happened. */
export function writeWorkerPresence(tree:string,branch:string,state:WorkerPresence['state'],now:number,store=livePresenceStore):void{
  const file=workerPresenceFile(tree),root=store.stat(tree);
  if(!root.isDirectory()||root.isSymbolicLink())throw Error('invalid worker tree: '+tree);
  assertWorkerPresenceWritable(tree,store);
  store.record(file,{version:1,branch,dev:root.dev,ino:root.ino,state,detachedAt:state==='detached'?now:null} satisfies PresenceRecord);
}

/** Refuses a record from a writer newer than this reader. */
export function assertWorkerPresenceWritable(tree:string,store=livePresenceStore):void{
  let text:string;
  try{text=store.read(workerPresenceFile(tree),'utf8');}catch(error){if((error as NodeJS.ErrnoException).code==='ENOENT')return;throw error;}
  let value:unknown;try{value=JSON.parse(text);}catch(error){if(error instanceof SyntaxError)return;throw error;}
  assertStateVersion(value,READ_VERSION,workerPresenceFile(tree));
}

/** Rewrites a version-2 record in the version-1 shape every reader parses; a
 * pending detach becomes the detach it requested. Caller holds the pool
 * operation owner. Returns whether it rewrote the record. */
export function migrateWorkerPresence(tree:string,branch:string,store=livePresenceStore):boolean{
  const {migrate}=read(tree,branch,store);
  if(!migrate)return false;
  writeWorkerPresence(tree,migrate.branch,migrate.state,migrate.at,store);
  return true;
}

/** Whether the tree's record is version 2, for `migrateWorkerPresence`. */
export function migrationPending(tree:string,branch:string,store=livePresenceStore):boolean{return read(tree,branch,store).migrate!==undefined;}

/** Ending the Git hold ends its presence too, under the same pool lock. */
export function removeWorkerPresence(tree:string,store=livePresenceStore):void{
  assertWorkerPresenceWritable(tree,store);
  store.remove(workerPresenceFile(tree));
}
