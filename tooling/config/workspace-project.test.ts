import assert from 'node:assert/strict';
import {dirname,join,relative,resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {beforeEach,test} from 'node:test';
import {fileInput,moduleMembers,projectConfig,type InputEntry} from '../gate/reader-inputs/main.ts';
import {covering,owed} from '../gate/owed.mjs';
import {selectorFixture} from '../gate/selector-observations-fixture.ts';
import {withWorkspaceProject} from './workspace-project.ts';
import {forbidLiveCalls} from '../gate/pure-test-fixture.ts';
import {commentsOnly} from '../gate/comment-changes.ts';
import {buildVirtualProject,spawnVirtualCompiler} from '../gate/typescript-build-fixture.ts';

// Load the pinned scanner before the tests prohibit observation and command I/O.
assert.ok(commentsOnly('fixture.ts','// first\nlet x;','// second\nlet x;'));
beforeEach(t=>forbidLiveCalls(t,{
  spawn:spawnVirtualCompiler,
}));

const source='/virtual/config/repo',home='/virtual/config/home';
const namespace=join(source,'tests/workspace');
const project=projectConfig(pathToFileURL(join(namespace,'tsconfig.solution.json')),'compiled-program');
const external='support/external.d.ts';
const inputs:InputEntry[]=[moduleMembers(pathToFileURL(namespace+'/'),'nts.config.ts',{data:true}),
  {kind:'file',url:fileInput(pathToFileURL(join(source,external)))}];

function fixture(broken=false){
  const roots='interface Array<T> {} interface Boolean {} interface CallableFunction {} interface Function {} interface IArguments {} interface NewableFunction {} interface Number {} interface Object {} interface RegExp {} interface String {}';
  const files=new Map<string,string>();
  const put=(name:string,value:string|object)=>files.set(join(source,name),typeof value==='string'?value:JSON.stringify(value));
  put('tests/workspace/tsconfig.solution.json',{files:[],references:[{path:'lib'},{path:'app'}]});
  put('tests/workspace/tsconfig.base.json',{files:['globals.d.ts'],compilerOptions:{target:'ESNext',module:'ESNext',moduleResolution:'bundler',strict:true,allowImportingTsExtensions:true,types:[],noLib:true}});
  put('tests/workspace/globals.d.ts',roots);
  put('tests/workspace/lib/tsconfig.json',{extends:'../tsconfig.base.json',compilerOptions:{composite:true,declaration:true,emitDeclarationOnly:true,outDir:'.types',rootDir:'src'},include:['src']});
  put('tests/workspace/lib/src/index.ts',broken?'import {native} from "c:binding"; export const answer:number="wrong";\n':'export const answer:number=42;\n');
  put('tests/workspace/app/tsconfig.json',{extends:'../tsconfig.base.json',compilerOptions:{composite:true,noEmit:true},references:[{path:'../lib'}],include:['src']});
  put('tests/workspace/app/src/main.ts','import {answer} from "../../lib/src/index.ts"; export const result=answer;\n');
  put('tests/workspace/app/metadata.txt','a real tracked sibling\n');
  put(external,'declare module "external:types" { export type Value=number; }\n');
  const tracked=[...files.keys()];
  let temporary:string|undefined;
  const storage:NonNullable<Parameters<typeof withWorkspaceProject>[4]>={
    home:()=>home,requestedTemporary:()=>join(home,'.cache/selected'),
    create(parent){
      assert.equal(parent,join(home,'.cache/selected'));
      assert.equal(temporary,undefined);
      return temporary=join(parent,'workspace-1');
    },
    realpath(path){assert.equal(path,source);return path;},
    stage(declared,root,from){
      assert.equal(from,source);assert.equal(root,join(temporary!,'source'));
      assert.equal(declared[0],inputs[0]);
      assert.ok(declared.length===1||declared[1]===inputs[1]);
      for(const path of tracked){
        if(path.startsWith(namespace+'/')||declared.length===2&&path===join(source,external))
          files.set(join(root,relative(from,path)),files.get(path)!);
      }
    },
    remove(path){
      assert.equal(path,temporary);
      for(const name of files.keys())if(name.startsWith(path+'/'))files.delete(name);
      temporary=undefined;
    },
  };
  return {files,storage,sourceFiles:()=>[...files].filter(([path])=>path.startsWith(source+'/'))};
}

test('a real referenced build writes only in the private project tree',async()=>{
  const {files,storage,sourceFiles}=fixture();
  files.set(join(namespace,'lib/src/index.ts'),'/// <reference path="../../../../support/external.d.ts" />\nexport const answer=43;\n');
  files.set(join(namespace,'app/tsconfig.tsbuildinfo'),'ignored source build cache\n');
  const before=sourceFiles();
  let temporary='';
  await withWorkspaceProject(project,inputs,source,async workspace=>{
    temporary=dirname(workspace.root);
    assert.equal(files.get(join(workspace.root,'tests/workspace/app/metadata.txt')),'a real tracked sibling\n');
    assert.equal(files.has(join(workspace.root,'tests/workspace/app/tsconfig.tsbuildinfo')),false,'ignored source cache is not staged');
    assert.equal(files.get(join(workspace.root,external)),files.get(join(source,external)),'declared external bytes retain repository-relative layout');
    await Promise.resolve();
    const result=buildVirtualProject(files,workspace);
    assert.equal(result.status,0,result.diagnostics.join('\n'));
    assert.match(files.get(join(workspace.root,'tests/workspace/lib/.types/index.d.ts'))??'',/answer = 43/,'the compiler sees dirty tracked bytes');
    assert.ok(files.has(join(workspace.root,'tests/workspace/app/tsconfig.tsbuildinfo')),'the real build emitted incremental state');
    assert.notEqual(workspace.root,source);
    assert.deepEqual(sourceFiles(),before);
  },storage);
  assert.ok(temporary);
  assert.ok(![...files.keys()].some(path=>path.startsWith(temporary+'/')),'the build tree is drained before cleanup');
  assert.deepEqual(sourceFiles(),before);
  await withWorkspaceProject(project,inputs.slice(0,1),source,workspace=>{
    const result=buildVirtualProject(files,workspace);
    assert.notEqual(result.status,0,'an undeclared external reference cannot silently read the source tree');
    assert.match(result.diagnostics.join('\n'),/6053.*external\.d\.ts.*not found/);
  },storage);
  assert.deepEqual(sourceFiles(),before);
});

test('the scratch build preserves actual compiler diagnostics and binding refusals',async()=>{
  const baseline=fixture(true),{files,storage,sourceFiles}=fixture(true),before=sourceFiles();
  const expected=buildVirtualProject(baseline.files,{root:source,project:resolve(namespace,'tsconfig.solution.json')});
  const actual=await withWorkspaceProject(project,inputs,source,workspace=>buildVirtualProject(files,workspace),storage);
  assert.notEqual(expected.status,0);
  assert.match(expected.diagnostics.join('\n'),/2322/);
  assert.match(expected.diagnostics.join('\n'),/Cannot find module 'c:binding'/);
  assert.deepEqual(actual,expected,'the same project produces the same diagnostics in private storage');
  assert.deepEqual(sourceFiles(),before);
});

test('editing the audit external program inputs owes config through its reader rule',()=>{
  const paths=['runtime/native/libc.d.ts','runtime/native/scalars.d.ts'];
  const observations=selectorFixture(Object.fromEntries(paths.map(path=>[path,['config']])),path=>path.startsWith('runtime/'));
  for(const path of paths){
    const before='declare const previousInput: unique symbol;\n';
    const rules=owed([{path,before,after:before+'declare const changedExternalInput: unique symbol;\n',sameMode:true}],undefined,observations);
    assert.ok(covering(observations.graph.reach,path).has('config'),path+' is a declared config input');
    assert.ok(rules.find(row=>row.name==='an input to what a gate step runs')?.steps.some((step:string)=>step==='config'),
      path+' changes the reader obligation');
  }
});
