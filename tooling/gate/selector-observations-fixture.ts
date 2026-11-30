import {createRequire} from 'node:module';
import {readFileSync} from 'node:fs';
import {join,relative} from 'node:path';
import {fileURLToPath,pathToFileURL} from 'node:url';
import {moduleGraph} from './module-closure.ts';
import {executableModuleSource} from './reader-inputs/main.ts';
import {inspectSourceBatches} from './source-facts.ts';
import {rulesFor} from './owed.mjs';
import {rustTargetReach} from './rust-target-reach.ts';
import type {SelectorObservations} from './owed.mjs';

/** The live selector in owed.test.mjs verifies these observations. */
export const stockSelectorFacts={
  jvm:{
    'tooling/jvm/member-name.ts':['tests','on-device','interop'],
    'tooling/android/module-initializer.sh':['tests','on-device'],
  },
  workspace:{
    'runtime/native/libc.d.ts':['config'],
    'runtime/native/scalars.d.ts':['config'],
  },
  acceptedDocumentation:[
    'docs/plan.md',
    'docs/records/notebooks/decisions-log.md',
    'docs/records/notebooks/candidate.md',
  ],
  documentationReaders:[
    {reader:'tooling/gate/records.ts',path:'docs/records',kind:'data'},
    {reader:'tooling/tasks/audit.ts',path:'docs/plan.md',kind:'module'},
  ],
  documentationReach:{
    plan:{steps:['tooling'],bytes:[],tests:['tooling/tasks/audit.test.ts']},
    notebook:{steps:['primitives','records'],bytes:['records'],tests:[]},
  },
  acceptedDocumentationReaders:['tooling/full-check/count.ts','tooling/full-check/keep.ts'],
} as const;

const notebookDirectory='docs/records/notebooks';
const contains=(parent:string,path:string)=>parent===path||path.startsWith(parent+'/');
const concernsDocumentation=(path:string)=>stockSelectorFacts.acceptedDocumentation.some(doc=>contains(path,doc))
  ||contains(notebookDirectory,path);

/** Read the production source declarations of modules reached by the selector.
 * Keep the source owner on each edge even when several owners owe one step. */
export function documentationReaders(root:string,paths:Iterable<string>){
  const {API}=createRequire(import.meta.url)('typescript/sync') as typeof import('typescript/sync');
  using api=new API({cwd:root});
  function* sources(){
    for(const file of paths)if(executableModuleSource(file)){
      const source=readFileSync(join(root,file),'utf8');
      if(source.includes('URL'))yield {file,source};
    }
  }
  const readers=new Map<string,{reader:string;path:string;kind:string}>();
  inspectSourceBatches(api,sources(),facts=>{
    const readerURL=pathToFileURL(join(root,facts.file));
    for(const asset of facts.moduleDeclarations().assets){
      const path=relative(root,fileURLToPath(new URL(asset.path,readerURL)));
      if(asset.kind==='accepted-revision'||!concernsDocumentation(path))continue;
      const row={reader:facts.file,path,kind:asset.kind};
      readers.set(JSON.stringify(row),row);
    }
  });
  return [...readers.values()].sort((a,b)=>a.reader.localeCompare(b.reader)||a.path.localeCompare(b.path)||a.kind.localeCompare(b.kind));
}

/** The accepted readers must carry zero candidate-tree inputs in these docs. */
export function assertAcceptedDocumentationClosures(root:string):void{
  const graph=moduleGraph({sourceRoot:root});
  try{
    graph.withDescriptions(describe=>{
      for(const reader of stockSelectorFacts.acceptedDocumentationReaders)
        for(const path of describe([reader]).files)
          if(path==='docs/plan.md'||contains('docs/records',path))
            throw Error(`accepted revision reader ${reader} -> ${path} became a candidate-tree input`);
    });
  }finally{graph.close();}
}

export function selectorFixture(readers:Readonly<Record<string,readonly string[]>>={},rustInput:SelectorObservations['rustInput']=()=>false):SelectorObservations{
  const reach=new Map(Object.entries(readers).map(([path,steps])=>[path,new Set(steps)]));
  const empty=()=>new Map(),noReads={covering:()=>new Set<string>()};
  const unexpected=(name:string)=>()=>{throw Error('unexpected selector observation '+name);};
  return {
    graph:{reach,byteReaders:empty(),toolingReach:noReads,toolingHarness:noReads,rustReach:noReads,projectMatches:empty(),
      unavailableInputs:empty(),observationIndex:undefined,projectedIndex:undefined,membershipIndex:undefined,memberships:empty()},
    declared:path=>reach.has(path),rules:rulesFor,rustInput,
    crates:empty,rustSourceCrate:()=>null,rustCompileInputs:empty,cargoWatchProducers:()=>new Set(),dependents:unexpected('dependents'),testDependents:unexpected('test dependents'),
    rustReach:()=>rustTargetReach({packages:[],harnessFiles:empty(),includers:empty(),binaryRuns:empty()}),
    interopInputs:empty,corpusInputs:empty,
    toolingTestStep:unexpected('tooling test placement'),removedProjects:unexpected('removed project inputs'),
  };
}
