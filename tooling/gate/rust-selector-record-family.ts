import assert from 'node:assert/strict';
import {existsSync,readFileSync} from 'node:fs';
import {join,relative} from 'node:path';
import {fileURLToPath} from 'node:url';
import {type RecordFamily} from '../records/recorder-core.ts';
import {wholeRow,mergeWhole} from '../records/recorder-format.ts';

const SOURCE_ROOT=fileURLToPath(new URL('../..',import.meta.url));
import {RUST_SELECTOR_CASE,rustSelectorDeltaConflict,rustSelectorPending,rustSelectorSourceKey,runWritesArguments} from './rust-selector-write.ts';
import {RUST_SELECTOR_RECORD,parseRustSelectorRecord,MAX_RUST_SELECTOR_RECORD_BYTES} from './rust-selector-record.ts';

type SelectorRecordReads={
  read(path:string):string|null;
  exists(path:string):boolean;
  pending:typeof rustSelectorPending;
  sourceKey:typeof rustSelectorSourceKey;
};

export function selectorRecordFamily({read,exists,pending,sourceKey}:SelectorRecordReads):RecordFamily{return {
 pending:(root,run)=>pending(root,run.written)?[{name:RUST_SELECTOR_CASE,record:RUST_SELECTOR_RECORD}]:[],
 files:()=>[RUST_SELECTOR_RECORD],records:row=>row.case===RUST_SELECTOR_CASE?[RUST_SELECTOR_RECORD]:[],
 runs:(_pending,run)=>[[relative(SOURCE_ROOT,fileURLToPath(new URL('./rust-selector-write.ts',import.meta.url))),'--write',...runWritesArguments(run.written)]],
 audit:(file,_before,after,pending)=>{assert.equal(file,RUST_SELECTOR_RECORD);assert.ok(pending.has(RUST_SELECTOR_CASE),'Rust selector refresh was not pending');assert.ok(Buffer.byteLength(after)<=MAX_RUST_SELECTOR_RECORD_BYTES,'Rust selector record exceeds committed size budget');parseRustSelectorRecord(JSON.parse(after) as unknown);return [RUST_SELECTOR_CASE+' (pending projection)'];},
 rows:()=>null,validate:wholeRow,merge:mergeWhole,
 changes:(kind,file,before,after)=>[{kind,record:file,case:RUST_SELECTOR_CASE,key:RUST_SELECTOR_CASE,before,after}],
 sourceDigests:(root,_names,run)=>{const text=read(join(root,RUST_SELECTOR_RECORD));return new Map([[RUST_SELECTOR_CASE,text===null?null:sourceKey(root,text,run.written)??null]]);},
 sourceAtApply:(root,row)=>sourceKey(root,row.after),
 conflict:(root,row,others)=>rustSelectorDeltaConflict(root,row.after,others,exists),
};}

export const rustSelectorFamily=selectorRecordFamily({
  read:path=>existsSync(path)?readFileSync(path,'utf8'):null,
  exists:existsSync,
  pending:rustSelectorPending,sourceKey:rustSelectorSourceKey,
});
