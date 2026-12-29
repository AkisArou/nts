import assert from 'node:assert/strict';
import {mkdirSync,writeFileSync} from 'node:fs';
import {dirname,join} from 'node:path';
import {test} from 'node:test';
import {pathToFileURL} from 'node:url';
import {CorpusRegionEscape,inCorpusRegion} from './corpus-region.ts';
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
const read=(root:string,mode:'declared'|undefined,role:ProjectRole='compiled-program',config='tests/p/tsconfig.json')=>{
  const graph=moduleGraph({sourceRoot:root,...(mode?{declaredCorpus:true}:{})});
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
});

test('a declared corpus project builds no Program; an ordinary read builds one, and a type check always does',t=>{
  const root=corpusTree(t,'corpus-declared');
  const declared=read(root,'declared');
  assert.ok(declared.includes('tests/p/tsconfig.json')&&declared.includes('tests/p/src/main.ts'),'its config and roots stay placed');
  assert.ok(!declared.includes('tests/p/src/dep.ts'),'an import only its Program resolves is not read');
  assert.ok(read(root,undefined).includes('tests/p/src/dep.ts'));
  assert.ok(read(root,'declared','type-check').includes('tests/p/src/dep.ts'),'a type-check project is not a corpus project');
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
