import assert from 'node:assert/strict';
import {test} from 'node:test';
import {mkdirSync,writeFileSync} from 'node:fs';
import {dirname,join} from 'node:path';
import {testScratch} from './test-scratch.ts';
import {fixtureEnvironment} from './test-environment.ts';
import {spawnTest} from './test-wait.ts';
import {gitArguments} from './git-arguments/main.ts';
import {withPackageManager} from '../inputs/package-manager.ts';
import {installDependencies,installationCatalogTrust} from '../inputs/dependency-inputs.ts';
import {oracleWorkspaceEnvironment,privateDependencyCache} from '../differential/oracle-workspace-fixture.ts';

test('final selection retains library, own-library, dev and launched-bin declared bytes through a real Cargo workspace',async t=>{
  const root=testScratch(t,'rust-linked-final-selection'),env=fixtureEnvironment(t);
  const shared=testScratch(t,'rust-linked-install-store');
  mkdirSync(join(shared,'.git'));
  const dependencyEnv=oracleWorkspaceEnvironment(t,privateDependencyCache(t,shared),env);
  const put=(path:string,body:string)=>{mkdirSync(dirname(join(root,path)),{recursive:true});writeFileSync(join(root,path),body);};
  put('Cargo.toml','[workspace]\nmembers=["app","normal","dev"]\nresolver="3"\n');
  const packageText=(name:string)=>'[package]\nname="'+name+'"\nversion="0.0.0"\nedition="2021"\nautotests=false\n[lib]\npath="lib.rs"\ntest=false\ndoctest=false\n';
  for(const name of ['app','normal','dev']){put(name+'/Cargo.toml',packageText(name));put(name+'/lib.rs','');}
  put('app/Cargo.toml',packageText('app')+'[[bin]]\nname="app-bin"\npath="main.rs"\ntest=false\n[[test]]\nname="integration"\npath="tests/integration.rs"\n[dependencies]\nrenamed_normal={package="normal",path="../normal"}\n[dev-dependencies]\ndev={path="../dev"}\n');
  put('app/main.rs','fn main(){}');put('app/tests/integration.rs','');
  for(const name of ['own','normal','dev','bin','unread'])put('docs/'+name+'.ts','// old\nconstant\n');
  put('tooling/empty.test.ts','');put('tooling/gate/tooling-test-exclusions.json','[]');
  put('tooling/gate/all.sh',`#!/bin/sh
if [ "$1" = --list ]; then printf '%s\\n' tests addons tooling; exit; fi
step "tests" true
step "addons" true
step "tooling" node tooling/empty.test.ts
`);
  put('tooling/gate/run.mjs','if(step.name === "addons" && plan.includes("tests")) e.NTS_ADDON_EMITTED = "output";');
  const target={source:'app/tests/integration.rs',name:'integration',kind:['test']};
  const reader=(source:string,path:string)=>({source,declarations:{imports:[],assets:[{kind:'file',path}]}});
  put('tooling/gate/rust-runtime-inputs.json',JSON.stringify({version:1,targets:[{target,declarations:{imports:[],assets:[]}}],readers:[
    reader('app/lib.rs','../docs/own.ts'),reader('app/main.rs','../docs/bin.ts'),reader('normal/lib.rs','../docs/normal.ts'),reader('dev/lib.rs','../docs/dev.ts'),
  ]}));
  const git=(args:string[])=>{const result=spawnTest('git',gitArguments(args),{cwd:root,env,encoding:'utf8'});assert.equal(result.status,0,result.stderr);};
  const node=(source:string)=>{const result=spawnTest(process.execPath,['--input-type=module','-e',source],{cwd:root,env,encoding:'utf8'});assert.equal(result.status,0,result.stdout+result.stderr);return result.stdout;};
  const url=(path:string)=>JSON.stringify(new URL(path,import.meta.url).href);
  put('package.json',JSON.stringify({name:'rust-linked-install-control',private:true,packageManager:'pnpm@10.15.0'}));
  put('pnpm-lock.yaml',"lockfileVersion: '9.0'\nsettings:\n  autoInstallPeers: true\n  excludeLinksFromLockfile: false\nimporters:\n  .: {}\n");
  put('.gitignore','node_modules/\n');
  git(['init','-q','-b','main']);git(['add','.']);
  await withPackageManager(root,{},manager=>manager.run(['install','--offline','--lockfile-only','--ignore-scripts']));
  await installDependencies(shared,root,{env:dependencyEnv});
  const catalog=installationCatalogTrust(shared,root,dependencyEnv);assert.ok(catalog);
  // Cargo may create a lockfile: acquire it once through its owner and track it.
  node(`import {cargoRuntimeTargets} from ${url('./cargo-inputs.ts')};cargoRuntimeTargets(process.cwd());`);git(['add','.']);
  git(['commit','-qm','declared inherited readers']);
  const result=JSON.parse(node(`import {owed,gateSteps} from ${url('./owed.mjs')};
const trust={acceptedRustRecordBlob:null,dependencyCatalog:${JSON.stringify(catalog)}};
const choose=name=>gateSteps(owed([{path:'docs/'+name+'.ts',before:'// old\\nconstant\\n',after:'// new\\nconstant\\n',sameMode:true}],trust));
console.log(JSON.stringify({steps:Object.fromEntries(['own','normal','dev','bin','unread'].map(name=>[name,choose(name)]))}));`)) as {steps:Record<string,string[]>};
  const selected=result.steps;
  for(const name of ['own','normal','dev','bin'])for(const step of ['tests','addons'])assert.ok(selected[name]!.includes(step),name+' retains '+step);
  for(const step of ['tests','addons'])assert.ok(!selected.unread!.includes(step),'unread comment keeps precision: '+step);
});
