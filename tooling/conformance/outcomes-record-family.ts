import assert from 'node:assert/strict';

import {join,relative} from 'node:path';
import {fileURLToPath} from 'node:url';
import {digestSources,type RecordFamily} from '../records/recorder-core.ts';
import {wholeRow,mergeWhole} from '../records/recorder-format.ts';
import {acceptedChange,improves,type OutcomeTransition} from '../conformance/outcome-transition.ts';
const SOURCE_ROOT=fileURLToPath(new URL('../..',import.meta.url));
const outcomesRecorder = fileURLToPath(new URL('./outcomes-check.ts',import.meta.url));
const label=(transition:Pick<OutcomeTransition,'word'>)=>improves(transition)?'improved':'refuses differently';
import {outcomeFixtures,OUTCOME_HARNESS_INPUTS} from './outcomes-project.ts';
import {outcomeInventory,RECORD,judge} from './outcomes-verdict.ts';
import {outcomesRecord} from '../records/record-paths.ts';

export function createOutcomesFamily(observed={
  fixtures:outcomeFixtures,
  inventory:outcomeInventory,
  sources:(root:string,names:readonly string[])=>digestSources(root,names.map(name=>({name,paths:[name],except:`${name}/${RECORD}`}))),
}):RecordFamily{return {
 pending:root=>{const directory=join(root,'tests/outcomes');return observed.inventory(directory,observed.fixtures(directory)).pending.map(name=>({name:`tests/outcomes/${name}`,record:outcomesRecord(name)}));},
 files:root=>observed.fixtures(join(root,'tests/outcomes')).map(outcomesRecord),
 records:row=>/^tests\/outcomes\/[^/]+$/.test(row.case)?[outcomesRecord(row.case.slice('tests/outcomes/'.length))]:[],
 runs:(pending,_run,selected)=>[[relative(SOURCE_ROOT,outcomesRecorder),'--record-pending',
   ...(selected ? pending.map(one=>one.name.slice('tests/outcomes/'.length)) : [])]],
 audit:(file,before,after,pending)=>{const fixture=file.slice(0,-`/${RECORD}`.length),now=JSON.parse(after);if(before===null){assert.ok(pending.has(fixture),`${file} was written for ${fixture}, which was not pending`);return [`${fixture} ${now.category} (pending)`];}const was=JSON.parse(before),change=judge(was,now);assert.ok('loud' in change&&acceptedChange(change),`${file} was rewritten, and the ratchet does not accept it`);return [`${fixture} ${was.category} -> ${now.category} (${label(change)})`];},
 rows:()=>null,validate:wholeRow,merge:mergeWhole,
 changes:(kind,file,before,after)=>{const name=file.slice(0,-`/${RECORD}`.length);return [{kind,record:file,case:name,key:name,before,after}];},
 harnessInputs:[...OUTCOME_HARNESS_INPUTS,outcomesRecorder,fileURLToPath(new URL('./outcomes-verdict.ts',import.meta.url))]
   .map(path=>relative(SOURCE_ROOT,path)),
 sourceDigests:observed.sources,
};}

export const outcomesFamily=createOutcomesFamily();
