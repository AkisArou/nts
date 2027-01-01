import assert from 'node:assert/strict';
import {existsSync,readFileSync} from 'node:fs';
import {join,relative} from 'node:path';
import {fileURLToPath} from 'node:url';
import {type RecordFamily} from '../records/recorder-core.ts';
import {auditLines,lineRows,changedLines,validateLine} from '../records/recorder-format.ts';

const SOURCE_ROOT=fileURLToPath(new URL('../..',import.meta.url));
import {TEST262_SLICES,TEST262_RECORDS,BACKENDS} from '../records/record-paths.ts';
import {mergeTest262Record,parseTest262Row} from './test262-record.ts';
import {createHash} from 'node:crypto';
import {harnessInputs,includesOf} from './project.ts';
function test262Slice(record: string): { backend: string; under: string } | null {
  const found = /^results\/test262\/([a-z]+)\/([a-z]+)\.tsv$/.exec(record);
  const under = found ? (TEST262_SLICES as Record<string, string>)[found[2]!] : undefined;
  return found && under && (BACKENDS as readonly string[]).includes(found[1]!) ? { backend: found[1]!, under } : null;
}



export const test262Family:RecordFamily={
pending:()=>[],listedPending:true,pendingFromDelta:true,
 files:()=>TEST262_RECORDS,records:()=>TEST262_RECORDS,
 runs:pending=>[...Map.groupBy(pending,one=>one.record)].sort(([a],[b])=>a.localeCompare(b)).flatMap(([record,listed])=>{const where=test262Slice(record);if(!where)return [];const cases=[...new Set(listed.map(one=>one.name))].sort();return [[relative(SOURCE_ROOT,fileURLToPath(new URL('./conformance262.ts',import.meta.url))),'--suite','test262','--backend',where.backend,'--under',where.under,'--record-pending',record,'--repeats','3',...cases.flatMap(name=>['--case',name])]];}),
 merge:(_file,text,rows)=>{assert.ok(text!==null,'there is no such record; a test262 record is written whole by a full --record');return mergeTest262Record(text,new Map(rows.map(row=>{const one=parseTest262Row(row.after);return [one.path,{outcome:one.outcome,detail:one.detail}];})));},
 harnessInputs:[...harnessInputs(), ...[new URL('./conformance262.ts',import.meta.url),new URL('./attempt262-worker.ts',import.meta.url),
   new URL('./test262-record.ts',import.meta.url)].map(input=>relative(SOURCE_ROOT,fileURLToPath(input)))],
 sourceDigests(root,names){
  const suite=join(root,'third_party/test262'), hash=(bytes:string|Buffer)=>createHash('sha256').update(bytes).digest('hex');
  const includes=new Map<string,string|null>();
  return new Map(names.map(name=>{
   const file=join(suite,name);
   if(!existsSync(file))return [name,null];
   const source=readFileSync(file), entries:Array<[string,string|null]>=[[name,hash(source)]];
   for(const include of includesOf(source.toString('utf8'))){
    if(!includes.has(include)){
     const path=join(suite,'harness',include);
     includes.set(include,existsSync(path)?hash(readFileSync(path)):null);
    }
    entries.push([include,includes.get(include)!]);
   }
   return [name,hash(JSON.stringify(entries))];
  }));
 },
rows:(_file,text)=>lineRows(text).rows,
 changes:(kind,file,before,after)=>changedLines(kind,file,before,after,lineRows),
 validate:(row,bad)=>validateLine(row,lineRows,bad),
 lineHeader:true,
audit:(file,before,after,pending)=>auditLines(file,before,after,pending,{rows:lineRows,accepted:(before,after)=>{return parseTest262Row(before).outcome==='fail'&&parseTest262Row(after).outcome==='pass'?'fail -> pass (improved)':null;},fixedComments:true}),

};
