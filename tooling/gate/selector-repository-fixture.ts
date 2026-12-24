import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {existsSync,mkdirSync,readFileSync,rmSync,writeFileSync} from 'node:fs';
import {dirname,join,relative} from 'node:path';
import {fileURLToPath,pathToFileURL} from 'node:url';
import {oracleWorkspaceEnvironment,oracleWorkspaceFixture,privateDependencyCache} from '../differential/oracle-workspace-fixture.ts';
import {installationCatalogState} from '../inputs/dependency-inputs.ts';
import {LINKER_INPUTS} from '../inputs/linker.ts';
import {corporaFixture} from '../bootstrap/corpora-test-fixture.ts';
import {cargoRuntimeTargets} from './cargo-inputs.ts';
import {gitArguments} from './git-arguments/main.ts';
import {copyModuleClosure} from './module-closure-fixture.ts';
import {SELECTOR_POLICY_DATA} from './owed.mjs';
import {fileInput,fixtureInput,type InputEntry} from './reader-inputs/main.ts';
import {RUST_RUNTIME_DECLARATIONS} from './rust-selector-selection.ts';
import {RUST_SELECTOR_RECORD} from './rust-selector-record.ts';
import {toolingStepNames} from './tooling-discovery.ts';

const ROOT=fileURLToPath(new URL('../..',import.meta.url));
const RECORD_COMMAND=relative(ROOT,fileURLToPath(new URL('./rust-selector-write.ts',import.meta.url)));
type Fixture=Parameters<typeof oracleWorkspaceFixture>[0];

/** The real selector and installer, with one independent Rust input owner. */
export function smallSelectorRepository(t:Fixture,repo:string,env:NodeJS.ProcessEnv,options:{ignoredRuntimeInput?:string;coverage?:boolean}={}){
  mkdirSync(repo,{recursive:true});
  const entries:InputEntry[]=[fixtureInput(new URL('./owed.mjs',import.meta.url),{dataNamespaces:{}}),...LINKER_INPUTS.map(url=>relative(ROOT,fileURLToPath(url))),
    ...SELECTOR_POLICY_DATA.map(path=>({kind:'file' as const,url:fileInput(pathToFileURL(join(ROOT,path)))}))];
  if(options.coverage)entries.push(fixtureInput(new URL('./rust-input-coverage.ts',import.meta.url),{dataNamespaces:{}}));
  const copied=copyModuleClosure(entries,repo);
  const {cache}=oracleWorkspaceFixture(t,repo,{source:ROOT,mode:'private',coldInstall:true});
  corporaFixture(join(repo,'third_party','fixture-corpora'),repo,[repo],env);
  const launch=oracleWorkspaceEnvironment(t,cache,env);
  const git=(...args:string[])=>execFileSync('git',gitArguments(args),{cwd:repo,env,encoding:'utf8',stdio:['ignore','pipe','pipe']}).trim();
  const put=(path:string,text:string)=>{mkdirSync(dirname(join(repo,path)),{recursive:true});writeFileSync(join(repo,path),text);};
  // This source owner makes real candidate commits, including new tooling
  // entries; the oracle-only fixture's blanket tooling ignore does not apply.
  put('.gitignore','node_modules/\n/third_party/\n/target/\n'+(options.ignoredRuntimeInput?'/'+options.ignoredRuntimeInput+'\n':''));
  // The one-crate source has no nts CLI linking LLVM, hence no dependent
  // compiler corpus. Retain every rule/order self-check and its failure arm;
  // only the real full-population control owns that graph-specific assertion.
  const policy=join(repo,'tooling/gate/owed.mjs'),text=readFileSync(policy,'utf8'),dependent=' || !order.includes("corpus")';
  assert.equal(text.split(dependent).length,2);writeFileSync(policy,text.replace(dependent,''));
  const names=toolingStepNames(ROOT);assert.ok(names.includes('tests')&&names.includes('tooling'));
  for(const name of names)assert.match(name,/^[a-z0-9-]+$/);
  const commands:Record<string,string>={tooling:'node tooling/control.test.ts','gate-inputs':'node tooling/gate/owed.mjs --full-census'};
  put('tooling/gate/all.sh',`#!/bin/sh
if [ "$1" = --list ]; then printf '%s\\n' ${names.map(name=>"'"+name+"'").join(' ')}; exit; fi
${names.map(name=>'step "'+name+'" '+(commands[name]??'true')).join('\n')}
`);
  put('tooling/gate/run.mjs','');put('tooling/gate/tooling-test-exclusions.json','[]');
  put('tooling/control.test.ts',"import {test} from 'node:test';test('owned selector fixture',()=>{});\n");
  const harnessManifest=options.coverage?'autotests = false\n[[test]]\nname = "integration"\npath = "tests/integration.rs"\n':'';
  put('Cargo.toml','[package]\nname="selector-range-control"\nversion="0.0.0"\nedition="2021"\n'+harnessManifest+'[workspace]\n');
  put('src/lib.rs','');put('docs/runtime-input.txt','one runtime input\n');
  const coverageInput='data/runtime-input.txt';
  if(options.coverage){
    put('tests/integration.rs','#[path = "reader.rs"]\nmod reader;\n');
    put('tests/reader.rs','#[test]\nfn reads_input() { std::fs::read("data/runtime-input.txt").unwrap(); }\n');
    put(coverageInput,'input read by the integration test\n');
  }
  const inventory=cargoRuntimeTargets(repo);
  assert.deepEqual(inventory.map(row=>row.source).sort(),options.coverage?['src/lib.rs','tests/integration.rs']:['src/lib.rs']);
  const assets=[{kind:'file',path:'../docs/runtime-input.txt'},
    ...(options.ignoredRuntimeInput?[{kind:'optional-file',path:'../'+options.ignoredRuntimeInput}]:[])];
  const targets=inventory.map(({source,name,kind})=>({target:{source,name,kind},declarations:{imports:[],assets:source==='src/lib.rs'?assets:[]}}));
  const readers=options.coverage?[{source:'tests/reader.rs',declarations:{imports:[],assets:[{kind:'file',path:'../'+coverageInput}]}}]:undefined;
  put(RUST_RUNTIME_DECLARATIONS,JSON.stringify({version:1,targets,readers}));
  rmSync(join(repo,RUST_SELECTOR_RECORD),{force:true});
  // The staging owner supplies membership, including protected recipe code.
  // Private overrides are committed after that copy, never reconstructed from
  // a second handwritten module list or the source tree's index blobs.
  git('add','-f','--',...copied.filter(path=>path!==RUST_SELECTOR_RECORD&&existsSync(join(repo,path))),
    ...['.gitignore','Cargo.toml','Cargo.lock','src/lib.rs','docs/runtime-input.txt','tooling/control.test.ts',RUST_RUNTIME_DECLARATIONS,
      'tests/integration.rs','tests/reader.rs',coverageInput].filter(path=>existsSync(join(repo,path))));
  git('commit','-qm','one-crate selector source and actual policy');
  // The records run's own command, in the fixture's installation environment.
  execFileSync(process.execPath,[RECORD_COMMAND,'--write'],{cwd:repo,env:launch,stdio:['ignore','pipe','pipe']});
  git('add','--',RUST_SELECTOR_RECORD);git('commit','-qm','accepted one-crate selector record');
  // Candidate commits remain detached, so the selection owner acquires only
  // the fixture's accepted main body, exactly as on the production route.
  git('checkout','--quiet','--detach','HEAD');
  return {env:launch};
}

/** Only the wide integrity control uses the full source population. Its
 * endpoints install offline from a private copy of the source's registry
 * bytes; the returned environment names that cache. */
export function fullSelectorRepository(t:Fixture,repo:string,env:NodeJS.ProcessEnv):{env:NodeJS.ProcessEnv;cache:string}{
  execFileSync('git',gitArguments(['clone','--quiet','--shared','--no-checkout',ROOT,repo]),{env,stdio:['ignore','pipe','pipe']});
  const git=(cwd:string,...args:string[])=>execFileSync('git',gitArguments(args),{cwd,env,encoding:'utf8',stdio:['ignore','pipe','pipe']}).trim();
  git(repo,'checkout','--quiet','--detach',git(ROOT,'rev-parse','HEAD'));
  const shared=dirname(git(ROOT,'rev-parse','--path-format=absolute','--git-common-dir'));
  const source=installationCatalogState(shared,ROOT);
  assert.ok(source.state==='current',source.state==='stale'?source.message:'the full selector source installs packages');
  const cache=privateDependencyCache(t,repo,{shared,identity:source.catalog.identity});
  return {env:oracleWorkspaceEnvironment(t,cache,env),cache:cache.path};
}
