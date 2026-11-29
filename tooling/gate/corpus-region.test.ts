import assert from 'node:assert/strict';
import {mkdirSync,writeFileSync} from 'node:fs';
import {dirname,join} from 'node:path';
import {test} from 'node:test';
import {pathToFileURL} from 'node:url';
import {CorpusRegionEscape,corpusProjectsFor,inCorpusRegion} from './corpus-region.ts';
import {moduleGraph} from './module-closure.ts';
import {projectConfig,type ProjectRole} from './reader-inputs/main.ts';
import {testScratch} from './test-scratch.ts';

const OPTIONS='"compilerOptions":{"types":[],"module":"esnext","moduleResolution":"bundler"}';
/** A tree with one corpus project, tests/p: src/main.ts, a root, imports src/dep.ts, which only its Program finds. */
function corpusTree(t:Parameters<typeof testScratch>[0],name:string,files:Record<string,string>={}):string{
  const root=testScratch(t,name);
  const put=(path:string,body:string)=>{mkdirSync(dirname(join(root,path)),{recursive:true});writeFileSync(join(root,path),body);};
  put('tests/p/tsconfig.json',`{${OPTIONS},"include":["src/main.ts"]}`);
  put('tests/p/src/main.ts','import {x} from "./dep";\nexport {x};\n');
  put('tests/p/src/dep.ts','export const x=1;\n');
  for(const [path,body]of Object.entries(files))put(path,body);
  return root;
}
const read=(root:string,mode:'declared'|'checked'|undefined,role:ProjectRole='compiled-program',config='tests/p/tsconfig.json')=>{
  const graph=moduleGraph({sourceRoot:root,...(mode?{corpusProjects:mode}:{})});
  try{return graph.describe([projectConfig(pathToFileURL(join(root,config)),role)]).files;}finally{graph.close();}
};
const escape=(project:string,path:string)=>(error:unknown)=>{
  assert.ok(error instanceof CorpusRegionEscape,String(error));
  assert.equal(error.project,project);assert.equal(error.path,path);
  assert.match(error.message,/outside the corpus region \(tooling\/gate\/corpus-region\.ts\)/);return true;
};

test('the region holds the corpora, runtime, the root configs and the installation inputs, and nothing a tooling-only change touches',()=>{
  for(const path of ['tests/programs/x/src/main.ts','compiler/core/src/lib.rs','benchmarks/cases/fib/case.ts','runtime/native/libc.d.ts',
    'tsconfig.fixtures.json','tsconfig.base.json','package.json','pnpm-lock.yaml','tooling/gate/package.json','node_modules/typescript/lib/lib.d.ts','tests'])
    assert.ok(inCorpusRegion(path),path);
  for(const path of ['tooling/gate/owed.mjs','tooling/tsconfig.json','docs/workflow.md','AGENTS.md','results/x.json','testsuite/x.ts','compilers/x'])
    assert.ok(!inCorpusRegion(path),path);
  const none=new Set<string>();
  assert.equal(corpusProjectsFor(['tooling/gate/owed.mjs','docs/workflow.md'],none),'declared');
  assert.equal(corpusProjectsFor([],none),'declared');
  for(const path of ['tests/programs/x/tsconfig.json','tsconfig.fixtures.json','tooling/x/package.json'])
    assert.equal(corpusProjectsFor(['tooling/gate/owed.mjs',path],none),'checked',path);
  // An installation recipe module is outside the region, but a corpus Program
  // reading an installed package reads through it.
  assert.equal(corpusProjectsFor(['tooling/gate/project-inputs.ts'],new Set(['tooling/gate/project-inputs.ts'])),'checked');
  assert.equal(corpusProjectsFor(['tooling/gate/owed.mjs'],new Set(['tooling/gate/project-inputs.ts'])),'declared');
  assert.equal(corpusProjectsFor(['tooling/gate/owed.mjs'],null),'checked','a catalog that is not current cannot vouch');
  for(const path of ['tooling/gate/all.sh','tooling/conformance/x.py'])assert.equal(corpusProjectsFor([path],none),'checked',path+' launches what the selector only infers');
});

test('a declared corpus project builds no Program; checked and unpoliced reads build one, and a type check always does',t=>{
  const root=corpusTree(t,'corpus-declared');
  const declared=read(root,'declared');
  assert.ok(declared.includes('tests/p/tsconfig.json')&&declared.includes('tests/p/src/main.ts'),'its config and roots stay placed');
  assert.ok(!declared.includes('tests/p/src/dep.ts'),'an import only its Program resolves is not read');
  for(const mode of ['checked',undefined] as const)assert.ok(read(root,mode).includes('tests/p/src/dep.ts'),String(mode));
  assert.ok(read(root,'declared','type-check').includes('tests/p/src/dep.ts'),'a type-check project is not a corpus project');
});

test('a checked corpus Program that imports outside the region refuses, naming the path; an unpoliced graph keeps its reach',t=>{
  const root=corpusTree(t,'corpus-checked-escape',{'tests/p/src/dep.ts':'export {x} from "../../../tooling/helper";\n','tooling/helper.ts':'export const x=1;\n'});
  assert.throws(()=>read(root,'checked'),escape('tests/p/tsconfig.json','tooling/helper.ts'));
  assert.ok(read(root,undefined).includes('tooling/helper.ts'),'the graph without a corpus policy is unchanged');
  // Control: the same import inside the region passes.
  const inside=corpusTree(t,'corpus-checked-inside',{'tests/p/src/dep.ts':'export {x} from "../../shared/helper";\n','tests/shared/helper.ts':'export const x=1;\n'});
  assert.ok(read(inside,'checked').includes('tests/shared/helper.ts'));
});

test('a declared corpus config whose include spans outside the region refuses with no Program, before and after a file there appears; its in-region control stays declared',t=>{
  const spanning=`{${OPTIONS},"include":["src/main.ts","../../tooling/**/*.ts"]}`;
  // Its include lists a directory outside the region: that listing is a read
  // there, so the config refuses before any file outside matches.
  const root=corpusTree(t,'corpus-declared-include',{'tests/p/tsconfig.json':spanning});
  assert.throws(()=>read(root,'declared'),escape('tests/p/tsconfig.json','tooling'));
  // The wrong-accept input: a tooling-only commit adds tooling/x.ts, which the include picks up.
  mkdirSync(join(root,'tooling'),{recursive:true});writeFileSync(join(root,'tooling/x.ts'),'export {};\n');
  assert.throws(()=>read(root,'declared'),escape('tests/p/tsconfig.json','tooling/x.ts'));
  // Control: the same addition beside a config that stays in the region.
  const control=corpusTree(t,'corpus-declared-control',{'tooling/x.ts':'export {};\n'});
  assert.deepEqual(read(control,'declared').filter(path=>path.startsWith('tooling/')),[]);
});

test('declared resolution roots and mappings outside the region refuse before any Program',t=>{
  for(const [name,options,path]of [
    ['paths',`"paths":{"@lib/*":["../../tooling/*"]}`,'tooling'],
    ['typeRoots',`"typeRoots":["../../tooling/types"]`,'tooling/types'],
    ['baseUrl',`"baseUrl":"../../tooling"`,'tooling'],
  ] as const){
    const root=corpusTree(t,'corpus-resolution-'+name,{'tests/p/tsconfig.json':`{"compilerOptions":{"types":[],"module":"esnext","moduleResolution":"bundler",${options}},"include":["src/main.ts"]}`});
    assert.throws(()=>read(root,'declared'),escape('tests/p/tsconfig.json',path),name);
  }
  // Control: a mapping inside the region.
  const inside=corpusTree(t,'corpus-resolution-inside',{'tests/p/tsconfig.json':`{"compilerOptions":{"types":[],"module":"esnext","moduleResolution":"bundler","paths":{"@lib/*":["../shared/*"]}},"include":["src/main.ts"]}`});
  assert.ok(read(inside,'declared').includes('tests/p/src/main.ts'));
});

test('a declared graph builds and checks the corpus project a changed reader declares; an unchanged declaration builds none',t=>{
  const files={
    'tooling/gate/reader-inputs/main.ts':"export const projectConfig=(url,role)=>({kind:'project-config',role,url});\n",
    'tooling/reader.ts':"import {projectConfig} from './gate/reader-inputs/main.ts';\nprojectConfig(new URL('../tests/p/tsconfig.json',import.meta.url),'compiled-program');\n",
    'tests/p/src/dep.ts':'export {x} from "../../../tooling/helper";\n','tooling/helper.ts':'export const x=1;\n'};
  const describe=(root:string,changes?:string[])=>{
    const graph=moduleGraph({sourceRoot:root,corpusProjects:'declared',...(changes?{corpusReaders:new Set(changes)}:{})});
    try{return graph.describe(['tooling/reader.ts']).files;}finally{graph.close();}
  };
  const root=corpusTree(t,'corpus-new-declaration',files);
  // A declaration no change touches was checked by the change that made it.
  for(const changes of [undefined,['tooling/other.ts']])assert.ok(!describe(root,changes).includes('tests/p/src/dep.ts'),String(changes));
  // The change that adds or edits the declaration: its Program is built, and refuses.
  assert.throws(()=>describe(root,['tooling/reader.ts']),escape('tests/p/tsconfig.json','tooling/helper.ts'));
  // Control: the same new declaration of a clean config is built and passes, in a graph that stays declared.
  const clean=corpusTree(t,'corpus-new-declaration-clean',{...files,'tests/p/src/dep.ts':'export const x=1;\n'});
  assert.ok(describe(clean,['tooling/reader.ts']).includes('tests/p/src/dep.ts'));
  assert.ok(!describe(clean,['tooling/other.ts']).includes('tests/p/src/dep.ts'));
});

const READER_INPUTS="export const projectConfig=(url,role)=>({kind:'project-config',role,url});\nexport const projectCatalogue=(url,directory,role)=>({kind:'project-catalogue',url,directory,role});\n";
const ESCAPING={'tests/p/src/dep.ts':'export {x} from "../../../tooling/helper";\n','tooling/helper.ts':'export const x=1;\n'};
const CLEAN={'tests/p/src/dep.ts':'export const x=1;\n'};
const declaredFiles=(root:string,entries:string[],changes:readonly string[],extra:Partial<Parameters<typeof moduleGraph>[0]>={})=>{
  const graph=moduleGraph({sourceRoot:root,corpusProjects:'declared',corpusReaders:new Set(changes),...extra});
  try{return graph.describe(entries).files;}finally{graph.close();}
};

test('a changed declaration source reads every supplied corpus declaration checked; an unchanged one builds none',t=>{
  const source='compiler/x/tests/t.rs',manifest='tooling/gate/rust-runtime-inputs.json';
  const declarations=new Map([[source,{imports:[],assets:[{kind:'project-config' as const,role:'compiled-program' as const,path:'../../../tests/p/tsconfig.json'}]}]]);
  const root=corpusTree(t,'corpus-supplied',{[source]:'',[manifest]:'{}\n',...ESCAPING});
  const extra={declarations,declarationSource:manifest};
  assert.throws(()=>declaredFiles(root,[source],[manifest],extra),escape('tests/p/tsconfig.json','tooling/helper.ts'));
  assert.ok(!declaredFiles(root,[source],['tooling/other.ts'],extra).includes('tests/p/src/dep.ts'));
  // Control: a changed declaration list over a clean project passes.
  const clean=corpusTree(t,'corpus-supplied-clean',{[source]:'',[manifest]:'{}\n',...CLEAN});
  assert.ok(declaredFiles(clean,[source],[manifest],extra).includes('tests/p/src/dep.ts'));
});

test('a changed catalogue line declares its corpus project anew; an unchanged catalogue builds none',t=>{
  const files={'tooling/gate/reader-inputs/main.ts':READER_INPUTS,
    'tooling/reader.ts':"import {projectCatalogue} from './gate/reader-inputs/main.ts';\nprojectCatalogue(new URL('./catalogue.tsv',import.meta.url),'../tests/','compiled-program');\n",
    'tooling/catalogue.tsv':'p\ta\tb\tc\td\n'};
  const root=corpusTree(t,'corpus-catalogue',{...files,...ESCAPING});
  assert.throws(()=>declaredFiles(root,['tooling/reader.ts'],['tooling/catalogue.tsv']),escape('tests/p/tsconfig.json','tooling/helper.ts'));
  assert.ok(!declaredFiles(root,['tooling/reader.ts'],['tooling/other.ts']).includes('tests/p/src/dep.ts'));
  const clean=corpusTree(t,'corpus-catalogue-clean',{...files,...CLEAN});
  assert.ok(declaredFiles(clean,['tooling/reader.ts'],['tooling/catalogue.tsv']).includes('tests/p/src/dep.ts'));
});
