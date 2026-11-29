import assert from 'node:assert/strict';
import {mkdirSync,writeFileSync} from 'node:fs';
import {dirname,join} from 'node:path';
import {test} from 'node:test';
import {gitArguments} from './git-arguments/main.ts';
import {spawnTest} from './test-wait.ts';
import {testScratch} from './test-scratch.ts';

// The selector's own walk decides what a declared graph may not trust: a
// reader the change newly reaches, through module edges or through a shell
// script's inferred launch, reads its compiled-program projects checked.

const OWED=JSON.stringify(new URL('./owed.mjs',import.meta.url).href);
const CONFIG='{"compilerOptions":{"types":[],"module":"esnext","moduleResolution":"bundler"},"include":["src/main.ts"]}';

/** A repository with one tooling step whose only test is tooling/x.test.ts, and
 * an unreached tooling/new-tool.ts declaring the corpus project tests/p. */
function repository(t:Parameters<typeof testScratch>[0],name:string,test:string,escaping:boolean,testPath:string):string{
  const root=testScratch(t,name);
  const put=(path:string,body:string)=>{mkdirSync(dirname(join(root,path)),{recursive:true});writeFileSync(join(root,path),body);};
  put('Cargo.toml','[package]\nname="corpus-reach"\nversion="0.1.0"\nedition="2021"\n');put('src/lib.rs','');
  put('tooling/gate/all.sh','#!/bin/sh\nif [ "$1" = --list ]; then printf \'%s\\n\' tooling; exit; fi\nstep "tooling" node tooling/runner.ts\n');
  put('tooling/runner.ts','');put('tooling/gate/run.mjs','');put('tooling/gate/tooling-test-exclusions.json','[]');
  put('tooling/gate/reader-inputs/main.ts',"export const projectConfig=(url,role)=>({kind:'project-config',role,url});\n");
  put('tests/p/tsconfig.json',CONFIG);put('tests/p/src/main.ts','import {x} from "./dep";\nexport {x};\n');
  put('tests/p/src/dep.ts',escaping?'export {x} from "../../../tooling/helper";\n':'export const x=1;\n');
  put('tooling/helper.ts','export const x=1;\n');
  put('tooling/new-tool.ts',"import {projectConfig} from './gate/reader-inputs/main.ts';\nprojectConfig(new URL('../tests/p/tsconfig.json',import.meta.url),'compiled-program');\n");
  put('tooling/run-new.sh','#!/bin/sh\nnode tooling/new-tool.ts\n');
  put(testPath,test);
  const git=(...args:string[])=>{const result=spawnTest('git',gitArguments(args),{cwd:root,encoding:'utf8'});assert.equal(result.status,0,result.stderr);};
  git('init','-q');git('add','.');
  return root;
}
/** owed() of a declared question whose only changed path is `changed`: 'accepted' or the refusal. */
function select(root:string,changed:string):string{
  const script=`import {owed} from ${OWED};
try{owed([{path:${JSON.stringify(changed)},added:false,deleted:false}],{acceptedRustRecordBlob:null,dependencyCatalog:null,corpusProjects:'declared',corpusChanges:[${JSON.stringify(changed)}]});console.log('accepted');}
catch(error){console.log(error instanceof Error?error.name+': '+error.message:String(error));}`;
  const result=spawnTest(process.execPath,['--input-type=module','-e',script],{cwd:root,encoding:'utf8'});
  assert.equal(result.status,0,result.stdout+result.stderr);
  return result.stdout.trim().split('\n').at(-1)!;
}

for(const [route,testPath,body] of [
  ['an import','tooling/x.test.ts','import "./new-tool.ts";\n'],
  ["a shell script's inferred launch",'tooling/x.test.ts',"new URL('./run-new.sh',import.meta.url);\n"],
  // The queue never infers through tooling/gate/*.test.mjs; as a changed entry it is still a module.
  ['a gate .test.mjs import','tooling/gate/x.test.mjs','import "../new-tool.ts";\n'],
] as const){
  test(`a test that newly reaches a corpus declaration through ${route} refuses its escape; an in-region project passes declared`,t=>{
    const escaping=repository(t,'corpus-reach-escaping',body,true,testPath);
    assert.match(select(escaping,testPath),/^CorpusRegionEscape: corpus project tests\/p\/tsconfig.json [a-z ]+ tooling\/helper.ts, outside the corpus region/);
    // A change that reaches no new reader trusts the declaration and builds nothing.
    assert.equal(select(escaping,'tooling/runner.ts'),'accepted');
    // Control: the same reach of a reader whose project stays in the region.
    assert.equal(select(repository(t,'corpus-reach-clean',body,false,testPath),testPath),'accepted');
  });
}
