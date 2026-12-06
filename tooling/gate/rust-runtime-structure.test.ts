import assert from 'node:assert/strict';
import {join} from 'node:path';
import {test} from 'node:test';
import {fileURLToPath} from 'node:url';
import {gitArguments} from './git-arguments/main.ts';
import {readRustRuntimeManifest} from './rust-runtime-declarations.ts';
import {checkRustRuntimeStructure} from './rust-runtime-structure.ts';
import {fixtureEnvironment} from './test-environment.ts';
import {testScratch} from './test-scratch.ts';
import {spawnTest} from './test-wait.ts';

const declarations='tooling/gate/rust-runtime-inputs.json';
for(const {revision,directory,entry,missing} of [
  {revision:'d45bea84c73d',directory:'compiler/codegen/llvm/src',entry:'lib.rs',missing:'frames.rs'},
  {revision:'4de2eac53614',directory:'compiler/core/tests',entry:'integration_ranges.rs',missing:'read_proven_slots.rs'},
])test(`${revision} needs a Rust runtime reader row for ${missing}`,t=>{
  const root=testScratch(t,'rust-runtime-structure'),archive=join(root,'revision.tar'),env=fixtureEnvironment(t);
  const exported=spawnTest('git',gitArguments(['archive','--output='+archive,revision,'--',directory,declarations]),
    {cwd:fileURLToPath(new URL('../..',import.meta.url)),env,encoding:'utf8'});
  assert.equal(exported.status,0,exported.stderr);
  const extracted=spawnTest('tar',['-xf',archive,'-C',root],{env,encoding:'utf8'});
  assert.equal(extracted.status,0,extracted.stderr);
  const manifest=readRustRuntimeManifest(join(root,declarations));
  manifest.targets=manifest.targets.filter(row=>row.target.source===`${directory}/${entry}`);
  assert.equal(manifest.targets.length,1);
  const target=manifest.targets[0]!.target,source=`${directory}/${missing}`;
  const linkage={packages:[{directory,name:target.name,targets:[target],dependencies:[]}]};
  assert.throws(()=>checkRustRuntimeStructure(root,manifest,[target],linkage),{
    message:`Rust runtime inputs: add missing reader declarations to ${declarations}\n${source}`,
  });
  manifest.readers!.push({source,declarations:{imports:[],assets:[]}});
  assert.equal(checkRustRuntimeStructure(root,manifest,[target],linkage),1);
});
