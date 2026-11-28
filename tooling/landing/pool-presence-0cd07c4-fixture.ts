// Frozen: the worker presence reader of commit 0cd07c4baf18 (the reader
// d96dc0f6c0 introduced on 11-20, unchanged until df403e4ee7), copied as it
// was so a test can run a pre-change probe's reader over the records this
// commit's writer leaves. Never edit it to pass: it stands for code that
// already ran on this machine. Its writer and remover are not copied.
import {lstatSync,readFileSync} from 'node:fs';
import {assertStateVersion} from '../gate/state-version.ts';

export type WorkerPresence={state:'attached'|'detached';detachedAt:number|null;diagnostic?:string};
type PresenceRecord={version:1;branch:string;dev:number;ino:number;state:'attached'|'detached';detachedAt:number|null};
export const workerPresenceFile=(tree:string):string=>tree+'.worker.json';

/** One fail-closed reader for status, disk promises and deletion eligibility. */
export function workerPresence(tree:string,branch:string):WorkerPresence{
  const file=workerPresenceFile(tree);
  try{
    let stat;
    try{stat=lstatSync(file);}catch(error){
      if((error as NodeJS.ErrnoException).code==='ENOENT')return {state:'attached',detachedAt:null};
      throw error;
    }
    if(!stat.isFile()||stat.isSymbolicLink()||stat.uid!==process.getuid?.())throw Error('not an owned regular record');
    const row=JSON.parse(readFileSync(file,'utf8')) as PresenceRecord;
    assertStateVersion(row,1,file);
    if(row?.version!==1||typeof row.branch!=='string'||!row.branch||!Number.isSafeInteger(row.dev)||!Number.isSafeInteger(row.ino)
      ||!['attached','detached'].includes(row.state)||!(row.state==='attached'?row.detachedAt===null:Number.isSafeInteger(row.detachedAt)&&row.detachedAt!>=0))throw Error('invalid worker presence');
    const root=lstatSync(tree);
    if(!root.isDirectory()||root.isSymbolicLink()||root.dev!==row.dev||root.ino!==row.ino||row.branch!==branch)throw Error('worker presence belongs to another branch or worktree');
    return {state:row.state,detachedAt:row.detachedAt};
  }catch(error){return {state:'attached',detachedAt:null,diagnostic:file+': '+(error instanceof Error?error.message:String(error))};}
}

